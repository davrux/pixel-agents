//! Everything that moves: character bodies and their warps, markers and glyph bubbles (RENDER-27
//! .. RENDER-34, RENDER-42), pets, scuffle clouds and badges (RENDER-36..38), karts, the helmet
//! a driver wears, skid marks and oil slicks (RENDER-39..41).
//!
//! `PhaserRenderer.ts:642-1250`. Nothing here decides anything: the pose string picks the column,
//! the synced fields pick the rest, and the clocks are presentation timing. The hidden-state rules
//! (RENDER-42) are the order of the checks: a driver is a helmet and nothing else; a warp hides
//! the bubble and the markers; a scuffle cloud hides both animals and their badges.

use std::collections::{HashMap, HashSet};

use pa_assets::{ArtStore, AtlasRef, effect_sheet_id, vehicle_sheet_id};
use pa_media::RgbaImage;
use pa_motion::anim::WarpPhase;
use pa_motion::interp::visibly_converging;
use pa_render::project::js_round;
use pa_render::{Sampling, Sprite, SpriteFlags, SpriteKind, TexRef};
use pa_scene::{CharacterView, PetView};
use pa_shared::bubble::{self, BubbleKind};
use pa_shared::cadence::{PawnKind, pose_frame_ms_str, scuffle_cloud_frame};
use pa_shared::enums::{CharacterState, PetState};
use pa_shared::pose::pose_frame;
use pa_shared::posesel::pet_pose;
use pa_shared::race::{helmet_style, vehicle_art};
use pa_shared::warp::{SCUFFLE_SHEET, warp_style};
use pa_text::{MarkerStyle, TextSystem, rasterize_marker};

use crate::geom::{Draw, tint_hex};
use crate::helmet::{HELMET_SIZE, derive_colours, first_frame_grid, grid_to_image, paint};
use crate::markers::{
    BADGE_LOSE, BADGE_WIN, GAP_PX, MarkerSpec, PET_BADGE_OFFSET_PX, ROW_OFFSET_PX,
    marker_resolution, markers_for, sip_offset,
};
use crate::statics::FLOOR_DEPTH;
use crate::warpfx::{self, Anchor, OverlayKind};
use crate::{DrawBuilder, Frame, Hints, MarkerFrame, MarkerKey, OwnedTexture, SKID_RING, SkidMark};

const TILE_HALF: f64 = 8.0;
/// `CHARACTER_Z_SORT_OFFSET` and `PET_Z_SORT_OFFSET`.
const Z_SORT_OFFSET: f64 = 0.5;
const BASELINE_H: f64 = 32.0;
const SITTING_OFFSET_PX: f64 = 6.0;
const BUBBLE_SITTING_OFFSET_PX: f64 = 10.0;
const BUBBLE_VERTICAL_OFFSET_PX: f64 = 24.0;
const BUBBLE_FADE_SEC: f64 = 0.5;
const BUBBLE_DEPTH: f64 = 1_000_000.0;
const MARKER_DEPTH: f64 = BUBBLE_DEPTH + 1.0;
const WARP_OVERLAY_DEPTH_OFFSET: f64 = 0.01;
const PET_EFFECT_SEC: f64 = 0.3;
const DRIVER_SEAT_OFFSET_PX: f64 = 4.0;
const SKID_INTERVAL_MS: f64 = 55.0;
const SKID_FADE_MS: f64 = 2600.0;
const SKID_ALPHA: f64 = 0.4;
const SKID_LENGTH_PX: f64 = 9.0;
const SKID_WIDTH_PX: f64 = 3.0;
const SKID_TINT: u32 = 0x0a_09_08;
const SLICK_TINT: u32 = 0x14_10_0c;
const SLICK_ALPHA: f64 = 0.72;
/// The frame interval a running effect asks for.
const EFFECT_FRAME_MS: f64 = 1000.0 / 60.0;

/// A sprite id from an entity id and a part number: ties between equal depths resolve by it.
fn eid(entity: i32, part: u8) -> u64 {
    (u64::from(entity as u32) << 8) | u64::from(part)
}

/// Where a driver is: the kart's drawn position and heading.
#[derive(Debug, Clone, Copy)]
struct Seat {
    x: f64,
    y: f64,
    heading: f64,
}

fn linear() -> SpriteFlags {
    SpriteFlags {
        linear: true,
        ..SpriteFlags::default()
    }
}

impl DrawBuilder {
    /// Appends karts, slicks, skid marks, characters and pets.
    pub(crate) fn build_entities(
        &mut self,
        f: &Frame,
        text: &mut TextSystem,
        out: &mut Vec<Sprite>,
        hints: &mut Hints,
    ) {
        let solid = self.solid_frame(f.art);
        let drivers = self.build_karts(f, out, hints);
        self.build_slicks(f, solid, out);
        self.build_skids(f, solid, out, hints);
        self.build_characters(f, text, &drivers, out, hints);
        self.build_pets(f, text, out, hints);
    }

    // ---- karts, skid marks, slicks (RENDER-39, RENDER-41) ------------------------------------

    fn build_karts(
        &mut self,
        f: &Frame,
        out: &mut Vec<Sprite>,
        hints: &mut Hints,
    ) -> HashMap<i32, Seat> {
        let mut drivers = HashMap::new();
        for k in f.scene.karts.values() {
            let (x, y, heading) = (k.x(), k.y(), k.draw_heading());
            if k.driver_id != 0 {
                drivers.insert(k.driver_id, Seat { x, y, heading });
            }
            if k.drawn.moving(&k.snap) {
                hints.interpolating = true;
            }
            let art = vehicle_art(f64::from(k.art));
            let sheet = vehicle_sheet_id(art.id);
            // A kart whose sheet is missing is hidden whole and lays no marks.
            let Some(back) = f.art.cell_row(&sheet, 0, 0) else {
                continue;
            };
            let base = y + TILE_HALF + Z_SORT_OFFSET;
            let id = eid(k.id, 0);
            out.push(
                Draw::frame(&back, (x, y), base, SpriteKind::Kart, id)
                    .origin(0.5, 0.5)
                    .rot_rad(heading)
                    .build(),
            );
            if let Some(front) = f.art.cell_row(&sheet, 1, 0) {
                out.push(
                    Draw::frame(&front, (x, y), base + 1.0, SpriteKind::Kart, eid(k.id, 1))
                        .origin(0.5, 0.5)
                        .rot_rad(heading)
                        .build(),
                );
            }
            if k.sliding {
                self.drop_skid_mark(f.wall_ms, x, y, heading);
            }
        }
        drivers
    }

    /// `dropSkidMark`: throttled globally, a ring of 96.
    fn drop_skid_mark(&mut self, now: f64, x: f64, y: f64, heading: f64) {
        if now - self.last_skid_ms < SKID_INTERVAL_MS {
            return;
        }
        self.last_skid_ms = now;
        self.skid[self.skid_next] = Some(SkidMark {
            x,
            y,
            heading,
            born_ms: now,
        });
        self.skid_next = (self.skid_next + 1) % SKID_RING;
    }

    /// `fadeSkidMarks`: alpha `0.4 * (1 - age)`, hidden at age 1.
    fn build_skids(
        &mut self,
        f: &Frame,
        solid: Option<AtlasRef>,
        out: &mut Vec<Sprite>,
        hints: &mut Hints,
    ) {
        let mut alive = false;
        for (i, slot) in self.skid.iter_mut().enumerate() {
            let Some(m) = *slot else {
                continue;
            };
            let age = (f.wall_ms - m.born_ms) / SKID_FADE_MS;
            if age >= 1.0 {
                *slot = None;
                continue;
            }
            alive = true;
            let Some(s) = solid else {
                continue;
            };
            out.push(
                Draw::frame(
                    &s,
                    (m.x, m.y),
                    FLOOR_DEPTH + 0.5,
                    SpriteKind::Effect,
                    0x6000_0000 + i as u64,
                )
                .origin(0.5, 0.5)
                .size(SKID_LENGTH_PX, SKID_WIDTH_PX)
                .rot_rad(m.heading)
                .tint(tint_hex(SKID_TINT))
                .alpha(SKID_ALPHA * (1.0 - age))
                .build(),
            );
        }
        if alive {
            hints.effect_running = true;
            hints.after(EFFECT_FRAME_MS * 2.0);
        }
    }

    /// `syncSlicks`: one dark blot per synced cell.
    fn build_slicks(&mut self, f: &Frame, solid: Option<AtlasRef>, out: &mut Vec<Sprite>) {
        let Some(s) = solid else {
            return;
        };
        let cols = u64::from(f.layout.cols.max(1));
        for &cell in &f.scene.slicks {
            let cell = u64::from(cell);
            let col = cell % cols;
            let row = (cell - col) / cols;
            out.push(
                Draw::frame(
                    &s,
                    (col as f64 * 16.0 + 8.0, row as f64 * 16.0 + 8.0),
                    FLOOR_DEPTH + 0.4,
                    SpriteKind::Effect,
                    0x6100_0000 + cell,
                )
                .origin(0.5, 0.5)
                .size(16.0, 16.0 * 0.72)
                .tint(tint_hex(SLICK_TINT))
                .alpha(SLICK_ALPHA)
                .build(),
            );
        }
    }

    // ---- characters (RENDER-27 .. RENDER-34, RENDER-42) -----------------------------------------

    fn build_characters(
        &mut self,
        f: &Frame,
        text: &mut TextSystem,
        drivers: &HashMap<i32, Seat>,
        out: &mut Vec<Sprite>,
        hints: &mut Hints,
    ) {
        let cam = f.cam;
        let scroll = (cam.scroll_x, cam.scroll_y);
        for ch in f.scene.characters.values() {
            if visibly_converging(&ch.pawn, scroll, cam.zoom) {
                hints.interpolating = true;
            }
            // 1. No sheet for this skin: nothing of this character is drawn.
            let Some(info) = f.art.sheet_info(&ch.skin) else {
                continue;
            };
            // 3. A driver is a helmet in the kart's seat, and nothing else.
            if let Some(seat) = drivers.get(&ch.id) {
                self.draw_helmet(f, ch, *seat, &info, out);
                continue;
            }
            let pose = ch.pose_str();
            let spec = f.scene.templates.skin_spec(&ch.skin);
            let cell = pose_frame(Some(spec), pose, i64::from(ch.clock.frame), info.cols);
            let Some(tex) = f
                .art
                .cell(&ch.skin, ch.dir.as_i32(), cell.col, cell.synth_sit)
            else {
                continue;
            };
            let sit = if ch.state == Some(CharacterState::Type) {
                SITTING_OFFSET_PX
            } else {
                0.0
            };
            let frame_h = f64::from(info.frame_h);
            let depth = ch.y() + TILE_HALF + Z_SORT_OFFSET;
            let warping = ch.warp.effect.is_some();
            let raw_style = ch.warp_style.as_deref().unwrap_or("");
            let spawn = ch.warp.effect == Some(WarpPhase::Spawn);
            let timer = ch.warp.timer_s;

            let mut body = Draw::frame(
                &tex.frame,
                (ch.x(), ch.y() + sit),
                depth,
                SpriteKind::Character,
                eid(ch.id, 0),
            )
            .origin(0.5, 1.0);
            if warping {
                hints.effect_running = true;
                body = body.alpha(warpfx::body_alpha(raw_style, spawn, timer));
                let t = warpfx::body_transform(raw_style, spawn, timer);
                if t != warpfx::NO_TRANSFORM {
                    body.size = (
                        f64::from(tex.frame.w) * t.scale_x,
                        f64::from(tex.frame.h) * t.scale_y,
                    );
                    body = body.rot(t.angle);
                    body.pos = (ch.x(), ch.y() + sit - (frame_h * (1.0 - t.scale_y)) / 2.0);
                    if t.darken > 0.0 {
                        let v = js_round(255.0 * (1.0 - t.darken)) as f32 / 255.0;
                        body = body.tint([v, v, v]);
                    }
                }
            }
            out.push(body.build());

            if warping {
                // Overlay, then nothing else: a warp hides the bubble and the markers.
                self.draw_warp_overlay(
                    f,
                    ch,
                    raw_style,
                    timer,
                    (f64::from(info.frame_w), frame_h),
                    sit,
                    depth,
                    out,
                );
                continue;
            }
            self.draw_markers(f, text, ch, frame_h, sit, hints, out);
            self.draw_glyph_bubble(f, ch, frame_h, out);
        }
    }

    /// The driver's helmet: a generated 14x14 disc at the seat, turned with the kart, between the
    /// kart's two halves (depth `+0.5`).
    fn draw_helmet(
        &mut self,
        f: &Frame,
        ch: &CharacterView,
        seat: Seat,
        info: &pa_assets::SheetInfo,
        out: &mut Vec<Sprite>,
    ) {
        let style = helmet_style(&ch.helmet);
        let (key, shell, trim, pattern) = match style {
            Some(s) => (
                format!("{}:{HELMET_SIZE}", s.id),
                s.shell.to_owned(),
                s.trim.to_owned(),
                s.pattern,
            ),
            None => {
                let (shell, trim) = self.derived_helmet_colours(f.art, &ch.skin, info);
                (
                    format!("derived:{shell}:{trim}:{HELMET_SIZE}"),
                    shell,
                    trim,
                    "plain",
                )
            }
        };
        let frame = match self.helmet_frames.get(&key) {
            Some(fr) => *fr,
            None => {
                let img = grid_to_image(&paint(&shell, &trim, pattern, HELMET_SIZE));
                let fr = f.art.pack_image(&img);
                self.helmet_frames.insert(key, fr);
                fr
            }
        };
        let Some(frame) = frame else {
            return;
        };
        let (c, s) = (seat.heading.cos(), seat.heading.sin());
        let size = HELMET_SIZE as f64;
        out.push(
            Draw::frame(
                &frame,
                (
                    seat.x - c * DRIVER_SEAT_OFFSET_PX,
                    seat.y - s * DRIVER_SEAT_OFFSET_PX,
                ),
                seat.y + TILE_HALF + Z_SORT_OFFSET + 0.5,
                SpriteKind::Character,
                eid(ch.id, 0),
            )
            .origin(0.5, 0.5)
            .size(size, size)
            .rot_rad(seat.heading)
            .build(),
        );
    }

    /// `derivedHelmet(skin, ...)`, cached per skin (a skin id names one sheet).
    fn derived_helmet_colours(
        &mut self,
        art: &ArtStore,
        skin: &str,
        info: &pa_assets::SheetInfo,
    ) -> (String, String) {
        if let Some(c) = self.helmet_colours.get(skin) {
            return c.clone();
        }
        let pixels = art
            .sheet_image(skin)
            .map(|img| first_frame_grid(&img, info.frame_w, info.frame_h))
            .unwrap_or_default();
        let colours = derive_colours(&pixels);
        if !pixels.is_empty() {
            self.helmet_colours.insert(skin.to_owned(), colours.clone());
        }
        colours
    }

    /// The tiling texture of a sweep style, created once for the world.
    fn repeat_texture(&mut self, art: &ArtStore, sheet: &str) -> Option<OwnedTexture> {
        if let Some(Some(t)) = self.repeat_textures.get(sheet) {
            return Some(*t);
        }
        let img = art.sheet_image(&effect_sheet_id(sheet))?;
        let host = self.host.as_deref_mut()?;
        let id = host.create(img.width, img.height, &img.pixels, Sampling::Repeat)?;
        let t = OwnedTexture {
            id,
            w: img.width,
            h: img.height,
        };
        self.repeat_textures.insert(sheet.to_owned(), Some(t));
        Some(t)
    }

    /// `drawWarpOverlay`: a scrolled band for the sweep styles, one frame of the sheet for the rest.
    /// A style whose art did not arrive draws no overlay and the figure is drawn whole.
    #[allow(clippy::too_many_arguments)]
    fn draw_warp_overlay(
        &mut self,
        f: &Frame,
        ch: &CharacterView,
        raw_style: &str,
        timer: f64,
        (w, h): (f64, f64),
        sit: f64,
        depth: f64,
        out: &mut Vec<Sprite>,
    ) {
        let style = warp_style(raw_style);
        let p = warpfx::progress(raw_style, timer);
        let (x, y) = (ch.x(), ch.y() + sit);
        let odepth = depth + WARP_OVERLAY_DEPTH_OFFSET;
        match warpfx::overlay_kind(style) {
            OverlayKind::Tile { sheet, band_px } => {
                let Some(t) = self.repeat_texture(f.art, sheet.id) else {
                    return;
                };
                let tx = warpfx::band_scroll_x(f64::from(ch.id), w as u32);
                let ty = warpfx::band_scroll_y(p, h, band_px);
                out.push(
                    Draw::raw(
                        TexRef::Texture(t.id),
                        [tx as f32, ty as f32, w as f32, h as f32],
                        (x, y),
                        (w, h),
                        odepth,
                        SpriteKind::Effect,
                        eid(ch.id, 1),
                    )
                    .origin(0.5, 1.0)
                    .alpha(warpfx::overlay_alpha(raw_style, ch.id, timer))
                    .build(),
                );
            }
            OverlayKind::Frames { sheet, anchor } => {
                let idx = warpfx::overlay_frame(p, sheet.frames);
                let Some(cell) = f.art.cell(&effect_sheet_id(sheet.id), 0, idx, false) else {
                    return;
                };
                let d = Draw::frame(
                    &cell.frame,
                    (x, y),
                    odepth,
                    SpriteKind::Effect,
                    eid(ch.id, 1),
                );
                out.push(
                    match anchor {
                        // The hole sits at the point the figure goes into, at its authored size.
                        Anchor::Centre => {
                            let mut d = d.origin(0.5, 0.5);
                            d.pos = (ch.x(), ch.y() + sit - h / 2.0);
                            d
                        }
                        // Scaled by HEIGHT and uniformly, never stretched to the figure's box.
                        Anchor::Feet => {
                            let s = h / f64::from(sheet.frame_h);
                            d.origin(0.5, 1.0)
                                .size(f64::from(cell.frame.w) * s, f64::from(cell.frame.h) * s)
                        }
                    }
                    .build(),
                );
            }
        }
    }

    /// `drawMarkers`: a centred row above the head, rasterised at the zoom bucket.
    fn draw_markers(
        &mut self,
        f: &Frame,
        text: &mut TextSystem,
        ch: &CharacterView,
        frame_h: f64,
        sit: f64,
        hints: &mut Hints,
        out: &mut Vec<Sprite>,
    ) {
        let specs = markers_for(ch.pose_str(), ch.afk);
        if specs.is_empty() {
            return;
        }
        let res = marker_resolution(f.cam.zoom);
        let frames: Vec<(MarkerSpec, MarkerFrame)> = specs
            .into_iter()
            .filter_map(|s| self.marker_frame(f.art, text, &s, res).map(|m| (s, m)))
            .collect();
        if frames.is_empty() {
            return;
        }
        let row_w = GAP_PX * (frames.len() as f64 - 1.0).max(0.0)
            + frames.iter().map(|(_, m)| m.w).sum::<f64>();
        let above = sit - (ROW_OFFSET_PX * frame_h) / BASELINE_H;
        let mut x = -row_w / 2.0;
        for (i, (spec, m)) in frames.iter().enumerate() {
            let (mut y, mut rot) = (above, 0.0);
            if spec.sip {
                let (r, lift) = sip_offset(f.wall_ms);
                rot = r;
                y -= lift * spec.size;
                hints.ambient = true;
                hints.after(EFFECT_FRAME_MS);
            }
            let mut d = Draw::frame(
                &m.frame,
                (ch.x() + x + m.w / 2.0, ch.y() + y),
                MARKER_DEPTH,
                SpriteKind::Effect,
                eid(ch.id, 16 + i as u8),
            )
            .origin(0.5, 1.0)
            .size(m.w, m.h)
            .rot_rad(rot);
            d.flags = linear();
            out.push(d.build());
            x += m.w + GAP_PX;
        }
    }

    /// The rasterised marker for `(spec, res)`, cached. Its world size is its raster size over `res`.
    fn marker_frame(
        &mut self,
        art: &ArtStore,
        text: &mut TextSystem,
        spec: &MarkerSpec,
        res: u32,
    ) -> Option<MarkerFrame> {
        let key = MarkerKey {
            text: spec.text,
            size_bits: spec.size.to_bits(),
            color: spec.color,
            res,
        };
        if let Some(m) = self.marker_frames.get(&key) {
            return *m;
        }
        let img = rasterize_marker(
            text,
            spec.text,
            &MarkerStyle {
                size_px: (spec.size * f64::from(res)) as f32,
                color: spec.color,
            },
        );
        let m = art
            .pack_image(&RgbaImage {
                width: img.width,
                height: img.height,
                pixels: img.pixels,
            })
            .map(|frame| MarkerFrame {
                frame,
                w: f64::from(img.width) / f64::from(res),
                h: f64::from(img.height) / f64::from(res),
            });
        self.marker_frames.insert(key, m);
        m
    }

    /// The glyph bubble over a head: sprite choice, position, and the fade on `waiting`.
    fn draw_glyph_bubble(
        &mut self,
        f: &Frame,
        ch: &CharacterView,
        frame_h: f64,
        out: &mut Vec<Sprite>,
    ) {
        let Some(kind) = ch.bubble_type.as_deref().and_then(bubble::kind_for) else {
            return;
        };
        let slot = usize::from(kind == BubbleKind::Waiting);
        let frame = match self.bubble_glyphs[slot] {
            Some(fr) => fr,
            None => {
                let fr = f.art.pack_image(&RgbaImage {
                    width: bubble::WIDTH as u32,
                    height: bubble::HEIGHT as u32,
                    pixels: bubble::rgba(kind),
                });
                self.bubble_glyphs[slot] = Some(fr);
                fr
            }
        };
        let Some(frame) = frame else {
            return;
        };
        let bsit = if ch.state == Some(CharacterState::Type) {
            BUBBLE_SITTING_OFFSET_PX
        } else {
            0.0
        };
        let v_off = (BUBBLE_VERTICAL_OFFSET_PX * frame_h) / BASELINE_H;
        let mut alpha = 1.0;
        if ch.bubble_type.as_deref() == Some("waiting") && ch.bubble_timer < BUBBLE_FADE_SEC {
            alpha = ch.bubble_timer / BUBBLE_FADE_SEC;
        }
        out.push(
            Draw::frame(
                &frame,
                (js_round(ch.x()), js_round(ch.y() + bsit - v_off)),
                BUBBLE_DEPTH,
                SpriteKind::Effect,
                eid(ch.id, 32),
            )
            .origin(0.5, 1.0)
            .alpha(alpha)
            .build(),
        );
    }

    // ---- pets (RENDER-36 .. RENDER-38) ------------------------------------------------------------

    fn build_pets(
        &mut self,
        f: &Frame,
        text: &mut TextSystem,
        out: &mut Vec<Sprite>,
        hints: &mut Hints,
    ) {
        let cam = f.cam;
        let scroll = (cam.scroll_x, cam.scroll_y);
        let in_cloud = self.build_scuffle_clouds(f, out, hints);
        for pet in f.scene.pets.values() {
            if visibly_converging(&pet.pawn, scroll, cam.zoom) {
                hints.interpolating = true;
            }
            // Behind the cloud: hidden, and its badge with it.
            if in_cloud.contains(&pet.id) {
                continue;
            }
            let sheet = format!("{}_{}", pet.kind.as_str(), pet.variant);
            let spec = f
                .scene
                .templates
                .pet_spec(pet.kind.as_str(), i64::from(pet.variant));
            let cols = f.art.sheet_columns(&sheet);
            let cell = pose_frame(
                Some(spec),
                pet_pose(pet.state.as_str()),
                i64::from(pet.frame),
                cols,
            );
            // No cell, no pet and no badge (DEV-06: nothing stale is left behind).
            let Some(tex) = f
                .art
                .cell(&sheet, pet.dir.as_i32(), cell.col, cell.synth_sit)
            else {
                continue;
            };
            let lift = f64::from(pet.rest_lift);
            let mut alpha = 1.0;
            if pet.effect.as_deref() == Some("spawn") {
                alpha = (pet.effect_timer / PET_EFFECT_SEC).min(1.0);
            } else if pet.effect.as_deref() == Some("despawn") || pet.state == PetState::Despawn {
                alpha = (1.0 - pet.effect_timer / PET_EFFECT_SEC).max(0.0);
            }
            out.push(
                Draw::frame(
                    &tex.frame,
                    (pet.x(), pet.y() - lift),
                    pet.y() + TILE_HALF + Z_SORT_OFFSET,
                    SpriteKind::Pet,
                    eid(pet.id, 0),
                )
                .origin(0.5, 1.0)
                .alpha(alpha)
                .build(),
            );
            self.draw_pet_badge(f, text, pet, out);
        }
    }

    fn draw_pet_badge(
        &mut self,
        f: &Frame,
        text: &mut TextSystem,
        pet: &PetView,
        out: &mut Vec<Sprite>,
    ) {
        let spec = match pet.state {
            PetState::Win => BADGE_WIN,
            PetState::Lose => BADGE_LOSE,
            _ => return,
        };
        let res = marker_resolution(f.cam.zoom);
        let Some(m) = self.marker_frame(f.art, text, &spec, res) else {
            return;
        };
        let mut d = Draw::frame(
            &m.frame,
            (
                pet.x(),
                pet.y() - f64::from(pet.rest_lift) - PET_BADGE_OFFSET_PX,
            ),
            MARKER_DEPTH,
            SpriteKind::Effect,
            eid(pet.id, 1),
        )
        .origin(0.5, 1.0)
        .size(m.w, m.h);
        d.flags = linear();
        out.push(d.build());
    }

    /// `syncScuffleClouds`: one cloud per VERIFIED pair (both ends name each other), between the two
    /// animals, hiding both. Without the cloud art nothing is hidden: two animals standing there.
    fn build_scuffle_clouds(
        &mut self,
        f: &Frame,
        out: &mut Vec<Sprite>,
        hints: &mut Hints,
    ) -> HashSet<i32> {
        let mut hidden = HashSet::new();
        if !f.scene.pets.values().any(|p| p.state == PetState::Scuffle) {
            return hidden;
        }
        let ms = pose_frame_ms_str("scuffle", PawnKind::Pet);
        let step = if ms == 0 { 100.0 } else { f64::from(ms) };
        let frame = scuffle_cloud_frame(f.wall_ms, SCUFFLE_SHEET.frames);
        let sheet = effect_sheet_id(SCUFFLE_SHEET.id);
        let mut live: HashSet<(i32, i32)> = HashSet::new();
        for pet in f.scene.pets.values() {
            if pet.state != PetState::Scuffle {
                continue;
            }
            let Some(pid) = pet.scuffle_partner else {
                continue;
            };
            let Some(other) = f.scene.pets.get(pid) else {
                continue;
            };
            if other.state != PetState::Scuffle || other.scuffle_partner != Some(pet.id) {
                continue;
            }
            let (a, b) = if pet.id < other.id {
                (pet, other)
            } else {
                (other, pet)
            };
            if !live.insert((a.id, b.id)) {
                continue; // the pair is symmetric: it comes round twice
            }
            let Some(tex) = f.art.cell(&sheet, 0, frame, false) else {
                live.remove(&(a.id, b.id));
                continue;
            };
            out.push(
                Draw::frame(
                    &tex.frame,
                    ((a.x() + b.x()) / 2.0, (a.y() + b.y()) / 2.0 + TILE_HALF),
                    a.y().max(b.y()) + TILE_HALF + Z_SORT_OFFSET + 0.1,
                    SpriteKind::Effect,
                    eid(a.id, 2) ^ (u64::from(b.id as u32) << 40),
                )
                .origin(0.5, 1.0)
                .build(),
            );
            hidden.insert(a.id);
            hidden.insert(b.id);
            hints.after(step - f.wall_ms.rem_euclid(step));
        }
        hidden
    }
}
