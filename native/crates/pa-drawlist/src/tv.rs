//! Televisions (`render/tvScreens.ts`, RENDER-45, EDITORS-69, EDITORS-70).
//!
//! The server decides WHAT each television shows (a capability URL, a frame size, delays); the map
//! decides WHERE the glass is ([`pa_scene::TvTarget`], already mirrored for a flipped piece and
//! absent for a turned one). pa-assets fetches and decodes the picture; this draws it:
//!
//! * a `#050505` backing over the glass at `target.depth + 0.004`,
//! * the picture "contain"-fitted and centred on it at `+ 0.005`, sampled LINEAR, never mirrored,
//!   never turned, always opaque whatever the piece's opacity,
//! * one texture per PICTURE, shared by the televisions that show it and freed the moment none
//!   does, outside the atlas (a replaced picture would otherwise strand frames in shared pages),
//! * the frame phase local: `elapsed = wall clock - first drawn`, `elapsed mod total` walked
//!   through the cumulative delays.

use std::collections::{BTreeMap, HashMap, HashSet};

use pa_assets::tv::contain_size;
use pa_motion::sched::sequence_next_change_ms;
use pa_render::{Sampling, Sprite, SpriteFlags, SpriteKind, TexRef};
use pa_wire::TvScreenSync;

use crate::geom::{Draw, tint_hex};
use crate::host::TextureHost;
use crate::{DrawBuilder, Frame, Hints, OwnedTexture, Screens};

const BACKING_OFFSET: f64 = 0.004;
const PICTURE_OFFSET: f64 = 0.005;
const BACKING_RGB: u32 = 0x05_05_05;
const ID_BASE: u64 = 0x7000_0000_0000;

/// Per-television bookkeeping.
#[derive(Debug, Default)]
pub(crate) struct TvState {
    /// One texture per picture source.
    textures: HashMap<String, OwnedTexture>,
    /// `"col,row"` to (source shown, wall ms when it was first drawn).
    started: HashMap<String, (String, f64)>,
}

impl TvState {
    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }

    /// Removes every texture (a zone change).
    pub fn release(&mut self, host: &mut dyn TextureHost) {
        for t in self.textures.values() {
            host.remove(t.id);
        }
        self.textures.clear();
    }
}

impl DrawBuilder {
    /// Appends the television layers to `out`.
    pub(crate) fn build_tvs(&mut self, f: &Frame, out: &mut Vec<Sprite>, hints: &mut Hints) {
        if self.tv_source.is_none() || (f.scene.tvs.is_empty() && self.tv.textures.is_empty()) {
            return;
        }
        let Some(solid) = self.solid_frame(f.art) else {
            return;
        };
        let Some(source) = self.tv_source.as_deref() else {
            return;
        };
        // Reconcile: pictures that landed get a texture, pictures nobody wants lose theirs.
        let screens: Screens = f
            .scene
            .tvs
            .iter()
            .map(|t| {
                (
                    t.key.clone(),
                    TvScreenSync {
                        src: t.src.clone(),
                        frame_w: t.frame_w.min(u32::from(u16::MAX)) as u16,
                        frame_h: t.frame_h.min(u32::from(u16::MAX)) as u16,
                        delays: t
                            .delays
                            .iter()
                            .map(|d| (*d).min(u32::from(u16::MAX)) as u16)
                            .collect(),
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        let targets: HashSet<&str> = f
            .scene
            .tvs
            .iter()
            .filter(|t| t.target.is_some())
            .map(|t| t.key.as_str())
            .collect();
        let (uploads, free) = source.reconcile(&screens, &|k| targets.contains(k));
        if let Some(host) = self.host.as_deref_mut() {
            for u in uploads {
                if self.tv.textures.contains_key(&u.src) {
                    continue;
                }
                if let Some(id) = host.create(
                    u.image.width,
                    u.image.height,
                    &u.image.pixels,
                    Sampling::Linear,
                ) {
                    self.tv.textures.insert(
                        u.src,
                        OwnedTexture {
                            id,
                            w: u.image.width,
                            h: u.image.height,
                        },
                    );
                }
            }
            for s in free {
                if let Some(t) = self.tv.textures.remove(&s) {
                    host.remove(t.id);
                }
            }
        }
        let mut live: HashSet<&str> = HashSet::new();
        for (i, tv) in f.scene.tvs.iter().enumerate() {
            let Some(target) = &tv.target else {
                continue;
            };
            let Some(tex) = self.tv.textures.get(&tv.src).copied() else {
                continue;
            };
            let Some(show) = screens.get(&tv.key) else {
                continue;
            };
            live.insert(&tv.key);
            let started = match self.tv.started.get(&tv.key) {
                Some((src, at)) if *src == tv.src => *at,
                _ => {
                    self.tv
                        .started
                        .insert(tv.key.clone(), (tv.src.clone(), f.wall_ms));
                    f.wall_ms
                }
            };
            let elapsed = (f.wall_ms - started).max(0.0);
            let Some((_, (sx, sy, sw, sh))) = source.frame(show, elapsed) else {
                continue;
            };
            if let Some(info) = source.picture(&tv.src) {
                let durations: Vec<f64> = tv
                    .delays
                    .iter()
                    .take(info.frames)
                    .map(|d| f64::from(*d))
                    .collect();
                if let Some(ms) = sequence_next_change_ms(&durations, elapsed) {
                    hints.after(ms);
                }
            }
            let id = ID_BASE + (i as u64) * 2;
            // The black backing over the glass.
            out.push(
                Draw::frame(
                    &solid,
                    (target.x, target.y),
                    target.depth + BACKING_OFFSET,
                    SpriteKind::Effect,
                    id,
                )
                .size(target.w, target.h)
                .tint(tint_hex(BACKING_RGB))
                .build(),
            );
            // The picture, contained in the glass and centred.
            let (cw, ch) = contain_size(
                target.w,
                target.h,
                f64::from(tv.frame_w.max(1)),
                f64::from(tv.frame_h.max(1)),
            );
            if !(cw.is_finite() && ch.is_finite()) {
                continue;
            }
            let mut d = Draw::raw(
                TexRef::Texture(tex.id),
                [sx as f32, sy as f32, sw as f32, sh as f32],
                (target.x + target.w / 2.0, target.y + target.h / 2.0),
                (cw, ch),
                target.depth + PICTURE_OFFSET,
                SpriteKind::Effect,
                id + 1,
            )
            .origin(0.5, 0.5);
            d.flags = SpriteFlags {
                linear: true,
                ..SpriteFlags::default()
            };
            out.push(d.build());
        }
        self.tv.started.retain(|k, _| live.contains(k.as_str()));
    }
}
