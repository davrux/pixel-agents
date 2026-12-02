//! The overlays that hang over the world and are NOT scaled by the camera: name labels over
//! HUMAN avatars (SCENE-35, UI-65), chat and talking-object bubbles (SCENE-36, UI-58) and the
//! "E - get in" kart prompt (SCENE-40, UI-66).
//!
//! The TypeScript draws them as DOM elements at screen coordinates rounded to whole pixels
//! (`worldToScreen`, `translate(-50%, -100%)`). A moving camera would make a native UI layer redo
//! them every frame, so they are rasterised once through pa-text into standalone textures and
//! drawn by the world batcher instead (D9): the picture is 1:1 on screen at any zoom, so its
//! quad is `size / zoom` world px placed from the rounded screen anchor.
//!
//! Which labels exist, their text, and their world anchors come from the scene's overlay pass
//! ([`pa_scene::Overlays`]); this module only draws them. A bubble's text is rasterised once per
//! distinct line and freed after it has been off screen for 120 builds.

use pa_media::RgbaImage;
use pa_render::project::js_round;
use pa_render::{Camera, Sampling, Sprite, SpriteKind, TexRef};
use pa_text::{
    LabelFamily, LabelStyle, MarkerStyle, TextSystem, rasterize_label, rasterize_marker,
};

use crate::geom::Draw;
use crate::raster::Canvas;
use crate::{DrawBuilder, Frame, OwnedTexture};

/// `rem` is 20 px (ui.md).
const REM: f64 = 20.0;
/// Overlay depths: above every world object and every marker (`MARKER_DEPTH` is 1 000 001).
const NAME_DEPTH: f64 = 2_000_000.0;
const BUBBLE_DEPTH: f64 = 2_000_001.0;
const PROMPT_DEPTH: f64 = 2_000_002.0;
/// Builds an overlay texture may stay unused before it is freed.
const KEEP_BUILDS: u64 = 120;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum OverlayKey {
    Name(String),
    Bubble(String),
    Prompt(String),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OverlayTexture {
    pub tex: OwnedTexture,
    pub last_used: u64,
}

/// Name label: `0.9rem` pixel font, `#efeeea`, a black halo (`text-shadow: 0 0 3px #000` twice).
fn name_image(text: &mut TextSystem, name: &str) -> RgbaImage {
    let img = rasterize_marker(
        text,
        name,
        &MarkerStyle {
            size_px: (0.9 * REM) as f32,
            color: [0xef, 0xee, 0xea, 0xff],
        },
    );
    RgbaImage {
        width: img.width,
        height: img.height,
        pixels: img.pixels,
    }
}

/// The text image of a box: wrapped at `max_width`, in `color`.
fn box_text(
    text: &mut TextSystem,
    s: &str,
    size: f32,
    color: [u8; 4],
    max_width: Option<f32>,
) -> RgbaImage {
    let img = rasterize_label(
        text,
        s,
        LabelStyle {
            size,
            color,
            stroke: None,
            max_width,
            family: LabelFamily::Pixel,
        },
    );
    RgbaImage {
        width: img.width,
        height: img.height,
        pixels: img.pixels,
    }
}

/// The width of `s` laid out on one line.
fn line_width(text: &mut TextSystem, s: &str, size: f32) -> u32 {
    box_text(text, s, size, [0, 0, 0, 255], None).width
}

/// Breaks `s` into lines no wider than `max_w`, the way a browser lays out `white-space: normal` with
/// `word-break: break-word`: runs of white space collapse to one space, a line breaks at a space, and a word
/// that is wider than a whole line is broken wherever it overflows.
fn wrap_lines(text: &mut TextSystem, s: &str, size: f32, max_w: u32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let joined = if cur.is_empty() {
            word.to_owned()
        } else {
            format!("{cur} {word}")
        };
        if line_width(text, &joined, size) <= max_w {
            cur = joined;
            continue;
        }
        if !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        // The word alone, broken by characters if it does not fit a whole line.
        let mut piece = String::new();
        for ch in word.chars() {
            let mut grown = piece.clone();
            grown.push(ch);
            if !piece.is_empty() && line_width(text, &grown, size) > max_w {
                lines.push(std::mem::take(&mut piece));
            }
            piece.push(ch);
        }
        cur = piece;
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// The text of a chat bubble: `text-align: center`, `line-height: 1.2`, wrapped at `max_w`. One image per line
/// (pa-text aligns left only), centred on the widest.
fn centred_text(
    text: &mut TextSystem,
    s: &str,
    size: f32,
    color: [u8; 4],
    max_w: u32,
) -> RgbaImage {
    let lines = wrap_lines(text, s, size, max_w);
    if lines.is_empty() {
        return RgbaImage::new(1, 1);
    }
    let pitch = (1.2 * size).round().max(1.0) as u32;
    let imgs: Vec<RgbaImage> = lines
        .iter()
        .map(|l| box_text(text, l, size, color, None))
        .collect();
    let w = imgs.iter().map(|i| i.width).max().unwrap_or(1).max(1);
    let h = pitch * imgs.len() as u32;
    let mut c = Canvas::new(w, h);
    for (i, img) in imgs.iter().enumerate() {
        // Centred in the block, and in its line box: half the leading above the glyphs, half below.
        let x = (w - img.width) / 2;
        let y = (pitch as i32 - img.height as i32) / 2 + (i as u32 * pitch) as i32;
        c.blit(img, x as i32, y);
    }
    c.into_image()
}

/// A chat bubble: `max-width 14rem`, `#f7f5f2` on `#181614`, radius `0.5rem`, padding
/// `0.3rem 0.55rem`, a `0 2px 0 rgba(0,0,0,.35)` shadow. The bottom edge of the BOX is the anchor,
/// so the shadow's two pixels hang below it.
fn bubble_image(text: &mut TextSystem, s: &str) -> (RgbaImage, u32) {
    // `max-width: 14rem` is the width of the whole box; the text's own is what is left after the padding.
    let (px, py) = ((0.55 * REM).round() as u32, (0.3 * REM).round() as u32);
    let t = centred_text(
        text,
        s,
        (0.92 * REM) as f32,
        [0x18, 0x16, 0x14, 0xff],
        (14.0 * REM) as u32 - 2 * px,
    );
    let (bw, bh) = (t.width + 2 * px, t.height + 2 * py);
    let shadow = 2u32;
    let mut c = Canvas::new(bw, bh + shadow);
    let r = (0.5 * REM) as f32;
    c.round_rect(
        0.0,
        shadow as f32,
        bw as f32,
        bh as f32,
        r,
        [0, 0, 0, 255],
        0.35,
    );
    c.round_rect(
        0.0,
        0.0,
        bw as f32,
        bh as f32,
        r,
        [0xf7, 0xf5, 0xf2, 0xff],
        1.0,
    );
    c.blit(&t, px as i32, py as i32);
    (c.into_image(), shadow)
}

/// The kart prompt: `0.8rem` `#f1efec` on `#1c1a19`, `2px solid #0a0908`, radius `0.35rem`,
/// padding `0.1rem 0.35rem`.
fn prompt_image(text: &mut TextSystem, s: &str) -> RgbaImage {
    let t = box_text(text, s, (0.8 * REM) as f32, [0xf1, 0xef, 0xec, 0xff], None);
    let border = 2u32;
    let (px, py) = ((0.35 * REM).round() as u32, (0.1 * REM).round() as u32);
    let (w, h) = (t.width + 2 * (px + border), t.height + 2 * (py + border));
    let mut c = Canvas::new(w, h);
    let r = (0.35 * REM) as f32;
    c.round_rect(
        0.0,
        0.0,
        w as f32,
        h as f32,
        r,
        [0x0a, 0x09, 0x08, 0xff],
        1.0,
    );
    c.round_rect(
        border as f32,
        border as f32,
        (w - 2 * border) as f32,
        (h - 2 * border) as f32,
        (r - border as f32).max(0.0),
        [0x1c, 0x1a, 0x19, 0xff],
        1.0,
    );
    c.blit(&t, (px + border) as i32, (py + border) as i32);
    c.into_image()
}

/// A 1:1 screen box anchored bottom-centre at the world point `at`, as a world-space sprite.
/// `hang` is how many of the image's bottom rows lie below the anchor line (a drop shadow).
fn place(
    cam: &Camera,
    tex: &OwnedTexture,
    at: (f64, f64),
    hang: u32,
    depth: f64,
    id: u64,
) -> Sprite {
    let (sx, sy) = cam.world_to_screen(at.0, at.1);
    let (sx, sy) = (js_round(sx), js_round(sy));
    let (w, h) = (f64::from(tex.w), f64::from(tex.h));
    // translate(-50%, -100%) on a box of whole pixels.
    let left = (sx - w / 2.0).floor();
    let top = sy - (h - f64::from(hang));
    let (mid_x, mid_y) = cam.mid_point();
    let z = cam.zoom;
    let world = (
        mid_x + (left - f64::from(cam.width) / 2.0) / z,
        mid_y + (top - f64::from(cam.height) / 2.0) / z,
    );
    Draw::raw(
        TexRef::Texture(tex.id),
        [0.0, 0.0, tex.w as f32, tex.h as f32],
        world,
        (w / z, h / z),
        depth,
        SpriteKind::Effect,
        id,
    )
    .build()
}

impl DrawBuilder {
    /// The texture of one overlay picture, rasterised on first use.
    fn overlay_texture(
        &mut self,
        key: OverlayKey,
        make: impl FnOnce() -> RgbaImage,
    ) -> Option<OwnedTexture> {
        if let Some(e) = self.overlay_textures.get_mut(&key) {
            e.last_used = self.build_no;
            return Some(e.tex);
        }
        let host = self.host.as_deref_mut()?;
        let img = make();
        let id = host.create(img.width, img.height, &img.pixels, Sampling::Nearest)?;
        let tex = OwnedTexture {
            id,
            w: img.width,
            h: img.height,
        };
        self.overlay_textures.insert(
            key,
            OverlayTexture {
                tex,
                last_used: self.build_no,
            },
        );
        Some(tex)
    }

    /// Appends name labels, bubbles and the kart prompt, and frees what has been unused a while.
    pub(crate) fn build_overlays(
        &mut self,
        f: &Frame,
        text: &mut TextSystem,
        out: &mut Vec<Sprite>,
    ) {
        if self.host.is_some() {
            let ov = &f.scene.overlays;
            for l in &ov.name_labels {
                let key = OverlayKey::Name(l.text.clone());
                if let Some(t) = self.overlay_texture(key, || name_image(text, &l.text)) {
                    out.push(place(f.cam, &t, l.world, 0, NAME_DEPTH, l.id as u32 as u64));
                }
            }
            for (i, b) in ov.bubbles.iter().enumerate() {
                let key = OverlayKey::Bubble(b.text.clone());
                let mut hang = 0;
                let made = self.overlay_texture(key, || {
                    let (img, h) = bubble_image(text, &b.text);
                    hang = h;
                    img
                });
                if let Some(t) = made {
                    // A cached picture was made earlier: its shadow height is the constant.
                    let hang = if hang == 0 { 2 } else { hang };
                    out.push(place(f.cam, &t, b.world, hang, BUBBLE_DEPTH, i as u64));
                }
            }
            if let Some(p) = &ov.kart_prompt {
                let key = OverlayKey::Prompt(p.text.to_owned());
                if let Some(t) = self.overlay_texture(key, || prompt_image(text, p.text)) {
                    out.push(place(f.cam, &t, p.world, 0, PROMPT_DEPTH, 0));
                }
            }
        }
        // Free what has been off screen for a while.
        let now = self.build_no;
        let gone: Vec<OverlayKey> = self
            .overlay_textures
            .iter()
            .filter(|(_, e)| now.saturating_sub(e.last_used) > KEEP_BUILDS)
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            if let (Some(e), Some(h)) = (self.overlay_textures.remove(&k), self.host.as_deref_mut())
            {
                h.remove(e.tex.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pa_text::{FontSet, TextSystem};

    use super::{centred_text, wrap_lines};

    fn system() -> TextSystem {
        let dir =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pa-text/tests/fonts");
        let font: Arc<[u8]> = std::fs::read(dir.join("FSPixelSansUnicode-Regular.ttf"))
            .unwrap()
            .into();
        TextSystem::new(FontSet {
            bundled: vec![font],
            system_fallback: false,
            ..Default::default()
        })
    }

    /// Left and right ink column of every row band that holds ink.
    fn bands(img: &pa_media::RgbaImage) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let (mut lo, mut hi, mut any) = (u32::MAX, 0, false);
        for y in 0..=img.height {
            let mut row_ink = false;
            if y < img.height {
                for x in 0..img.width {
                    if img.get(x, y)[3] > 0 {
                        row_ink = true;
                        lo = lo.min(x);
                        hi = hi.max(x + 1);
                    }
                }
            }
            if row_ink {
                any = true;
            } else if any {
                out.push((lo, hi));
                (lo, hi, any) = (u32::MAX, 0, false);
            }
        }
        out
    }

    #[test]
    fn ui_58_the_lines_of_a_wrapped_bubble_are_centred_on_the_block() {
        let mut sys = system();
        let size = 18.4;
        let text = "short and then a considerably longer second line of words that needs room";
        let lines = wrap_lines(&mut sys, text, size, 200);
        assert!(lines.len() >= 3, "{lines:?}");
        let img = centred_text(&mut sys, text, size, [0, 0, 0, 255], 200);
        assert!(img.width <= 200);
        let mid = f64::from(img.width) / 2.0;
        let b = bands(&img);
        assert_eq!(b.len(), lines.len(), "one band of ink per line");
        for (i, (lo, hi)) in b.iter().enumerate() {
            let centre = f64::from(lo + hi) / 2.0;
            assert!(
                (centre - mid).abs() <= 1.5,
                "line {i} ({}) is centred on {centre}, the block on {mid}",
                lines[i]
            );
        }
        // `line-height: 1.2`: the block is that many lines of 1.2 x the size.
        assert_eq!(
            img.height,
            (1.2f32 * size).round() as u32 * lines.len() as u32
        );
    }

    #[test]
    fn ui_58_a_word_wider_than_a_line_is_broken_where_it_overflows() {
        let mut sys = system();
        let lines = wrap_lines(
            &mut sys,
            "x ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZ y",
            18.4,
            120,
        );
        assert!(lines.len() >= 3, "{lines:?}");
        assert_eq!(
            lines.concat().replace(' ', ""),
            "xABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZy"
        );
    }
}
