//! The previews on the filter cards (`.pa-conf-filters .prev`): the generated background itself
//! for the picture presets, and for the blur presets the Office scene blurred by about what the
//! segmenter will do to a real one (`blur(radius / 6 px)` on a box 8 px larger than the preview on
//! every side, so the soft edge never shows). Each is one small texture per filter, made on first
//! use and kept in the context.

use egui::{Color32, ColorImage, Rect, TextureHandle, TextureOptions, Ui};
use pa_conference::BgFilter;
use pa_kit::tokens::*;

use crate::skin;

/// The preview's inside: `width:100%` of the card, 2 px of border each side.
const INNER: (usize, usize) = (90, 44);
/// The blurred scene's box: 8 px more on every side.
const BLUR_BOX: (usize, usize) = (110, 64);

/// Area-averages `src` (RGBA, `sw` x `sh`) into `w` x `h` the way `background-size: cover` crops it.
fn cover(src: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<[f32; 3]> {
    let scale = (w as f32 / sw as f32).max(h as f32 / sh as f32);
    let (vw, vh) = (w as f32 / scale, h as f32 / scale);
    let (x0, y0) = ((sw as f32 - vw) / 2.0, (sh as f32 - vh) / 2.0);
    let mut out = Vec::with_capacity(w * h);
    const N: usize = 4;
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for j in 0..N {
                for i in 0..N {
                    let sx = x0 + (x as f32 + (i as f32 + 0.5) / N as f32) / w as f32 * vw;
                    let sy = y0 + (y as f32 + (j as f32 + 0.5) / N as f32) / h as f32 * vh;
                    let (sx, sy) = ((sx as usize).min(sw - 1), (sy as usize).min(sh - 1));
                    for (c, a) in acc.iter_mut().enumerate() {
                        *a += f32::from(src[(sy * sw + sx) * 4 + c]);
                    }
                }
            }
            out.push(acc.map(|a| a / (N * N) as f32));
        }
    }
    out
}

/// A separable Gaussian blur with clamped edges.
fn blur(px: &[[f32; 3]], w: usize, h: usize, sigma: f32) -> Vec<[f32; 3]> {
    let r = (sigma * 3.0).ceil().max(1.0) as isize;
    let k: Vec<f32> = (-r..=r)
        .map(|d| (-(d * d) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    let pass = |src: &[[f32; 3]], horizontal: bool| -> Vec<[f32; 3]> {
        let mut out = vec![[0.0; 3]; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0.0f32; 3];
                for (i, kv) in k.iter().enumerate() {
                    let d = i as isize - r;
                    let (sx, sy) = if horizontal {
                        ((x as isize + d).clamp(0, w as isize - 1) as usize, y)
                    } else {
                        (x, (y as isize + d).clamp(0, h as isize - 1) as usize)
                    };
                    for (c, a) in acc.iter_mut().enumerate() {
                        *a += src[sy * w + sx][c] * kv;
                    }
                }
                out[y * w + x] = acc.map(|a| a / sum);
            }
        }
        out
    };
    pass(&pass(px, true), false)
}

fn render(filter: BgFilter) -> Option<ColorImage> {
    let (w, h) = INNER;
    let px: Vec<[f32; 3]> = if let Some(sigma) = filter.blur_radius().map(|r| r / 6.0) {
        let scene = BgFilter::Office.generated_background()?;
        let (bw, bh) = BLUR_BOX;
        let big = cover(
            &scene.pixels,
            scene.width as usize,
            scene.height as usize,
            bw,
            bh,
        );
        let soft = blur(&big, bw, bh, sigma);
        let (ox, oy) = ((bw - w) / 2, (bh - h) / 2);
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| soft[(y + oy) * bw + x + ox])
            .collect()
    } else if filter.is_image() {
        let img = filter.generated_background()?;
        cover(&img.pixels, img.width as usize, img.height as usize, w, h)
    } else {
        return None;
    };
    let rgba: Vec<u8> = px
        .iter()
        .flat_map(|p| {
            [
                p[0].round() as u8,
                p[1].round() as u8,
                p[2].round() as u8,
                255,
            ]
        })
        .collect();
    Some(ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}

/// The texture of `filter`'s preview, if it has a picture.
fn texture(ui: &Ui, filter: BgFilter) -> Option<TextureHandle> {
    let id = egui::Id::unique(("pa-call/preview", filter.id()));
    if let Some(t) = ui.ctx().data(|d| d.get_temp::<Option<TextureHandle>>(id)) {
        return t;
    }
    let t = render(filter).map(|img| {
        ui.ctx().load_texture(
            format!("pa-call/preview/{}", filter.id()),
            img,
            TextureOptions::LINEAR,
        )
    });
    ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// Paints the preview of `filter` in `rect`: a deep inset with a 2 px border, and the picture or,
/// for a card with none (`No filter`, the stored image), its icon.
pub(crate) fn paint(ui: &mut Ui, rect: Rect, filter: BgFilter, custom_stored: bool) {
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.3 * REM, DEEP_INSET);
    match texture(ui, filter) {
        Some(t) => {
            p.image(
                t.id(),
                rect.shrink(BORDER_WIDTH),
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            let _ = custom_stored;
            skin::text_centered_ink(ui, rect, filter.icon(), 1.25 * REM, TEXT);
        }
    }
    p.rect_stroke(
        rect,
        0.3 * REM,
        egui::Stroke::new(BORDER_WIDTH, BORDER),
        egui::StrokeKind::Inside,
    );
}
