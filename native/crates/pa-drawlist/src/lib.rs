//! Turns [`pa_scene::SceneView`], [`pa_assets::ArtStore`] and the clocks into pa-render display
//! lists (wave 5): ground, decals, images, walls, map labels, furniture, character bodies and
//! markers, the six warp styles, pets and scuffles, karts, skid marks and slicks, televisions,
//! name labels and bubbles (rasterised through pa-text), and the pre-layout fallback world.
//! Reports when the picture will next change so the scheduler can sleep until then.
//!
//! The renderer draws synced state and decides nothing (invariant 2): every number here is either
//! a synced value, an interpolated one pa-motion produced, or a PRESENTATION clock (animation
//! frame phase, sip loop, scuffle cloud frame, television frame, skid-mark age, warp curves).
//!
//! | module | what | IDs |
//! |---|---|---|
//! | [`warpfx`] | the six warp styles' curves and overlays | RENDER-34, RENDER-35 |
//! | [`helmet`] | the generated driver helmet | RENDER-40 |
//! | [`markers`] | head markers, pet badges, the sip loop | RENDER-33, RENDER-38 |
//! | `statics` | ground, tile orientation, decals, images, walls, map labels, the fallback world | RENDER-16..21, RENDER-55 |
//! | `furniture` | furniture size, angle, flips, opacity, animation frames, ON state | RENDER-22..24 |
//! | `entities` | character bodies, pets, scuffles, karts, skid marks, slicks, hidden-state rules | RENDER-27, 28, 31, 32, 36..42 |
//! | `tv` | television glass, contain-fit, LINEAR picture, frame phase | RENDER-45, EDITORS-69, EDITORS-70 |
//! | `overlay` | name labels, chat bubbles, the kart prompt | SCENE-35, 36, 40, UI-58, 65, 66 |
//!
//! ## Using it
//!
//! `DrawBuilder::new(&art, &text)` takes the two stores it will be given again on every build; `build` /
//! `build_into` take them as arguments because the builder holds no borrow (one builder serves one visit, the
//! stores outlive it). Without a texture host, placed images, television pictures, the warp sweeps, bubbles and
//! name labels draw nothing and the rest of the world is unaffected; the application installs one first.
//!
//! ```text
//! let mut draw = DrawBuilder::new(&art, &text);
//! draw.set_texture_host(Box::new(gpu_textures));      // placed images, TV, rain, bubble text
//! draw.set_tv_source(Box::new(tv_layer));             // pa_assets::TvLayer
//! let mut list = DisplayList::default();
//! let next = draw.build_into(scene.view(), &art, &mut text, &cam, &clocks, &mut list);
//! // upload art.take_uploads() BEFORE rendering; give `next` to the frame scheduler.
//! ```
//!
//! ## Deviations from the TypeScript
//!
//! `DEV-DRAWLIST-n` rows in `native/docs/OPEN.md`.

mod entities;
mod furniture;
mod geom;
pub mod helmet;
mod host;
pub mod markers;
mod overlay;
mod raster;
mod statics;
mod tv;
pub mod warpfx;

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;
use std::time::Duration;

use pa_assets::{ArtStore, AtlasRef};
use pa_render::{Camera, DisplayList, Sprite, TextureId};
use pa_scene::SceneView;
use pa_shared::layout::{OfficeLayout, default_layout};
use pa_text::TextSystem;

pub use host::{TextureHost, TvSource};

/// The clocks a frame is built against (D7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clocks {
    /// Wall-clock ms (phases: furniture, TV, scuffle, sip loop, skid age).
    pub wall_ms: f64,
    /// Virtual 60 Hz game clock ms. Carried for the application's sake: every accumulator that runs on it
    /// (the character animation clock, the warp timer, interpolation) already ran in `pa_motion` and is a
    /// field of the scene's views, so nothing in a draw list is derived from this value.
    pub game_ms: f64,
}

/// When the frame will next differ without new input.
///
/// **This is not the whole answer.** It covers what THIS crate animates by the wall clock. A character's
/// pose frame (a typing agent's 300 ms cadence, a walk cycle) advances in `pa_motion::anim`, which owns that
/// clock and its own `next_boundary`: the application takes the earlier of the two. A scheduler that trusted
/// this value alone would freeze every typing animation.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NextChange {
    /// Next frame boundary of anything animating by the wall clock (furniture frame, television
    /// frame, scuffle cloud, sip loop, skid-mark fade). Character pose frames are NOT in it.
    pub after: Option<Duration>,
    /// Something is still interpolating towards a synced position.
    pub interpolating: bool,
    /// A warp or a fading skid mark is running: draw at the frame interval while it does.
    pub effect_running: bool,
    /// A cosmetic loop of another figure (a coffee sip's bob) is running: it wants frames, but only
    /// at the figure rate, as an interpolating walker does; nothing the player does depends on it.
    pub ambient: bool,
    /// The static layer changed (ground buffer re-upload).
    pub statics_changed: bool,
}

/// Skid marks: a ring of 96 slots (`SKID_MAX`).
pub(crate) const SKID_RING: usize = 96;

#[derive(Debug, Clone, Copy)]
pub(crate) struct SkidMark {
    pub x: f64,
    pub y: f64,
    pub heading: f64,
    pub born_ms: f64,
}

/// Hints the sections of one build accumulate.
#[derive(Debug, Default)]
pub(crate) struct Hints {
    pub after_ms: Option<f64>,
    pub interpolating: bool,
    pub effect_running: bool,
    pub ambient: bool,
}

impl Hints {
    /// The picture changes in `ms` ms at the latest.
    pub fn after(&mut self, ms: f64) {
        if ms.is_finite() {
            let ms = ms.max(1.0);
            self.after_ms = Some(self.after_ms.map_or(ms, |a| a.min(ms)));
        }
    }
}

/// One frame's inputs, shared by the sections.
pub(crate) struct Frame<'a> {
    pub art: &'a ArtStore,
    pub scene: &'a SceneView,
    pub layout: &'a OfficeLayout,
    pub cam: &'a Camera,
    pub wall_ms: f64,
}

/// The built-in 20x11 layout drawn before the first real one arrives (RENDER-55).
static FALLBACK_LAYOUT: LazyLock<OfficeLayout> = LazyLock::new(default_layout);

/// A cached rasterised marker: the packed frame and its size in world px at its resolution.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MarkerFrame {
    pub frame: AtlasRef,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct MarkerKey {
    pub text: &'static str,
    pub size_bits: u64,
    pub color: [u8; 4],
    pub res: u32,
}

/// A standalone texture the builder created.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OwnedTexture {
    pub id: TextureId,
    pub w: u32,
    pub h: u32,
}

/// Builds display lists. One per visit (RENDER-52): call [`DrawBuilder::reset`] when the art store
/// is reset.
pub struct DrawBuilder {
    pub(crate) host: Option<Box<dyn TextureHost>>,
    pub(crate) tv_source: Option<Box<dyn TvSource>>,
    pub(crate) build_no: u64,
    // ---- statics ----------------------------------------------------------------------------
    pub(crate) statics: Vec<Sprite>,
    pub(crate) statics_generation: u64,
    pub(crate) statics_state: Option<statics::StaticsState>,
    pub(crate) placed_textures: HashMap<String, OwnedTexture>,
    // ---- cached art answers -------------------------------------------------------------------
    pub(crate) solid: Option<Option<AtlasRef>>,
    pub(crate) furniture_frames: HashMap<String, AtlasRef>,
    pub(crate) marker_frames: HashMap<MarkerKey, Option<MarkerFrame>>,
    pub(crate) label_frames: HashMap<statics::LabelKey, AtlasRef>,
    pub(crate) bubble_glyphs: [Option<Option<AtlasRef>>; 2],
    pub(crate) helmet_colours: HashMap<String, (String, String)>,
    pub(crate) helmet_frames: HashMap<String, Option<AtlasRef>>,
    pub(crate) repeat_textures: HashMap<String, Option<OwnedTexture>>,
    // ---- time-bound state -----------------------------------------------------------------------
    pub(crate) skid: Vec<Option<SkidMark>>,
    pub(crate) skid_next: usize,
    pub(crate) last_skid_ms: f64,
    pub(crate) tv: tv::TvState,
    pub(crate) overlay_textures: HashMap<overlay::OverlayKey, overlay::OverlayTexture>,
}

impl DrawBuilder {
    /// Creates a builder.
    pub fn new(art: &ArtStore, text: &TextSystem) -> DrawBuilder {
        // Nothing is warmed up yet: the art arrives in the loading phase and the glyph atlas fills
        // on first use. The arguments are the dependencies the builder will use on every build.
        let _ = (art, text);
        DrawBuilder {
            host: None,
            tv_source: None,
            build_no: 0,
            statics: Vec::new(),
            statics_generation: 0,
            statics_state: None,
            placed_textures: HashMap::new(),
            solid: None,
            furniture_frames: HashMap::new(),
            marker_frames: HashMap::new(),
            label_frames: HashMap::new(),
            bubble_glyphs: [None, None],
            helmet_colours: HashMap::new(),
            helmet_frames: HashMap::new(),
            repeat_textures: HashMap::new(),
            skid: vec![None; SKID_RING],
            skid_next: 0,
            last_skid_ms: f64::NEG_INFINITY,
            tv: tv::TvState::default(),
            overlay_textures: HashMap::new(),
        }
    }

    /// Gives the builder the means to create standalone textures. Without one, placed images,
    /// television pictures, the rain and beam sweeps and the text of bubbles and name labels draw
    /// nothing (the rest of the world is unaffected).
    pub fn set_texture_host(&mut self, host: Box<dyn TextureHost>) {
        self.host = Some(host);
    }

    /// Gives the builder the television pictures.
    pub fn set_tv_source(&mut self, source: Box<dyn TvSource>) {
        self.tv_source = Some(source);
    }

    /// An art event happened that may have changed what an id resolves to (a catalog reload, a
    /// tileset, a late image): forget the cached answers. The static layer notices by itself.
    pub fn invalidate(&mut self) {
        self.furniture_frames.clear();
    }

    /// Builds the frame into a fresh list.
    pub fn build(
        &mut self,
        scene: &SceneView,
        art: &ArtStore,
        text: &mut TextSystem,
        cam: &Camera,
        clocks: &Clocks,
    ) -> (DisplayList, NextChange) {
        let mut list = DisplayList::default();
        let next = self.build_into(scene, art, text, cam, clocks, &mut list);
        (list, next)
    }

    /// Builds the frame into `out`, reusing its allocations: `out.statics` is touched only when the
    /// static layer changed (or `out` has not seen the current generation), `out.sorted` is
    /// refilled every call.
    pub fn build_into(
        &mut self,
        scene: &SceneView,
        art: &ArtStore,
        text: &mut TextSystem,
        cam: &Camera,
        clocks: &Clocks,
        out: &mut DisplayList,
    ) -> NextChange {
        self.build_no += 1;
        let layout = scene.layout.as_ref().unwrap_or(&FALLBACK_LAYOUT);
        let f = Frame {
            art,
            scene,
            layout,
            cam,
            wall_ms: clocks.wall_ms,
        };
        let mut hints = Hints::default();
        let mut next = NextChange::default();

        if self.statics_stale(&f) {
            self.rebuild_statics(&f, text);
            next.statics_changed = true;
        }
        if out.statics_generation != self.statics_generation
            || out.statics.len() != self.statics.len()
        {
            out.statics.clear();
            out.statics.extend_from_slice(&self.statics);
            out.statics_generation = self.statics_generation;
        }

        out.sorted.clear();
        let sorted = &mut out.sorted;
        self.build_furniture(&f, sorted, &mut hints);
        self.build_tvs(&f, sorted, &mut hints);
        self.build_entities(&f, text, sorted, &mut hints);
        self.build_overlays(&f, text, sorted);
        // `GameObject.willRender`: an object whose alpha is exactly 0 is not submitted at all.
        sorted.retain(|s| s.alpha != 0.0);

        next.after = hints
            .after_ms
            .map(|ms| Duration::from_secs_f64(ms / 1000.0));
        next.interpolating = hints.interpolating;
        next.effect_running = hints.effect_running;
        next.ambient = hints.ambient;
        next
    }

    /// Drops every per-zone cache (RENDER-52), including the textures the builder created. The
    /// art store must have been reset with it: its atlas frames are gone.
    pub fn reset(&mut self) {
        let mut host = self.host.take();
        if let Some(h) = host.as_deref_mut() {
            for t in self.placed_textures.values() {
                h.remove(t.id);
            }
            for t in self.repeat_textures.values().flatten() {
                h.remove(t.id);
            }
            for t in self.overlay_textures.values() {
                h.remove(t.tex.id);
            }
            self.tv.release(h);
        }
        self.host = host;
        self.placed_textures.clear();
        self.repeat_textures.clear();
        self.overlay_textures.clear();
        self.statics.clear();
        self.statics_state = None;
        self.statics_generation += 1;
        self.solid = None;
        self.furniture_frames.clear();
        self.marker_frames.clear();
        self.label_frames.clear();
        self.bubble_glyphs = [None, None];
        self.helmet_colours.clear();
        self.helmet_frames.clear();
        self.skid = vec![None; SKID_RING];
        self.skid_next = 0;
        self.last_skid_ms = f64::NEG_INFINITY;
        self.tv = tv::TvState::default();
    }

    /// Standalone textures currently owned by the builder (placed images, rain and beam sheets,
    /// television pictures, overlay text): a leak gauge for tests and the perf overlay.
    pub fn owned_textures(&self) -> usize {
        self.placed_textures.len()
            + self.repeat_textures.values().flatten().count()
            + self.overlay_textures.len()
            + self.tv.texture_count()
    }
}

/// Converts pa-motion's camera into the renderer's.
pub fn render_camera(cam: &pa_motion::Camera) -> Camera {
    Camera {
        scroll_x: cam.scroll_x,
        scroll_y: cam.scroll_y,
        zoom: cam.zoom,
        width: cam.width as u32,
        height: cam.height as u32,
    }
}

/// Top-left world px of a tile.
pub fn tile_origin(col: i32, row: i32) -> (f64, f64) {
    let t = f64::from(pa_shared::consts::TILE_SIZE);
    (f64::from(col) * t, f64::from(row) * t)
}

/// A map of television screens, as pa-assets wants it.
pub(crate) type Screens = BTreeMap<String, pa_wire::TvScreenSync>;
