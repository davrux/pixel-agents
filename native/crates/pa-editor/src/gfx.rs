//! Frames as egui textures: one NEAREST texture per distinct picture, shared by the editor, the
//! avatar block, the swatch rows and the Assets panel, and bounded (least recently used first).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use egui::{
    Color32, ColorImage, Context, Id, Painter, Pos2, Rect, Stroke, TextureHandle, TextureId,
    TextureOptions, Ui, Vec2, vec2,
};
use pa_kit::tokens::{BORDER, BORDER_WIDTH};

use crate::sprite::Frame;

/// The most textures kept; the least recently used 64 go when it is exceeded. Keyed by content, so
/// the bound is what makes "a texture per distinct picture" safe (CLAUDE.md memory contract).
const MAX_TEXTURES: usize = 256;

struct Entry {
    tex: TextureHandle,
    tick: u64,
}

#[derive(Default)]
struct Inner {
    map: HashMap<u64, Entry>,
    clock: u64,
}

/// The shared cache, stored in the egui context.
#[derive(Clone, Default)]
pub struct Textures(Arc<Mutex<Inner>>);

impl Textures {
    /// The context's cache.
    pub fn of(ctx: &Context) -> Textures {
        ctx.data_mut(|d| {
            d.get_temp_mut_or_insert_with(Id::unique("pa-editor/textures"), Textures::default)
                .clone()
        })
    }

    /// The texture of a frame (uploaded on first use).
    pub fn frame(&self, ctx: &Context, f: &Frame) -> TextureId {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        f.hash(&mut h);
        let key = h.finish();
        let mut g = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.clock += 1;
        let tick = g.clock;
        if let Some(e) = g.map.get_mut(&key) {
            e.tick = tick;
            return e.tex.id();
        }
        let mut bytes = Vec::with_capacity(f.px.len() * 4);
        for p in &f.px {
            bytes.extend_from_slice(p);
        }
        let img = ColorImage::from_rgba_unmultiplied([f.w.max(1), f.h.max(1)], &bytes);
        let img = if f.w == 0 || f.h == 0 {
            ColorImage::filled([1, 1], Color32::TRANSPARENT)
        } else {
            img
        };
        let tex = ctx.load_texture("pa-editor/frame", img, TextureOptions::NEAREST);
        let id = tex.id();
        g.map.insert(key, Entry { tex, tick });
        if g.map.len() > MAX_TEXTURES {
            let mut ticks: Vec<(u64, u64)> = g.map.iter().map(|(k, e)| (e.tick, *k)).collect();
            ticks.sort_unstable();
            for (_, k) in ticks.into_iter().take(64) {
                g.map.remove(&k);
            }
        }
        id
    }

    /// How many textures are held.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .map
            .len()
    }
}

/// The checkerboard behind a sprite (`repeating-conic-gradient(#262422 0% 25%, #201e1c 0% 50%)`
/// with a tile of two squares each way): the square at the tile's origin is the darker one. `rect`
/// is where it is painted and `origin` where the tiling starts (the padding box of the element).
pub fn checker(painter: &Painter, rect: Rect, origin: Pos2, sq: f32) {
    const A: Color32 = Color32::from_rgb(0x26, 0x24, 0x22);
    const B: Color32 = Color32::from_rgb(0x20, 0x1e, 0x1c);
    painter.rect_filled(rect, 0.0, A);
    let painter = painter.with_clip_rect(rect);
    let c0 = ((rect.left() - origin.x) / sq).floor() as i32;
    let r0 = ((rect.top() - origin.y) / sq).floor() as i32;
    let c1 = ((rect.right() - origin.x) / sq).ceil() as i32;
    let r1 = ((rect.bottom() - origin.y) / sq).ceil() as i32;
    for r in r0..r1 {
        for c in c0..c1 {
            if (r + c).rem_euclid(2) == 0 {
                painter.rect_filled(
                    Rect::from_min_size(origin + vec2(c as f32 * sq, r as f32 * sq), vec2(sq, sq)),
                    0.0,
                    B,
                );
            }
        }
    }
}

/// Draws a frame into `rect` (texture, nearest), optionally faded.
pub fn paint_frame(ui: &Ui, tex: &Textures, f: &Frame, rect: Rect, tint: Color32) {
    let id = tex.frame(ui.ctx(), f);
    ui.painter().image(
        id,
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        tint,
    );
}

/// A boxed frame thumbnail on the deep-inset ground with the 2 px border (`.pa-c-cards canvas`,
/// the strip). Returns the response of the whole box.
pub fn thumb_box(
    ui: &mut Ui,
    tex: &Textures,
    f: &Frame,
    size: Vec2,
    selected: Option<Color32>,
) -> egui::Response {
    let pad = BORDER_WIDTH;
    let (rect, resp) =
        ui.allocate_exact_size(size + vec2(2.0 * pad, 2.0 * pad), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, 0.0, pa_kit::tokens::DEEP_INSET);
        p.rect_stroke(
            rect,
            0.0,
            Stroke::new(BORDER_WIDTH, BORDER),
            egui::StrokeKind::Inside,
        );
        paint_frame(ui, tex, f, rect.shrink(pad), Color32::WHITE);
        if let Some(c) = selected {
            p.rect_stroke(
                rect.expand(2.0),
                0.0,
                Stroke::new(2.0, c),
                egui::StrokeKind::Outside,
            );
        }
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_texture_cache_is_bounded_and_keyed_by_content() {
        let ctx = Context::default();
        let t = Textures::of(&ctx);
        let mut f = Frame::empty(4, 4);
        let a = t.frame(&ctx, &f);
        assert_eq!(a, t.frame(&ctx, &f), "the same picture is one texture");
        assert_eq!(t.len(), 1);
        for i in 0..1000u32 {
            f.set(
                (i % 4) as usize,
                ((i / 4) % 4) as usize,
                [i as u8, (i >> 8) as u8, 7, 255],
            );
            f.set(0, 0, [(i & 255) as u8, (i >> 8) as u8, 1, 255]);
            t.frame(&ctx, &f);
        }
        assert!(t.len() <= MAX_TEXTURES, "{} textures held", t.len());
    }
}
