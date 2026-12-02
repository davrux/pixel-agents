//! Shared helpers: synthetic art whose every cell is a known colour, a CPU mirror of the atlas
//! pages (so a test can read which cell a sprite samples), a recording texture host, and
//! constructors for the scene's entity records.
#![allow(dead_code, missing_docs, clippy::print_stderr)]

use std::sync::{Arc, Mutex};

use pa_assets::{ArtStore, PageUpload};
use pa_drawlist::{Clocks, DrawBuilder, TextureHost};
use pa_media::RgbaImage;
use pa_motion::anim::{CharClock, WarpClock};
use pa_motion::interp::{Kart, KartSnap, Pawn};
use pa_render::{Camera, DisplayList, Sampling, Sprite, TexRef, TextureId};
use pa_scene::{CharacterView, KartView, PetView, Scene, SceneView};
use pa_shared::enums::{
    CharacterPose, CharacterState, ControllerKind, Direction, PetKind, PetState,
};
use pa_text::{FontSet, TextSystem};

pub mod geometry;
pub mod gpu;
pub mod real;
pub mod script;

pub fn fixtures_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn text_system() -> TextSystem {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pa-text/tests/fonts");
    let font = |n: &str| -> Arc<[u8]> {
        std::fs::read(dir.join(n))
            .unwrap_or_else(|e| panic!("test font {n}: {e}"))
            .into()
    };
    TextSystem::new(FontSet {
        bundled: vec![
            font("FSPixelSansUnicode-Regular.ttf"),
            font("NotoColorEmoji.ttf"),
        ],
        system_fallback: false,
        ..Default::default()
    })
}

/// What the recording host was asked.
#[derive(Debug, Default)]
pub struct HostLog {
    pub next: u32,
    pub created: Vec<(TextureId, u32, u32, Sampling)>,
    /// The pixels each created texture was given, in the same order.
    pub pixels: Vec<Vec<u8>>,
    pub removed: Vec<TextureId>,
}

impl HostLog {
    pub fn live(&self) -> usize {
        self.created.len() - self.removed.len()
    }
}

#[derive(Clone, Default)]
pub struct MockHost(pub Arc<Mutex<HostLog>>);

impl TextureHost for MockHost {
    fn create(&mut self, w: u32, h: u32, rgba: &[u8], sampling: Sampling) -> Option<TextureId> {
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        let mut g = self.0.lock().unwrap();
        let id = TextureId(g.next);
        g.next += 1;
        g.created.push((id, w, h, sampling));
        g.pixels.push(rgba.to_vec());
        Some(id)
    }
    fn remove(&mut self, id: TextureId) {
        self.0.lock().unwrap().removed.push(id);
    }
}

/// A CPU copy of the atlas pages, built from the store's uploads.
#[derive(Default)]
pub struct Atlas {
    pages: Vec<Vec<u8>>,
}

impl Atlas {
    pub fn apply(&mut self, uploads: Vec<PageUpload>) {
        for u in uploads {
            while self.pages.len() <= u.page as usize {
                self.pages.push(vec![0; 1024 * 1024 * 4]);
            }
            let page = &mut self.pages[u.page as usize];
            for row in 0..u.rect.h {
                let src = (row * u.rect.w * 4) as usize;
                let dst = (((u.rect.y + row) * 1024 + u.rect.x) * 4) as usize;
                page[dst..dst + (u.rect.w * 4) as usize]
                    .copy_from_slice(&u.rgba[src..src + (u.rect.w * 4) as usize]);
            }
        }
    }
    pub fn texel(&self, s: &Sprite, dx: u32, dy: u32) -> [u8; 4] {
        let TexRef::Page(p) = s.tex else {
            panic!("not an atlas sprite")
        };
        let page = &self.pages[p.0 as usize];
        let i = (((s.src[1] as u32 + dy) * 1024 + s.src[0] as u32 + dx) * 4) as usize;
        [page[i], page[i + 1], page[i + 2], page[i + 3]]
    }
    /// The (col, row, tag) of a sprite whose source is one uniform cell made by [`sheet`].
    pub fn cell(&self, s: &Sprite) -> (u8, u8, u8) {
        let t = self.texel(s, s.src[2] as u32 / 2, s.src[3] as u32 / 2);
        ((t[0] - 10) / 20, (t[1] - 10) / 50, t[2])
    }
}

/// A sheet of `cols x rows` cells of `fw x fh` px; cell (c, r) is uniform `[c*20+10, r*50+10, tag, 255]`.
pub fn sheet(cols: u32, rows: u32, fw: u32, fh: u32, tag: u8) -> RgbaImage {
    let mut img = RgbaImage::new(cols * fw, rows * fh);
    for y in 0..img.height {
        for x in 0..img.width {
            let (c, r) = (x / fw, y / fh);
            let i = ((y * img.width + x) * 4) as usize;
            img.pixels[i..i + 4].copy_from_slice(&[
                (c * 20 + 10) as u8,
                (r * 50 + 10) as u8,
                tag,
                255,
            ]);
        }
    }
    img
}

pub fn clocks(wall_ms: f64) -> Clocks {
    Clocks {
        wall_ms,
        game_ms: wall_ms,
    }
}

pub fn camera(zoom: f64, scroll_x: f64, scroll_y: f64) -> Camera {
    Camera {
        scroll_x,
        scroll_y,
        zoom,
        width: 800,
        height: 600,
    }
}

pub fn view() -> SceneView {
    Scene::new("test").view().clone()
}

pub fn character(id: i32, x: f64, y: f64, skin: &str) -> CharacterView {
    CharacterView {
        id,
        pawn: Pawn::at(x, y),
        dir: Direction::Down,
        state: Some(CharacterState::Idle),
        pose: CharacterPose::Idle,
        controller: ControllerKind::Agent,
        skin: skin.to_owned(),
        is_active: false,
        reading: false,
        bubble_type: None,
        bubble_timer: 0.0,
        warp: WarpClock::default(),
        warp_style: None,
        helmet: String::new(),
        is_subagent: false,
        afk: false,
        work_status: String::new(),
        voice_channel: String::new(),
        folder_name: String::new(),
        team_name: String::new(),
        agent_name: String::new(),
        is_team_lead: false,
        input_tokens: 0,
        output_tokens: 0,
        activity: String::new(),
        clock: CharClock::default(),
        is_self: false,
    }
}

pub fn pet(id: i32, x: f64, y: f64, kind: PetKind, variant: u8) -> PetView {
    PetView {
        id,
        pawn: Pawn::at(x, y),
        dir: Direction::Down,
        kind,
        variant,
        state: PetState::Idle,
        frame: 0,
        effect: None,
        effect_timer: 0.0,
        rest_lift: 0,
        scuffle_partner: None,
    }
}

pub fn kart(id: i32, x: f64, y: f64, heading: f64) -> KartView {
    let snap = KartSnap {
        tx: x,
        ty: y,
        vx: 0.0,
        vy: 0.0,
        heading,
        snap_at_ms: 0.0,
    };
    KartView {
        id,
        snap,
        drawn: Kart::at(&snap),
        driver_id: 0,
        owner_id: 0,
        lap: 0,
        gate: 0,
        finished: false,
        sliding: false,
        place: 0,
        last_lap_ms: 0,
        best_lap_ms: 0,
        total_ms: 0,
        art: 0,
        wrong_way: false,
        progress: 0.0,
        item: 0,
        shield_tenths: 0,
        rescued: false,
    }
}

/// A builder with a recording host.
pub struct Rig {
    pub art: ArtStore,
    pub text: TextSystem,
    pub draw: DrawBuilder,
    pub host: MockHost,
    pub atlas: Atlas,
}

impl Rig {
    pub fn new() -> Rig {
        let art = ArtStore::new();
        let text = text_system();
        let mut draw = DrawBuilder::new(&art, &text);
        let host = MockHost::default();
        draw.set_texture_host(Box::new(host.clone()));
        Rig {
            art,
            text,
            draw,
            host,
            atlas: Atlas::default(),
        }
    }

    /// Builds one frame and mirrors the uploads.
    pub fn build(
        &mut self,
        v: &SceneView,
        cam: &Camera,
        wall_ms: f64,
    ) -> (DisplayList, pa_drawlist::NextChange) {
        let r = self
            .draw
            .build(v, &self.art, &mut self.text, cam, &clocks(wall_ms));
        self.atlas.apply(self.art.take_uploads());
        r
    }
}

impl Atlas {
    /// The straight RGBA of a rect of one page.
    pub fn region(&self, page: u32, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
        let p = &self.pages[page as usize];
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h {
            let i = (((y + row) * 1024 + x) * 4) as usize;
            out.extend_from_slice(&p[i..i + (w * 4) as usize]);
        }
        out
    }
}

/// The byte Phaser packs for a sprite's alpha (`getTintAppendFloatAlpha`: truncated). The draw list stores the
/// middle of that byte's bucket so the renderer's f32 truncation cannot land on a neighbour.
pub fn alpha_byte(s: &Sprite) -> u8 {
    (f64::from(s.alpha) * 255.0).floor() as u8
}
