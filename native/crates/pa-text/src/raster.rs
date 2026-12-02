//! Glyph rasterisation with swash: outlines, colour outlines and colour bitmaps (CBDT, sbix).

use parley::FontData;
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Angle, Format, Stroke, Transform};
use swash::{FontRef, GlyphId};

/// Everything that decides what a glyph looks like, short of which glyph it is.
#[derive(Clone)]
pub(crate) struct FontInstance {
    pub data: FontData,
    /// Normalised variation coordinates.
    pub coords: Vec<i16>,
    /// Synthetic bold.
    pub embolden: bool,
    /// Synthetic italic, degrees.
    pub skew: Option<f32>,
    /// Pixel size (ppem) the glyph is drawn at.
    pub size: f32,
}

impl FontInstance {
    /// A hashable identity of the instance: blob, collection index, coords, synthesis and size.
    pub(crate) fn key(&self) -> InstanceKey {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for c in &self.coords {
            h = (h ^ (*c as u16 as u64)).wrapping_mul(0x100_0000_01b3);
        }
        InstanceKey {
            blob: self.data.data.id(),
            index: self.data.index,
            coords: h,
            embolden: self.embolden,
            skew: self.skew.map(f32::to_bits),
            size: self.size.to_bits(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct InstanceKey {
    blob: u64,
    index: u32,
    coords: u64,
    embolden: bool,
    skew: Option<u32>,
    size: u32,
}

/// A rendered glyph: placement relative to the glyph origin on the baseline, y up.
pub(crate) struct GlyphBitmap {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA8 for a colour glyph, or straight coverage (1 byte per pixel) for a mask.
    pub data: Vec<u8>,
    pub is_color: bool,
}

/// What to draw of an outline.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Paint {
    /// The filled glyph.
    Fill,
    /// The outline only, with this line width in pixels.
    Stroke(f32),
}

/// How far synthetic bold moves each side of an outline, in pixels, at pixel size `size`.
///
/// This is Skia's fake bold, which is what the original client's titles and names are drawn with
/// (it runs in Chromium): the outline is stroked and filled with a line `size × k` wide, where `k`
/// goes from 1/24 at 9 px to 1/32 at 36 px, so each side moves by half of that. swash's `embolden`
/// takes the per-side distance. It was `size / 32` per side here, close to twice the original's
/// weight, and every side-by-side picture showed it. Measured on a 21 px title: 938 px of ink in
/// the original, 1231 before, 932 with this.
fn faux_bold_strength(size: f32) -> f32 {
    const SMALL: (f32, f32) = (9.0, 1.0 / 24.0);
    const LARGE: (f32, f32) = (36.0, 1.0 / 32.0);
    let t = ((size - SMALL.0) / (LARGE.0 - SMALL.0)).clamp(0.0, 1.0);
    size * (SMALL.1 + t * (LARGE.1 - SMALL.1)) / 2.0
}

/// Renders glyphs; owns swash's scratch.
#[derive(Default)]
pub(crate) struct Rasterizer {
    cx: ScaleContext,
}

fn premultiply(rgba: &mut [u8]) {
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    for p in pixels {
        let a = u32::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
}

impl Rasterizer {
    /// Renders `glyph` of `inst`. `None` for a glyph with no pixels (a space) or no font data.
    pub(crate) fn render(
        &mut self,
        inst: &FontInstance,
        glyph: GlyphId,
        paint: Paint,
    ) -> Option<GlyphBitmap> {
        let font = FontRef::from_index(inst.data.data.data(), inst.data.index as usize)?;
        let id = [inst.data.data.id(), u64::from(inst.data.index)];
        let mut scaler = self
            .cx
            .builder_with_id(font, id)
            .size(inst.size)
            .hint(false)
            .normalized_coords(inst.coords.iter())
            .build();
        let mut sources: Vec<Source> = Vec::with_capacity(3);
        if paint == Paint::Fill {
            sources.push(Source::ColorOutline(0));
            sources.push(Source::ColorBitmap(StrikeWith::BestFit));
        }
        sources.push(Source::Outline);
        let mut render = Render::new(&sources);
        render.format(Format::Alpha);
        if let Paint::Stroke(w) = paint {
            render.style(Stroke::new(w));
        }
        if inst.embolden {
            render.embolden(faux_bold_strength(inst.size));
        }
        if let Some(deg) = inst.skew {
            render.transform(Some(Transform::skew(
                Angle::from_degrees(deg),
                Angle::from_degrees(0.0),
            )));
        }
        let image = render.render(&mut scaler, glyph)?;
        let p = image.placement;
        if p.width == 0 || p.height == 0 {
            return None;
        }
        let mut data = image.data;
        let is_color = match image.content {
            Content::Color => {
                // swash hands back straight alpha for bitmaps and for colour outlines.
                premultiply(&mut data);
                true
            }
            Content::Mask => false,
            Content::SubpixelMask => {
                // Not requested (Format::Alpha); collapse defensively to the green channel.
                data = data.as_chunks::<4>().0.iter().map(|p| p[1]).collect();
                false
            }
        };
        Some(GlyphBitmap {
            left: p.left,
            top: p.top,
            width: p.width,
            height: p.height,
            data,
            is_color,
        })
    }
}

/// Expands a coverage mask to premultiplied white `(a, a, a, a)`.
pub(crate) fn mask_to_rgba(mask: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(mask.len() * 4);
    for &a in mask {
        out.extend_from_slice(&[a, a, a, a]);
    }
    out
}
