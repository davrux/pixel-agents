//! `SpriteData` as the editor holds it: a frame is `h` rows of `w` cells, each cell `''`
//! (transparent), `#rrggbb` or `#rrggbbaa` in the TypeScript. Here a cell is straight RGBA with
//! alpha 0 meaning empty (EDITORS-33, `client/src/art/sheet.ts` `gridFromImageData`).
//!
//! The hex string form is kept as a conversion ([`Frame::to_rows`], [`Frame::from_rows`]) because
//! the golden fixtures are written in it.

use pa_media::RgbaImage;

/// A cell: straight RGBA. Alpha 0 is "empty" and is always stored as `[0; 4]`.
pub type Px = [u8; 4];

/// The empty cell (`''`).
pub const EMPTY: Px = [0, 0, 0, 0];

/// A cell from straight channels, canonicalising an alpha-0 colour to [`EMPTY`].
pub fn px(r: u8, g: u8, b: u8, a: u8) -> Px {
    if a == 0 { EMPTY } else { [r, g, b, a] }
}

/// `''`, `#rrggbb` (alpha 255) or `#rrggbbaa`, lower-case: `gridFromImageData`'s spelling.
pub fn px_to_hex(p: Px) -> String {
    if p[3] == 0 {
        String::new()
    } else if p[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", p[0], p[1], p[2])
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", p[0], p[1], p[2], p[3])
    }
}

/// Reads `''`, `#rgb`, `#rrggbb` or `#rrggbbaa` (any case); anything else is empty, as a canvas
/// `fillStyle` that does not parse draws nothing useful. Never panics.
pub fn px_from_hex(s: &str) -> Px {
    let Some(h) = s.strip_prefix('#') else {
        return EMPTY;
    };
    let nib = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = h.as_bytes();
    let byte = |i: usize| Some(nib(*b.get(i)?)? * 16 + nib(*b.get(i + 1)?)?);
    match b.len() {
        3 => {
            let (r, g, bl) = (nib(b[0]), nib(b[1]), nib(b[2]));
            match (r, g, bl) {
                (Some(r), Some(g), Some(bl)) => px(r * 17, g * 17, bl * 17, 255),
                _ => EMPTY,
            }
        }
        6 => match (byte(0), byte(2), byte(4)) {
            (Some(r), Some(g), Some(bl)) => px(r, g, bl, 255),
            _ => EMPTY,
        },
        8 => match (byte(0), byte(2), byte(4), byte(6)) {
            (Some(r), Some(g), Some(bl), Some(a)) => px(r, g, bl, a),
            _ => EMPTY,
        },
        _ => EMPTY,
    }
}

/// One frame (`SpriteData`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Frame {
    /// Width in cells.
    pub w: usize,
    /// Height in cells.
    pub h: usize,
    /// `w * h` cells, row-major.
    pub px: Vec<Px>,
}

impl Frame {
    /// `emptyFrame(w, h)`.
    pub fn empty(w: usize, h: usize) -> Frame {
        Frame {
            w,
            h,
            px: vec![EMPTY; w * h],
        }
    }

    /// The cell at `(x, y)`, `None` outside.
    pub fn get(&self, x: usize, y: usize) -> Option<Px> {
        (x < self.w && y < self.h).then(|| self.px[y * self.w + x])
    }

    /// Sets a cell; outside is ignored.
    pub fn set(&mut self, x: usize, y: usize, p: Px) {
        if x < self.w && y < self.h {
            self.px[y * self.w + x] = if p[3] == 0 { EMPTY } else { p };
        }
    }

    /// `flipH`: every row reversed.
    pub fn mirrored(&self) -> Frame {
        let mut out = Frame::empty(self.w, self.h);
        for y in 0..self.h {
            for x in 0..self.w {
                out.px[y * self.w + x] = self.px[y * self.w + (self.w - 1 - x)];
            }
        }
        out
    }

    /// The resize of `resizeWork`: crop or pad with transparent, keeping the top-left cells.
    pub fn resized(&self, w: usize, h: usize) -> Frame {
        let mut out = Frame::empty(w, h);
        for y in 0..h.min(self.h) {
            for x in 0..w.min(self.w) {
                out.px[y * w + x] = self.px[y * self.w + x];
            }
        }
        out
    }

    /// The rows of hex strings the fixtures use.
    pub fn to_rows(&self) -> Vec<Vec<String>> {
        (0..self.h)
            .map(|y| {
                (0..self.w)
                    .map(|x| px_to_hex(self.px[y * self.w + x]))
                    .collect()
            })
            .collect()
    }

    /// Reads rows of hex strings. The width is the first row's, as the TS reads `f[0].length`;
    /// a short row is padded with empty cells.
    pub fn from_rows<S: AsRef<str>>(rows: &[Vec<S>]) -> Frame {
        let h = rows.len();
        let w = rows.first().map_or(0, Vec::len);
        let mut f = Frame::empty(w, h);
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.iter().take(w).enumerate() {
                f.px[y * w + x] = px_from_hex(c.as_ref());
            }
        }
        f
    }

    /// `gridFromImageData(px, sx, sy, w, h)`: a `w` by `h` region at `(sx, sy)`; cells outside the
    /// image are empty so a short sheet cannot fail.
    pub fn from_image(img: &RgbaImage, sx: usize, sy: usize, w: usize, h: usize) -> Frame {
        let mut f = Frame::empty(w, h);
        for y in 0..h {
            for x in 0..w {
                let (ix, iy) = (sx + x, sy + y);
                if ix >= img.width as usize || iy >= img.height as usize {
                    continue;
                }
                let i = (iy * img.width as usize + ix) * 4;
                let p = &img.pixels[i..i + 4];
                f.px[y * w + x] = px(p[0], p[1], p[2], p[3]);
            }
        }
        f
    }

    /// This frame as an image (straight RGBA).
    pub fn to_image(&self) -> RgbaImage {
        let mut img = RgbaImage::new(self.w as u32, self.h as u32);
        for (i, p) in self.px.iter().enumerate() {
            img.pixels[i * 4..i * 4 + 4].copy_from_slice(p);
        }
        img
    }
}

/// A rectangle in sprite-pixel coordinates (`PixelRect`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    /// Left.
    pub x: i32,
    /// Top.
    pub y: i32,
    /// Width.
    pub w: i32,
    /// Height.
    pub h: i32,
}

/// `rectFromCorners`: two inclusive corners, normalised.
pub fn rect_from_corners(x0: i32, y0: i32, x1: i32, y1: i32) -> PixelRect {
    PixelRect {
        x: x0.min(x1),
        y: y0.min(y1),
        w: (x1 - x0).abs() + 1,
        h: (y1 - y0).abs() + 1,
    }
}

/// `copyRegion` into a fresh frame: cells outside the sprite read empty.
pub fn copy_region(sprite: &Frame, r: PixelRect) -> Frame {
    let (w, h) = (r.w.max(0) as usize, r.h.max(0) as usize);
    let mut out = Frame::empty(w, h);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (r.x + x as i32, r.y + y as i32);
            if sx >= 0
                && sy >= 0
                && let Some(p) = sprite.get(sx as usize, sy as usize)
            {
                out.px[y * w + x] = p;
            }
        }
    }
    out
}

/// `pasteRegion`: stamps `clip` with its top-left at `(ox, oy)`, clipped to bounds, replacing
/// transparent cells too.
pub fn paste_region(sprite: &mut Frame, clip: &Frame, ox: i32, oy: i32) {
    for y in 0..clip.h {
        for x in 0..clip.w {
            let (tx, ty) = (ox + x as i32, oy + y as i32);
            if tx >= 0 && ty >= 0 && (tx as usize) < sprite.w && (ty as usize) < sprite.h {
                sprite.px[ty as usize * sprite.w + tx as usize] = clip.px[y * clip.w + x];
            }
        }
    }
}

/// The process-global pixel clipboard of `pixelSelection.ts` (it survives frames and editors).
pub mod clipboard {
    use super::Frame;
    use std::sync::Mutex;

    static CLIP: Mutex<Option<Frame>> = Mutex::new(None);

    fn lock() -> std::sync::MutexGuard<'static, Option<Frame>> {
        CLIP.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `copyRegion`'s store half.
    pub fn set(f: Frame) {
        *lock() = Some(f);
    }

    /// `hasClipboard()`.
    pub fn has() -> bool {
        lock().is_some()
    }

    /// The copied region, if any.
    pub fn get() -> Option<Frame> {
        lock().clone()
    }

    /// Empties it (tests).
    pub fn clear() {
        *lock() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        for s in ["", "#000000", "#ff00aa", "#12345678", "#ffffff01"] {
            assert_eq!(px_to_hex(px_from_hex(s)), s);
        }
        assert_eq!(px_from_hex("#abc"), [0xaa, 0xbb, 0xcc, 255]);
        assert_eq!(px_from_hex("red"), EMPTY);
        assert_eq!(px_from_hex("#zz0000"), EMPTY);
        assert_eq!(px_from_hex("#ff000000"), EMPTY);
    }

    #[test]
    fn mirror_and_resize_keep_the_top_left() {
        let mut f = Frame::empty(3, 2);
        f.set(0, 0, [1, 2, 3, 255]);
        f.set(2, 1, [9, 9, 9, 255]);
        let m = f.mirrored();
        assert_eq!(m.get(2, 0), Some([1, 2, 3, 255]));
        assert_eq!(m.get(0, 1), Some([9, 9, 9, 255]));
        let r = f.resized(2, 3);
        assert_eq!((r.w, r.h), (2, 3));
        assert_eq!(r.get(0, 0), Some([1, 2, 3, 255]));
        assert_eq!(r.get(1, 1), Some(EMPTY));
    }
}
