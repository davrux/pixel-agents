//! One-shot rasterisers for world text: map labels (a 1 px stroke) and head markers (a dark halo).
//!
//! These never touch the glyph atlas. World-anchored text is drawn by the world batcher from its
//! own atlas pages, so a moving camera never re-runs the UI; the caller uploads the returned image
//! once and caches it (the TypeScript client does the same, per text, size and zoom bucket).

use crate::fonts::LabelFamily;
use crate::layout::{Align, Layout, RichText, TextParams};
use crate::raster::{GlyphBitmap, Paint};
use crate::system::TextSystem;

/// World label style (names, bubbles, markers, map text).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelStyle {
    /// Font size px.
    pub size: f32,
    /// Fill.
    pub color: [u8; 4],
    /// 1 px stroke colour, if any.
    pub stroke: Option<[u8; 4]>,
    /// Max width before wrapping.
    pub max_width: Option<f32>,
    /// The font family of a map text label (`LabelFamily::from_css` of the layout's
    /// `fontFamily`); `Pixel` for names, bubbles and markers.
    pub family: LabelFamily,
}

/// An RGBA8 image produced for the world atlas.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LabelImage {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Straight RGBA8.
    pub pixels: Vec<u8>,
}

/// A head marker (`☕`, `💧`, `💤 afk`, a pet badge): the glyph, centred in its box, with a dark
/// halo so a light glyph stays readable over a pale floor.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkerStyle {
    /// Em-box height in raster pixels (the world size times the zoom bucket).
    pub size_px: f32,
    /// Fill, ignored by colour glyphs.
    pub color: [u8; 4],
}

/// The marker fill when nothing else is asked (`#efeeea`).
pub const MARKER_COLOR: [u8; 4] = [0xef, 0xee, 0xea, 255];

/// A premultiplied RGBA canvas in floating point, so stacked passes do not lose bits.
struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Canvas {
        Canvas {
            w: w as usize,
            h: h as usize,
            px: vec![[0.0; 4]; (w * h) as usize],
        }
    }

    /// Source-over of one premultiplied pixel.
    fn over(&mut self, x: i64, y: i64, src: [f32; 4]) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return;
        }
        let d = &mut self.px[y as usize * self.w + x as usize];
        let k = 1.0 - src[3];
        for i in 0..4 {
            d[i] = src[i] + d[i] * k;
        }
    }

    /// Draws a glyph: a mask in `color`, or a premultiplied colour bitmap as it is.
    fn glyph(&mut self, bm: &GlyphBitmap, ox: i64, oy: i64, color: [u8; 4]) {
        let [r, g, b, a] = color.map(|c| f32::from(c) / 255.0);
        let (left, top) = (ox + i64::from(bm.left), oy - i64::from(bm.top));
        for row in 0..bm.height as usize {
            for col in 0..bm.width as usize {
                let src = if bm.is_color {
                    let i = (row * bm.width as usize + col) * 4;
                    [
                        f32::from(bm.data[i]) / 255.0,
                        f32::from(bm.data[i + 1]) / 255.0,
                        f32::from(bm.data[i + 2]) / 255.0,
                        f32::from(bm.data[i + 3]) / 255.0,
                    ]
                } else {
                    let cov = f32::from(bm.data[row * bm.width as usize + col]) / 255.0 * a;
                    [r * cov, g * cov, b * cov, cov]
                };
                if src[3] > 0.0 {
                    self.over(left + col as i64, top + row as i64, src);
                }
            }
        }
    }

    fn into_image(self) -> LabelImage {
        let mut pixels = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let a = p[3];
            if a <= 0.0 {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            for c in &p[..3] {
                pixels.push(((c / a).clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
            pixels.push((a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
        LabelImage {
            width: self.w as u32,
            height: self.h as u32,
            pixels,
        }
    }
}

/// Draws every glyph of `layout` at `origin` (physical px, scale 1) in the given paint.
fn draw(
    sys: &mut TextSystem,
    layout: &Layout,
    canvas: &mut Canvas,
    origin: (f32, f32),
    paint: Paint,
) {
    for p in &layout.placed {
        let inst = &layout.instances[p.instance as usize];
        let Some(bm) = sys.raster.render(inst, p.glyph as swash::GlyphId, paint) else {
            continue;
        };
        let (ox, oy) = (
            (p.x + origin.0).round() as i64,
            (p.y + origin.1).round() as i64,
        );
        // A stroke is a mask like any other, in the colour the caller put on the glyph.
        canvas.glyph(&bm, ox, oy, p.color);
    }
}

/// One-shot raster of a world label.
///
/// Wrapped at `max_width`, left aligned like Phaser's `Text`, the glyphs filled over a stroke of
/// width one when `stroke` is set (the stroke is drawn first, as canvas `strokeText` then
/// `fillText` does). The image is padded by the stroke so it is not cut off. Colour glyphs ignore
/// both colours.
pub fn rasterize_label(sys: &mut TextSystem, text: &str, style: LabelStyle) -> LabelImage {
    let mut params = TextParams {
        size: style.size,
        line_height: 0.0,
        color: style.color,
    };
    // Phaser's `Text` sizes every line from the PRIMARY font alone (it measures the stack once), so
    // a line that falls back to an emoji does not grow. A fixed line height of the primary font's
    // rounded ascent plus descent gives the same box (Chromium's `fontBoundingBox`), where the
    // default would let the fallback font's taller metrics push the whole line down.
    let probe = sys.layout_text_only(
        &RichText::plain("x"),
        params,
        None,
        Align::Start,
        1.0,
        style.family,
    );
    if let Some((asc, desc)) = probe.primary_font_ascent_descent() {
        params.line_height = (asc.round() + desc.round()).max(1.0);
    }
    let layout = sys.layout_text_only(
        &RichText::plain(text),
        params,
        style.max_width,
        Align::Start,
        1.0,
        style.family,
    );
    let pad: u32 = if style.stroke.is_some() { 1 } else { 0 };
    let (lw, lh) = layout.size();
    let w = (lw.ceil() as u32).max(1) + 2 * pad;
    let h = (lh.ceil() as u32).max(1) + 2 * pad;
    let mut canvas = Canvas::new(w, h);
    let origin = (pad as f32, pad as f32);
    if let Some(stroke) = style.stroke {
        let outline = layout_with_color(&layout, stroke);
        draw(sys, &outline, &mut canvas, origin, Paint::Stroke(1.0));
    }
    draw(sys, &layout, &mut canvas, origin, Paint::Fill);
    canvas.into_image()
}

/// A copy of the glyph list of `layout` painted in one colour.
fn layout_with_color(layout: &Layout, color: [u8; 4]) -> Layout {
    Layout {
        text: String::new(),
        inner: parley::Layout::new(),
        scale: layout.scale,
        dir: layout.dir,
        spans: Vec::new(),
        instances: layout.instances.clone(),
        placed: layout
            .placed
            .iter()
            .map(|p| crate::layout::Placed { color, ..*p })
            .collect(),
        quads: Vec::new(),
        decorations: Vec::new(),
        links: Vec::new(),
        mentions: Vec::new(),
        size: layout.size,
        generation: layout.generation,
    }
}

/// Separable gaussian blur of a single plane; `sigma` in px.
fn blur_plane(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let radius = (sigma * 3.0).ceil().max(1.0) as i64;
    let kernel: Vec<f32> = {
        let raw: Vec<f32> = (-radius..=radius)
            .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
            .collect();
        let sum: f32 = raw.iter().sum();
        raw.into_iter().map(|k| k / sum).collect()
    };
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0;
            for (k, kv) in kernel.iter().enumerate() {
                let sx = x as i64 + k as i64 - radius;
                if sx >= 0 && (sx as usize) < w {
                    acc += src[y * w + sx as usize] * kv;
                }
            }
            tmp[y * w + x] = acc;
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0;
            for (k, kv) in kernel.iter().enumerate() {
                let sy = y as i64 + k as i64 - radius;
                if sy >= 0 && (sy as usize) < h {
                    acc += tmp[sy as usize * w + x] * kv;
                }
            }
            out[y * w + x] = acc;
        }
    }
    out
}

/// Rasterises a head marker the way `client/src/render/markerIcons.ts` does: a box `ceil(width) +
/// 2·pad` by `ceil(size) + 2·pad` with `pad = ceil(size · 0.16)`, the text centred in it, drawn
/// twice over a black halo of blur `max(1, size · 0.2)` (a canvas blur of `b` is a gaussian of
/// sigma `b / 2`).
///
/// The caller shows the image at `width / res` by `height / res` world pixels; this function knows
/// only raster pixels.
pub fn rasterize_marker(sys: &mut TextSystem, text: &str, style: &MarkerStyle) -> LabelImage {
    let px = style.size_px.max(1.0);
    let params = TextParams {
        size: px,
        line_height: 0.0,
        color: style.color,
    };
    let layout = sys.layout_text_only(
        &RichText::plain(text),
        params,
        None,
        Align::Start,
        1.0,
        LabelFamily::Pixel,
    );
    let text_w = layout.size().0.max(1.0);
    let pad = (px * 0.16).ceil() as u32;
    let w = text_w.ceil() as u32 + 2 * pad;
    let h = px.ceil() as u32 + 2 * pad;

    // Canvas `textBaseline = 'middle'` puts the baseline half the primary font's (ascent -
    // descent) below the centre line; the primary font is the text font, not a fallback, and its
    // ascent and descent are the font's own, not the whole pixels of a line box (Chromium: 2.34 px
    // for FS Pixel Sans at 7.5 px, where the rounded 6 and 1 would give 2.5).
    let probe = sys.layout_text_only(
        &RichText::plain("x"),
        params,
        None,
        Align::Start,
        1.0,
        LabelFamily::Pixel,
    );
    let (asc, desc) = probe
        .primary_font_ascent_descent()
        .unwrap_or((px * 0.8, px * 0.2));
    let baseline = h as f32 / 2.0 + (asc - desc) / 2.0;
    let first_baseline = layout.first_baseline().unwrap_or(asc);
    let origin = ((w as f32 - text_w) / 2.0, baseline - first_baseline);

    let mut text_layer = Canvas::new(w, h);
    draw(sys, &layout, &mut text_layer, origin, Paint::Fill);

    let alpha: Vec<f32> = text_layer.px.iter().map(|p| p[3]).collect();
    let blur = (px * 0.2).max(1.0);
    let shadow = blur_plane(&alpha, w as usize, h as usize, blur / 2.0);

    let mut out = Canvas::new(w, h);
    for _ in 0..2 {
        for (i, s) in shadow.iter().enumerate() {
            if *s > 0.0 {
                let (x, y) = ((i % w as usize) as i64, (i / w as usize) as i64);
                out.over(x, y, [0.0, 0.0, 0.0, *s]);
            }
        }
        for (i, p) in text_layer.px.iter().enumerate() {
            if p[3] > 0.0 {
                let (x, y) = ((i % w as usize) as i64, (i / w as usize) as i64);
                out.over(x, y, *p);
            }
        }
    }
    out.into_image()
}
