//! The camera projection, roundPixels snapping (RENDER-07) and the RENDER-26 visibility test,
//! ported from Phaser 4.2.1 including where it keeps a number in a `Float32Array`.
//!
//! Phaser stores every matrix element in a `Float32Array` but evaluates the expressions between
//! stores in `f64` (JS numbers). The helpers below do the same: operands widened to `f64`,
//! results narrowed to `f32` only where Phaser stores them. That is what makes
//! `Math.round(quad[i])` land on the same integer.

use crate::types::{Camera, Sprite};

/// RENDER-26 padding around the camera's world view, one tile.
pub const CULL_PAD: f64 = 16.0;

/// JS `Math.round`: halves go toward +infinity (`-2.5 -> -2`), unlike `f64::round`.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let r = x.floor();
    if x - r >= 0.5 { r + 1.0 } else { r }
}

/// The roundPixels snapping rule for ONE screen coordinate of a sprite whose transform is a pure
/// translation: rounded only when the camera zoom is exactly 1 (Phaser's `onlyTranslate` needs a
/// matrix `a === 1`), untouched at every other zoom (RENDER-07).
pub fn snap(v: f64, zoom: f64) -> f64 {
    // The matrix element is a Float32Array slot, so "exactly 1" is judged after narrowing.
    if zoom as f32 == 1.0 { js_round(v) } else { v }
}

/// The camera's view matrix `[a, b, c, d, e, f]` (`x' = x*a + y*c + e`, `y' = x*b + y*d + f`), built
/// the way `Camera.preRender` builds it: `applyITRS(originX, originY, 0, zoom, zoom)` then
/// `translate(-scrollX - originX, -scrollY - originY)`, with `origin = size / 2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewMatrix(pub [f32; 6]);

impl ViewMatrix {
    /// True when the linear part is the identity (Phaser's `onlyTranslate` for an unscaled,
    /// unrotated, unflipped sprite): `a === 1 && b === 0 && c === 0 && d === 1`.
    pub fn is_translation(&self) -> bool {
        let m = &self.0;
        m[0] == 1.0 && m[1] == 0.0 && m[2] == 0.0 && m[3] == 1.0
    }

    /// `x * a + y * c + e`, evaluated in f64 from the stored f32 elements, narrowed once.
    #[inline]
    pub fn x(&self, x: f32, y: f32) -> f32 {
        let m = &self.0;
        (f64::from(x) * f64::from(m[0]) + f64::from(y) * f64::from(m[2]) + f64::from(m[4])) as f32
    }

    /// `x * b + y * d + f`.
    #[inline]
    pub fn y(&self, x: f32, y: f32) -> f32 {
        let m = &self.0;
        (f64::from(x) * f64::from(m[1]) + f64::from(y) * f64::from(m[3]) + f64::from(m[5])) as f32
    }
}

/// The world rectangle the camera sees, as `Camera.preRender` computes `worldView`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldView {
    /// Left.
    pub x: f64,
    /// Top.
    pub y: f64,
    /// Width (`W / zoom`).
    pub width: f64,
    /// Height (`H / zoom`).
    pub height: f64,
}

impl WorldView {
    /// `Rectangle.right`.
    pub fn right(&self) -> f64 {
        self.x + self.width
    }
    /// `Rectangle.bottom`.
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }
}

impl Camera {
    /// Phaser's `midPoint`: the world point under the screen centre.
    pub fn mid_point(&self) -> (f64, f64) {
        (
            self.scroll_x + f64::from(self.width) * 0.5,
            self.scroll_y + f64::from(self.height) * 0.5,
        )
    }

    /// `worldView` exactly as `Camera.preRender` computes it (f64 throughout).
    pub fn world_view(&self) -> WorldView {
        let (mid_x, mid_y) = self.mid_point();
        let dw = f64::from(self.width) / self.zoom;
        let dh = f64::from(self.height) / self.zoom;
        WorldView {
            x: mid_x - dw / 2.0,
            y: mid_y - dh / 2.0,
            width: dw,
            height: dh,
        }
    }

    /// World to screen px in f64: `W/2 + (wx - midX) * zoom` (the `worldToScreen` of
    /// `driveCamera.ts`, which the DOM overlays use). Not the GPU path, which goes through
    /// [`Camera::view_matrix`] in f32 like Phaser.
    pub fn world_to_screen(&self, wx: f64, wy: f64) -> (f64, f64) {
        let (mid_x, mid_y) = self.mid_point();
        (
            f64::from(self.width) / 2.0 + (wx - mid_x) * self.zoom,
            f64::from(self.height) / 2.0 + (wy - mid_y) * self.zoom,
        )
    }

    /// The f32 view matrix Phaser builds in `preRender`.
    pub fn view_matrix(&self) -> ViewMatrix {
        let origin_x = f64::from(self.width) * 0.5;
        let origin_y = f64::from(self.height) * 0.5;
        // applyITRS(originX, originY, rotation 0, zoom, zoom): cos 0 = 1, sin 0 = 0.
        let a = (1.0 * self.zoom) as f32;
        let b = (0.0 * self.zoom) as f32;
        let c = (-0.0_f64 * self.zoom) as f32;
        let d = (1.0 * self.zoom) as f32;
        let e0 = origin_x as f32;
        let f0 = origin_y as f32;
        // translate(-scrollX - originX, -scrollY - originY)
        let tx = -self.scroll_x - origin_x;
        let ty = -self.scroll_y - origin_y;
        let e = (f64::from(a) * tx + f64::from(c) * ty + f64::from(e0)) as f32;
        let f = (f64::from(b) * tx + f64::from(d) * ty + f64::from(f0)) as f32;
        ViewMatrix([a, b, c, d, e, f])
    }
}

/// True when a sprite's quad is an axis-aligned rectangle drawn at exactly its source size, i.e.
/// its sprite matrix is a pure translation (scale 1, rotation 0). A flipped sprite is not (Phaser
/// applies a flip as a scale of -1), and neither is one marked `no_snap`.
pub fn sprite_is_translation(s: &Sprite) -> bool {
    if s.flags.flip_x || s.flags.flip_y || s.flags.no_snap {
        return false;
    }
    let q = &s.quad;
    let eps = 1e-3_f32;
    let same = |a: f32, b: f32| (a - b).abs() <= eps;
    same(q[0][1], q[1][1])
        && same(q[1][0], q[2][0])
        && same(q[2][1], q[3][1])
        && same(q[3][0], q[0][0])
        && same(q[1][0] - q[0][0], s.src[2])
        && same(q[3][1] - q[0][1], s.src[3])
}

/// The screen corners of a sprite after the camera and, where Phaser would, vertex rounding
/// (RENDER-07): rounded iff the camera's linear part is the identity AND the sprite's is.
pub fn project_sprite(s: &Sprite, view: &ViewMatrix) -> [[f32; 2]; 4] {
    let mut out = [[0.0_f32; 2]; 4];
    for (o, c) in out.iter_mut().zip(s.quad.iter()) {
        o[0] = view.x(c[0], c[1]);
        o[1] = view.y(c[0], c[1]);
    }
    if view.is_translation() && sprite_is_translation(s) {
        for o in &mut out {
            // `Math.round(quad[i])` stores back into a Float32Array: an integer, exactly.
            o[0] = js_round(f64::from(o[0])) as f32;
            o[1] = js_round(f64::from(o[1])) as f32;
        }
    }
    out
}

/// The world AABB of a sprite's quad (`[left, top, right, bottom]`, f32 like Phaser's `staticBox`).
pub fn quad_bounds(s: &Sprite) -> [f32; 4] {
    let mut b = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for c in &s.quad {
        b[0] = b[0].min(c[0]);
        b[1] = b[1].min(c[1]);
        b[2] = b[2].max(c[0]);
        b[3] = b[3].max(c[1]);
    }
    b
}

/// The RENDER-26 visibility test of one box against the padded, UNQUANTISED view:
/// `box.x1 <= x2 && box.x2 >= x1 && box.y1 <= y2 && box.y2 >= y1` with `x1 = view.x - 16` ...
pub fn box_visible(b: &[f32; 4], view: &WorldView) -> bool {
    let x1 = view.x - CULL_PAD;
    let y1 = view.y - CULL_PAD;
    let x2 = view.right() + CULL_PAD;
    let y2 = view.bottom() + CULL_PAD;
    f64::from(b[0]) <= x2 && f64::from(b[2]) >= x1 && f64::from(b[1]) <= y2 && f64::from(b[3]) >= y1
}

/// The RENDER-26 cull test for a sprite's quad against the camera (the unquantised test; the
/// quantised RECOMPUTE decision lives in [`crate::cull::Culler`]). A `no_cull` sprite is always
/// visible.
pub fn is_visible(sprite: &Sprite, cam: &Camera) -> bool {
    if sprite.flags.no_cull {
        return true;
    }
    box_visible(&quad_bounds(sprite), &cam.world_view())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_round_halves_go_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-0.5), 0.0);
        assert_eq!(js_round(0.49999999999999994), 0.0);
        assert_eq!(js_round(1e300), 1e300);
        assert!(js_round(f64::NAN).is_nan());
    }

    #[test]
    fn render_07_snap_only_at_zoom_one() {
        assert_eq!(snap(10.5, 1.0), 11.0);
        assert_eq!(snap(10.4, 1.0), 10.0);
        assert_eq!(snap(10.5, 1.5), 10.5);
        assert_eq!(snap(10.5, 2.0), 10.5);
        assert_eq!(snap(10.5, 0.999), 10.5);
    }

    #[test]
    fn view_matrix_matches_the_definition() {
        let cam = Camera {
            scroll_x: 100.0,
            scroll_y: 50.0,
            zoom: 1.5,
            width: 1400,
            height: 813,
        };
        let m = cam.view_matrix();
        // x' = W/2 + (x - (sx + W/2)) * z
        let (sx, sy) = cam.world_to_screen(300.0, 200.0);
        assert!((f64::from(m.x(300.0, 200.0)) - sx).abs() < 1e-3);
        assert!((f64::from(m.y(300.0, 200.0)) - sy).abs() < 1e-3);
        assert!(!m.is_translation());
        let one = Camera { zoom: 1.0, ..cam };
        assert!(one.view_matrix().is_translation());
    }
}
