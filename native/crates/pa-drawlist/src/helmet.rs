//! The helmet a driver wears, drawn rather than fetched (RENDER-40): `client/src/render/helmetArt.ts`.
//!
//! A kart is a true overhead view, so what belongs in its seat is the top of a head: a disc, a
//! visor and whatever the chosen pattern paints on the shell. The functions are pure and work on
//! `#rrggbb[aa]` strings exactly like the TypeScript, so the golden fixture (all 60 helmets and
//! the colours read off every bundled sheet) is compared string for string.

use pa_media::RgbaImage;
use pa_shared::js;

/// The default helmet's colours when a sheet gives nothing to read.
pub const FALLBACK_SHELL: &str = "#c51a1b";
/// The default trim.
pub const FALLBACK_TRIM: &str = "#f1efec";
/// The helmet's size in world px (`HELMET`).
pub const HELMET_SIZE: usize = 14;
/// The visor colour.
const VISOR: &str = "#141312";
/// The rim colour.
const RIM: &str = "#0a0908";

/// `mostCommonColour` of one row of a pixel grid: the first colour (in order of appearance) with
/// the highest count, `""` for an empty row.
fn pick(pixels: &[Vec<String>], row: i64) -> String {
    let last = pixels.len() as i64 - 1;
    let line = &pixels[row.clamp(0, last) as usize];
    let mut seen: Vec<(&str, u32)> = Vec::new();
    for c in line {
        if c.is_empty() {
            continue;
        }
        match seen.iter_mut().find(|(k, _)| *k == c.as_str()) {
            Some((_, n)) => *n += 1,
            None => seen.push((c.as_str(), 1)),
        }
    }
    let mut best = "";
    let mut most = 0;
    for (c, n) in seen {
        if n > most {
            most = n;
            best = c;
        }
    }
    best.to_owned()
}

/// `derivedHelmet(skin, pixels)` (the cache is the caller's): somebody's own colours, read off the
/// DOWN frame's first column. The topmost opaque row is hair or a hat, and a row a quarter of the
/// way down is the face or the band under it.
pub fn derive_colours(pixels: &[Vec<String>]) -> (String, String) {
    let fallback = (FALLBACK_SHELL.to_owned(), FALLBACK_TRIM.to_owned());
    if pixels.is_empty() {
        return fallback;
    }
    let mut top = 0usize;
    while top < pixels.len() && !pixels[top].iter().any(|c| !c.is_empty()) {
        top += 1;
    }
    let shell = {
        let s = pick(pixels, top as i64 + 1);
        if s.is_empty() { fallback.0 } else { s }
    };
    let off = js::math_round(pixels.len() as f64 * 0.28) as i64;
    let trim = {
        let s = pick(pixels, top as i64 + off);
        if s.is_empty() { fallback.1.clone() } else { s }
    };
    let trim = if trim == shell { fallback.1 } else { trim };
    (shell, trim)
}

/// `hex(c)`: the `#` the table may omit.
fn hex(c: &str) -> String {
    if c.starts_with('#') {
        c.to_owned()
    } else {
        format!("#{c}")
    }
}

/// `paint(style, pattern, size)`: a shell, a rim, the pattern and a visor across the front (+x,
/// because the whole sprite is turned by the heading and the art points east).
pub fn paint(shell: &str, trim: &str, pattern: &str, size: usize) -> Vec<Vec<String>> {
    let mut px = vec![vec![String::new(); size]; size];
    let sz = size as f64;
    let c = (sz - 1.0) / 2.0;
    let r = sz / 2.0 - 0.5;
    let shell = hex(shell);
    let trim = hex(trim);
    for (y, row) in px.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            let dx = x as f64 - c;
            let dy = y as f64 - c;
            let d = dx.hypot(dy);
            if d > r {
                continue;
            }
            let mut colour = shell.as_str();
            // The pattern, in helmet space: x is forward, y is across.
            if pattern == "stripe" && dy.abs() <= sz * 0.11
                || pattern == "twin" && (dy.abs() - sz * 0.22).abs() <= sz * 0.08
                || pattern == "halves" && dx < 0.0
                || pattern == "spots"
                    && ((dx + r * 0.35).hypot(dy - r * 0.4) < sz * 0.13
                        || (dx + r * 0.35).hypot(dy + r * 0.4) < sz * 0.13)
            {
                colour = trim.as_str();
            }
            // The visor: a dark band across the front third, inset from the rim.
            if dx > r * 0.18 && d < r * 0.88 {
                colour = VISOR;
            }
            // A rim all the way round, so a pale helmet still has an edge on a pale kart.
            if d > r - 1.0 {
                colour = RIM;
            }
            *cell = colour.to_owned();
        }
    }
    px
}

/// A sheet pixel as the `#rrggbb[aa]` string a pixel grid holds: `""` for a transparent one, no
/// suffix for an opaque one.
pub fn rgba_to_hex(p: [u8; 4]) -> String {
    match p[3] {
        0 => String::new(),
        255 => format!("#{:02x}{:02x}{:02x}", p[0], p[1], p[2]),
        a => format!("#{:02x}{:02x}{:02x}{a:02x}", p[0], p[1], p[2]),
    }
}

/// `#rrggbb` or `#rrggbbaa` to straight RGBA; anything else is transparent.
pub fn hex_to_rgba(s: &str) -> [u8; 4] {
    let t = s.strip_prefix('#').unwrap_or(s);
    if !(t.len() == 6 || t.len() == 8) || !t.is_ascii() {
        return [0; 4];
    }
    let byte = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
    match (byte(0), byte(2), byte(4)) {
        (Some(r), Some(g), Some(b)) => [
            r,
            g,
            b,
            if t.len() == 8 {
                byte(6).unwrap_or(255)
            } else {
                255
            },
        ],
        _ => [0; 4],
    }
}

/// A painted grid as an image.
pub fn grid_to_image(grid: &[Vec<String>]) -> RgbaImage {
    let h = grid.len() as u32;
    let w = grid.first().map_or(0, Vec::len) as u32;
    let mut img = RgbaImage::new(w, h);
    for (y, row) in grid.iter().enumerate() {
        for (x, c) in row.iter().enumerate() {
            if c.is_empty() {
                continue;
            }
            let i = (y * w as usize + x) * 4;
            img.pixels[i..i + 4].copy_from_slice(&hex_to_rgba(c));
        }
    }
    img
}

/// The first column of the DOWN row of a character sheet (`sheetTemplate(skin).down[0]`) as a
/// hex grid.
pub fn first_frame_grid(sheet: &RgbaImage, frame_w: u32, frame_h: u32) -> Vec<Vec<String>> {
    let (w, h) = (frame_w.min(sheet.width), frame_h.min(sheet.height));
    (0..h)
        .map(|y| (0..w).map(|x| rgba_to_hex(sheet.get(x, y))).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        assert_eq!(hex_to_rgba("#0a0908"), [10, 9, 8, 255]);
        assert_eq!(hex_to_rgba("#0a090880"), [10, 9, 8, 128]);
        assert_eq!(hex_to_rgba("nonsense"), [0; 4]);
        assert_eq!(rgba_to_hex([10, 9, 8, 255]), "#0a0908");
        assert_eq!(rgba_to_hex([10, 9, 8, 0]), "");
    }

    #[test]
    fn an_empty_sheet_is_the_default_helmet() {
        assert_eq!(derive_colours(&[]).0, FALLBACK_SHELL);
        let blank = vec![vec![String::new(); 4]; 4];
        let (s, t) = derive_colours(&blank);
        assert_eq!((s.as_str(), t.as_str()), (FALLBACK_SHELL, FALLBACK_TRIM));
    }
}
