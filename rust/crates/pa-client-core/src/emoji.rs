//! Colour emoji for the chrome. The original draws 🔊 🎧 🚪 … with the system's colour emoji font;
//! egui's own emoji font is monochrome, so the emoji the chrome shows are baked into PNGs
//! (`scripts/rust-emoji.sh`, `emoji_table.rs`) and drawn as images, in the box the browser gives an
//! inline emoji: 1.25 em wide, 1 em high (the pictures carry a quarter em of margin on every side,
//! because the glyphs overhang that box). A character that is not in the table falls back to text.
//!
//! Presentation only; nothing here knows what an icon means.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bevy_egui::egui::{Align2, Color32, Context, FontId, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2, pos2};

use crate::emoji_table::EMOJI;

/// Width of an inline emoji, in em.
pub const ADVANCE_EM: f32 = 1.25;
/// The margin baked around the inline box, in em.
const MARGIN_EM: f32 = 0.25;

/// Set by the probe (PIXEL_RS_PROBE): every picture also leaves an invisible text shape of its
/// character, so a script can find and click an icon by the glyph it replaces. Never set otherwise.
pub static ALT_TEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

type Cache = Arc<Mutex<HashMap<(u32, u8), Option<TextureHandle>>>>;

fn entry(cp: u32) -> Option<&'static (u32, u32, bool, &'static [u8])> {
    EMOJI.binary_search_by_key(&cp, |e| e.0).ok().map(|i| &EMOJI[i])
}

fn bytes(cp: u32) -> Option<&'static [u8]> {
    entry(cp).map(|e| e.3)
}

/// The advance of `ch` in em: 1.25 for an emoji, the browser's own for a baked symbol.
pub fn advance_em(ch: char) -> f32 {
    entry(ch as u32).map_or(ADVANCE_EM, |e| e.1 as f32 / 1000.0)
}

/// Whether `ch` is drawn as a picture.
pub fn has(ch: char) -> bool {
    bytes(ch as u32).is_some()
}

fn decode(data: &[u8]) -> Option<bevy_egui::egui::ColorImage> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(data)).read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    Some(bevy_egui::egui::ColorImage::from_rgba_unmultiplied(
        [info.width as usize, info.height as usize],
        &buf[..info.buffer_size()],
    ))
}

/// Half the size of `img`, each pixel the mean of four, averaged on premultiplied colour so a
/// transparent neighbour does not darken the edge.
fn halve(img: &bevy_egui::egui::ColorImage) -> bevy_egui::egui::ColorImage {
    let [w, h] = img.size;
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut px = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        for x in 0..nw {
            let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let c = img.pixels[((y * 2 + dy).min(h - 1)) * w + (x * 2 + dx).min(w - 1)];
                let al = c.a() as u32;
                r += c.r() as u32 * al;
                g += c.g() as u32 * al;
                b += c.b() as u32 * al;
                a += al;
            }
            px.push(match (r.checked_div(a), g.checked_div(a), b.checked_div(a)) {
                (Some(r), Some(g), Some(b)) => Color32::from_rgba_unmultiplied(r as u8, g as u8, b as u8, (a / 4) as u8),
                _ => Color32::TRANSPARENT,
            });
        }
    }
    bevy_egui::egui::ColorImage { size: [nw, nh], pixels: px, source_size: Vec2::new(nw as f32, nh as f32) }
}

/// The mip level a picture drawn at `size` px wants: the baked pictures are 64 px type, and a
/// browser minifies with mipmaps, so each halving below the baked size is a level of its own
/// (a bilinear read of one 3x smaller picture aliases where the browser's does not).
fn level_for(size: f32) -> u8 {
    ((BAKED_EM / size.max(1.0)).log2().floor().max(0.0) as u8).min(3)
}

/// The type size the emoji are baked at (`emoji.mts`).
const BAKED_EM: f32 = 64.0;

/// The texture of one emoji at the mip level `level`, uploaded on first use (bounded by the table
/// times four levels).
pub fn texture(ctx: &Context, ch: char, level: u8) -> Option<bevy_egui::egui::TextureId> {
    let cache: Cache = ctx.data_mut(|d| d.get_temp_mut_or_insert_with(bevy_egui::egui::Id::new("pa-emoji"), Cache::default).clone());
    let mut map = cache.lock().ok()?;
    let entry = map.entry((ch as u32, level)).or_insert_with(|| {
        let mut img = decode(bytes(ch as u32)?)?;
        for _ in 0..level {
            img = halve(&img);
        }
        Some(ctx.load_texture(format!("emoji-{:x}-{level}", ch as u32), img, TextureOptions::LINEAR))
    });
    entry.as_ref().map(|t| t.id())
}

/// Paint one emoji into its inline box (`size` high, [`ADVANCE_EM`] times that wide), left-top at `at`.
pub fn paint(painter: &Painter, ch: char, at: Pos2, size: f32, tint: Color32) {
    paint_dim(painter, ch, at, size, tint, 1.0);
}

/// [`paint`] with a colour picture faded to `alpha` (a block under `opacity`: a picture cannot be
/// mixed like a text colour, and its own tint is ignored).
pub fn paint_dim(painter: &Painter, ch: char, at: Pos2, size: f32, tint: Color32, alpha: f32) {
    let Some(id) = texture(painter.ctx(), ch, level_for(size)) else { return };
    if ALT_TEXT.load(std::sync::atomic::Ordering::Relaxed) {
        painter.text(at, Align2::LEFT_TOP, ch, FontId::proportional(size), Color32::TRANSPARENT);
    }
    let m = MARGIN_EM * size;
    let tint = if entry(ch as u32).is_some_and(|e| e.2) { tint } else { Color32::WHITE.gamma_multiply(alpha) };
    let rect = Rect::from_min_size(at - Vec2::splat(m), Vec2::new(advance_em(ch) * size + 2.0 * m, size + 2.0 * m));
    painter.image(id, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
}

enum Part {
    Text(String),
    Emoji(char),
}

/// The key of `ch`'s colour form (`ch` + U+FE0F), if one is baked: `emoji.mts` files it under a
/// private-use alias, because the character itself may also be a text symbol (✉ against ✉️).
fn colour_form(ch: char) -> Option<char> {
    let cp = ch as u32;
    // Emoji live in U+00A9..U+3299 and U+1F000..U+1FAFF; nothing else has an alias.
    if !(0xa9..0x3300).contains(&cp) && !(0x1f000..0x1fb00).contains(&cp) {
        return None;
    }
    char::from_u32(0xf0000 | (cp & 0xffff)).filter(|a| has(*a))
}

fn split(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut run = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{fe0f}' {
            continue;
        }
        // The variation selector asks for the colour picture of a character that is a text symbol
        // without it. Text a server sends carries it wherever its author picked an emoji.
        let wants_colour = chars.peek() == Some(&'\u{fe0f}');
        let picture = if wants_colour { colour_form(ch) } else { None }.or_else(|| has(ch).then_some(ch));
        if let Some(pic) = picture {
            if !run.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut run)));
            }
            parts.push(Part::Emoji(pic));
        } else {
            run.push(ch);
        }
    }
    if !run.is_empty() {
        parts.push(Part::Text(run));
    }
    parts
}

/// Width of `text` with its emoji as pictures.
pub fn text_width(painter: &Painter, text: &str, font: &FontId, color: Color32) -> f32 {
    split(text)
        .iter()
        .map(|p| match p {
            Part::Text(t) => painter.layout_no_wrap(t.clone(), font.clone(), color).size().x,
            Part::Emoji(c) => advance_em(*c) * font.size,
        })
        .sum()
}

/// Where the browser's rounding of a run's position falls against the tessellator's round-half-up,
/// measured over the dialog shots (every fraction of the box's absolute position): any vertical shift
/// from 0.05 to 0.20 gives every line of six dialogs on its row, 0 and 0.25 each miss a line; and
/// horizontally any shift made the diff worse (0.018 to 0.030), so x is left alone.
const SNAP_DY: f32 = 0.15;

thread_local! {
    /// Inside a surface whose layer is moved by a fractional transform (a centred dialog), text keeps
    /// its unrounded position and the tessellator rounds it in screen space, which is where the
    /// browser rounds a run's position too (its absolute, fractional place).
    static SCREEN_SNAP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Switch screen-space snapping of text positions on or off (see [`SCREEN_SNAP`]).
pub fn set_screen_snap(on: bool) {
    SCREEN_SNAP.with(|c| c.set(on));
}

/// Paint `text` starting at `x` and vertically centred on `cy`; emoji become pictures. Returns the width.
/// Leaves `text` in the frame's shapes once as an invisible run, only while the probe runs: the
/// probe's dump reads whole texts, and a heading painted one character at a time (tracked bold,
/// spaced capitals) would otherwise show up as single letters.
pub fn record_text(painter: &Painter, x: f32, cy: f32, text: &str, font: &FontId) {
    if ALT_TEXT.load(std::sync::atomic::Ordering::Relaxed) {
        let galley = painter.layout_no_wrap(text.to_string(), font.clone(), Color32::TRANSPARENT);
        let top = cy - galley.size().y / 2.0;
        painter.galley(pos2(x, top), galley, Color32::TRANSPARENT);
    }
}

pub fn paint_text(painter: &Painter, x: f32, cy: f32, text: &str, font: &FontId, color: Color32) -> f32 {
    paint_text_dim(painter, x, cy, text, font, color, 1.0)
}

/// `font-style: italic` on a face that has no italic: the browser slants the glyphs by a quarter
/// of their height about the baseline (Skia's fake italic). Plain text only (no emoji).
pub fn paint_text_italic(painter: &Painter, x: f32, cy: f32, text: &str, font: &FontId, color: Color32) -> f32 {
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    let snap = SCREEN_SNAP.with(|c| c.get());
    let top = cy - galley.size().y / 2.0;
    let top = if snap { top - SNAP_DY } else { top.round() };
    let origin = pos2(if snap { x } else { x.round() }, top);
    let w = galley.size().x;
    // A galley's UVs are in atlas pixels; the tessellator normalises them, a plain mesh must be.
    let tex = painter.fonts(|f| f.font_image_size());
    let norm = Vec2::new(1.0 / tex[0] as f32, 1.0 / tex[1] as f32);
    for row in &galley.rows {
        // pos.y of a glyph is its baseline, in the row's own space.
        let base = row.glyphs.first().map_or(row.rect().max.y, |g| g.pos.y);
        let mut mesh = row.visuals.mesh.clone();
        for v in &mut mesh.vertices {
            v.pos.x += (base - (v.pos.y)) * 0.25;
            v.pos += origin.to_vec2() + row.pos.to_vec2();
            v.uv = (v.uv.to_vec2() * norm).to_pos2();
        }
        painter.add(bevy_egui::egui::Shape::mesh(mesh));
    }
    w
}

/// [`paint_text`] whose colour emoji are faded to `emoji_alpha`.
pub fn paint_text_dim(painter: &Painter, x: f32, cy: f32, text: &str, font: &FontId, color: Color32, emoji_alpha: f32) -> f32 {
    let mut cx = x;
    for p in split(text) {
        match p {
            Part::Text(t) => {
                // Whole pixels, as the browser snaps a run of text: a pixel font drawn at a
                // fractional position smears its stems.
                let galley = painter.layout_no_wrap(t, font.clone(), color);
                let snap = SCREEN_SNAP.with(|c| c.get());
                let top = cy - galley.size().y / 2.0;
                let top = if snap { top - SNAP_DY } else { top.round() };
                let w = galley.size().x;
                painter.galley(pos2(if snap { cx } else { cx.round() }, top), galley, color);
                cx += w;
            }
            Part::Emoji(ch) => {
                paint_dim(painter, ch, pos2(cx, cy - font.size / 2.0), font.size, color, emoji_alpha);
                cx += advance_em(ch) * font.size;
            }
        }
    }
    cx - x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pictures(text: &str) -> Vec<u32> {
        split(text)
            .into_iter()
            .filter_map(|p| match p {
                Part::Emoji(c) => Some(c as u32),
                Part::Text(_) => None,
            })
            .collect()
    }

    /// A name a server sends holds whatever its author typed. Each of these was egui's replacement
    /// square (no font here carries it) until every emoji was baked.
    #[test]
    fn an_emoji_the_chrome_never_names_is_still_a_picture() {
        for ch in ['\u{1f3db}', '\u{1f5c2}', '\u{1f6cb}', '\u{26c8}', '\u{1f9a6}', '\u{1f3fd}', '\u{1f1e9}'] {
            assert_eq!(pictures(&format!("Office {ch}")), [ch as u32], "U+{:X}", ch as u32);
        }
    }

    /// `X` + U+FE0F is the colour picture, `X` alone the text symbol: two different keys.
    #[test]
    fn the_variation_selector_picks_the_colour_form() {
        assert_eq!(pictures("mail \u{2709}\u{fe0f}"), [0xf2709]);
        assert_eq!(pictures("mail \u{2709}"), [0x2709]);
        assert_eq!(pictures("\u{1f3d7}\u{fe0f}"), [0xff3d7]);
        // A character with no colour form keeps its own picture, and plain text stays text.
        assert_eq!(pictures("\u{1f442}\u{fe0f}"), [0x1f442]);
        assert!(pictures("Office o").is_empty());
        // The alias is derived for emoji only: a private-use character is not mistaken for one.
        assert_eq!(colour_form('\u{f5bc}'), None);
    }

    /// Every picture decodes (the table is generated, and a truncated file would be a blank icon).
    #[test]
    fn every_baked_picture_decodes() {
        for e in EMOJI {
            assert!(decode(e.3).is_some(), "U+{:X}", e.0);
        }
    }
}
