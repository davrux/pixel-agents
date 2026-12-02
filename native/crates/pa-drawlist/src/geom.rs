//! Quad construction: how a Phaser `Image` (position, origin, display size, rotation, flips)
//! becomes the quad pa-render draws, plus the small hashing helper the caches use.
//!
//! pa-render decides snapping from the quad itself (a pure translation is a quad axis-aligned at
//! exactly its source size, RENDER-07), so every producer states the REGION it draws and the
//! source rect it samples, never a pre-snapped position.

use pa_assets::AtlasRef;
use pa_render::{PageId, Sprite, SpriteFlags, SpriteKind, TexRef};

/// Degrees to radians, the factor of Phaser's `setAngle`.
pub(crate) const DEG: f64 = std::f64::consts::PI / 180.0;

/// The world corners (TL, TR, BR, BL of the unrotated box) of a box of `size` whose `origin`
/// (fractions of the size) sits at `pos`, turned `rot` radians clockwise about `pos`.
pub(crate) fn quad(
    pos: (f64, f64),
    origin: (f64, f64),
    size: (f64, f64),
    rot: f64,
) -> [[f32; 2]; 4] {
    let (x0, y0) = (-origin.0 * size.0, -origin.1 * size.1);
    let (x1, y1) = (x0 + size.0, y0 + size.1);
    let local = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    let mut out = [[0.0_f32; 2]; 4];
    if rot == 0.0 {
        for (o, (lx, ly)) in out.iter_mut().zip(local) {
            *o = [(pos.0 + lx) as f32, (pos.1 + ly) as f32];
        }
    } else {
        let (s, c) = rot.sin_cos();
        for (o, (lx, ly)) in out.iter_mut().zip(local) {
            *o = [
                (pos.0 + lx * c - ly * s) as f32,
                (pos.1 + lx * s + ly * c) as f32,
            ];
        }
    }
    out
}

/// The texture reference and source rect of a packed atlas frame.
pub(crate) fn atlas_src(r: &AtlasRef) -> (TexRef, [f32; 4]) {
    (
        TexRef::Page(PageId(r.page)),
        [r.x as f32, r.y as f32, r.w as f32, r.h as f32],
    )
}

/// One drawable, stated the way the TypeScript states an `Image`.
#[derive(Debug, Clone)]
pub(crate) struct Draw {
    pub tex: TexRef,
    pub src: [f32; 4],
    pub pos: (f64, f64),
    pub origin: (f64, f64),
    pub size: (f64, f64),
    /// Radians, clockwise.
    pub rot_rad: f64,
    pub flip_x: bool,
    pub flip_y: bool,
    pub depth: f64,
    pub kind: SpriteKind,
    pub id: u64,
    pub tint: [f32; 3],
    pub alpha: f32,
    pub flags: SpriteFlags,
}

impl Draw {
    /// An unrotated, unflipped, opaque, untinted image of an atlas frame at its own size with
    /// origin (0, 0).
    pub fn frame(r: &AtlasRef, pos: (f64, f64), depth: f64, kind: SpriteKind, id: u64) -> Draw {
        let (tex, src) = atlas_src(r);
        Draw {
            tex,
            src,
            pos,
            origin: (0.0, 0.0),
            size: (f64::from(r.w), f64::from(r.h)),
            rot_rad: 0.0,
            flip_x: false,
            flip_y: false,
            depth,
            kind,
            id,
            tint: [1.0; 3],
            alpha: 1.0,
            flags: SpriteFlags::default(),
        }
    }

    /// Same, with an explicit texture and source rect (standalone textures, REPEAT).
    pub fn raw(
        tex: TexRef,
        src: [f32; 4],
        pos: (f64, f64),
        size: (f64, f64),
        depth: f64,
        kind: SpriteKind,
        id: u64,
    ) -> Draw {
        Draw {
            tex,
            src,
            pos,
            origin: (0.0, 0.0),
            size,
            rot_rad: 0.0,
            flip_x: false,
            flip_y: false,
            depth,
            kind,
            id,
            tint: [1.0; 3],
            alpha: 1.0,
            flags: SpriteFlags::default(),
        }
    }

    pub fn origin(mut self, ox: f64, oy: f64) -> Draw {
        self.origin = (ox, oy);
        self
    }

    pub fn size(mut self, w: f64, h: f64) -> Draw {
        self.size = (w, h);
        self
    }

    /// Turn by degrees clockwise (`setAngle`).
    pub fn rot(mut self, deg: f64) -> Draw {
        self.rot_rad = deg * DEG;
        self
    }

    /// Turn by radians clockwise (`setRotation`).
    pub fn rot_rad(mut self, rad: f64) -> Draw {
        self.rot_rad = rad;
        self
    }

    pub fn flips(mut self, x: bool, y: bool) -> Draw {
        self.flip_x = x;
        self.flip_y = y;
        self
    }

    /// The alpha Phaser would pack: `getTintAppendFloatAlpha` truncates `alpha * 255` to a byte in
    /// double precision. The byte is decided HERE, in f64, and stored as the middle of its bucket, so
    /// pa-render's own f32 truncation lands on the same byte whatever the cast does (an alpha of
    /// `1 - 0.2 / 0.3` is 84.99999999999997 bytes in JavaScript and 85.0000017 once rounded to f32).
    pub fn alpha(mut self, a: f64) -> Draw {
        // Exactly zero is kept as zero: Phaser does not submit an object whose alpha is 0 (its render flags
        // lack the alpha bit), which is not the same as a byte of 0 after truncation.
        self.alpha = if a.is_nan() || a <= 0.0 {
            0.0
        } else {
            let byte = (a.clamp(0.0, 1.0) * 255.0).floor();
            if byte >= 255.0 {
                1.0
            } else {
                ((byte + 0.5) / 255.0) as f32
            }
        };
        self
    }

    pub fn tint(mut self, rgb: [f32; 3]) -> Draw {
        self.tint = rgb;
        self
    }

    /// The sprite pa-render draws.
    pub fn build(self) -> Sprite {
        Sprite {
            tex: self.tex,
            src: self.src,
            quad: quad(self.pos, self.origin, self.size, self.rot_rad),
            depth: self.depth,
            kind: self.kind,
            id: self.id,
            tint: self.tint,
            alpha: self.alpha,
            flags: SpriteFlags {
                flip_x: self.flip_x,
                flip_y: self.flip_y,
                ..self.flags
            },
        }
    }
}

/// A tint from three bytes.
pub(crate) fn tint_rgb(rgb: [u8; 3]) -> [f32; 3] {
    [
        f32::from(rgb[0]) / 255.0,
        f32::from(rgb[1]) / 255.0,
        f32::from(rgb[2]) / 255.0,
    ]
}

/// A tint from a `0xRRGGBB` number, as Phaser's `setTint` packs it.
pub(crate) fn tint_hex(rgb: u32) -> [f32; 3] {
    [
        ((rgb >> 16) & 0xff) as f32 / 255.0,
        ((rgb >> 8) & 0xff) as f32 / 255.0,
        (rgb & 0xff) as f32 / 255.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unturned_box_is_exact() {
        let q = quad((10.0, 20.0), (0.5, 1.0), (16.0, 32.0), 0.0);
        assert_eq!(q[0], [2.0, -12.0]);
        assert_eq!(q[2], [18.0, 20.0]);
    }

    #[test]
    fn a_quarter_turn_swaps_the_sides_about_the_origin() {
        // origin top-left, turned 90 clockwise: the box swings down-left.
        let q = quad((0.0, 0.0), (0.0, 0.0), (4.0, 2.0), 90.0 * DEG);
        assert!((q[1][0] - 0.0).abs() < 1e-5 && (q[1][1] - 4.0).abs() < 1e-5);
        assert!((q[3][0] + 2.0).abs() < 1e-5 && q[3][1].abs() < 1e-5);
    }
}
