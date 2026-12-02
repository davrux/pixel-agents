//! The orientation algebra (SHAREDLOGIC-13). TS: `office/tileOrientation.ts`, `turnedExtent`,
//! `quarterTurnsOf`, `turnFacing` in `furnitureCatalog.ts`.
//!
//! Tiled's three flip bits (H=1, V=2, D=4) resolved to a Phaser-style `(flipX, flipY, angle)`.
//! A renderer that does not use "mirror then rotate about the centre" must reproduce the same
//! final picture.

use crate::js;

/// One of Tiled's eight orientations, as a mirror pair and a clockwise angle applied AFTER the
/// mirrors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Orientation {
    /// Mirror horizontally (in the picture's own space).
    pub flip_x: bool,
    /// Mirror vertically.
    pub flip_y: bool,
    /// Degrees clockwise: 0, 90 or 270.
    pub angle: u16,
}

impl Orientation {
    /// Identity: no mirror, no turn.
    pub const IDENTITY: Orientation = Orientation {
        flip_x: false,
        flip_y: false,
        angle: 0,
    };
}

const TABLE: [Orientation; 8] = [
    Orientation {
        flip_x: false,
        flip_y: false,
        angle: 0,
    },
    Orientation {
        flip_x: true,
        flip_y: false,
        angle: 0,
    },
    Orientation {
        flip_x: false,
        flip_y: true,
        angle: 0,
    },
    Orientation {
        flip_x: true,
        flip_y: true,
        angle: 0,
    },
    Orientation {
        flip_x: false,
        flip_y: true,
        angle: 90,
    },
    Orientation {
        flip_x: false,
        flip_y: false,
        angle: 90,
    },
    Orientation {
        flip_x: false,
        flip_y: false,
        angle: 270,
    },
    Orientation {
        flip_x: true,
        flip_y: false,
        angle: 90,
    },
];

/// `cellOrientation(bits)`: `!bits` (0, `undefined`, NaN) is row 0, else `TABLE[bits & 7]` after
/// `ToInt32` (`-1` gives 7, `2.5` gives 2, `8` gives 0, `15` gives 7).
pub fn cell_orientation(bits: f64) -> Orientation {
    if !js::num_truthy(bits) {
        return TABLE[0];
    }
    TABLE[(js::to_int32(bits) & 7) as usize]
}

/// `orientationOf(h, v, d)`: the same table for placements and decals.
pub fn orientation_of(h: bool, v: bool, d: bool) -> Orientation {
    cell_orientation(f64::from(
        u8::from(h) | (u8::from(v) << 1) | (u8::from(d) << 2),
    ))
}

/// `quarterTurnsOf(angle)`: 0..=3, or `None` when the angle is not a quarter turn. A non-finite
/// angle is `None` (not 0); a missing or zero one is 0.
pub fn quarter_turns_of(angle: Option<f64>) -> Option<u8> {
    let a = angle.unwrap_or(0.0);
    if !a.is_finite() {
        return None;
    }
    if !js::num_truthy(a) {
        return Some(0);
    }
    let norm = ((a % 360.0) + 360.0) % 360.0;
    if norm % 90.0 != 0.0 {
        return None;
    }
    Some((norm / 90.0) as u8)
}

/// `turnedExtent(w, h, angle)`: the box a piece OCCUPIES, in px. A quarter turn swaps the sides
/// EXACTLY (never via `cos(90°)`, whose 6e-17 would ceil into an extra blocked cell); any other
/// angle is the box around the turned art, rounded to whole pixels before any cell division. A
/// non-finite angle gives `(NaN, NaN)` as the TS does.
pub fn turned_extent(w: f64, h: f64, angle: Option<f64>) -> (f64, f64) {
    match quarter_turns_of(angle) {
        Some(0) | Some(2) => (w, h),
        Some(_) => (h, w),
        None => {
            let a = angle.unwrap_or(0.0);
            let rad = ((a % 360.0) * std::f64::consts::PI) / 180.0;
            let c = rad.cos().abs();
            let s = rad.sin().abs();
            (js::math_round(w * c + h * s), js::math_round(w * s + h * c))
        }
    }
}

/// `turnFacing(dir, angle)`: a facing turned clockwise on screen (DOWN to LEFT to UP to RIGHT to
/// DOWN). A non-quarter angle, or a `dir` that is not one of the four, is returned unchanged.
pub fn turn_facing(dir: i32, angle: Option<f64>) -> i32 {
    let q = match quarter_turns_of(angle) {
        None | Some(0) => return dir,
        Some(q) => q as usize,
    };
    const CW: [i32; 4] = [0, 1, 3, 2];
    match CW.iter().position(|&d| d == dir) {
        Some(at) => CW[(at + q) % 4],
        None => dir,
    }
}

/// `mirrorFacing(dir, h, v)`: a horizontal mirror swaps LEFT and RIGHT, then a vertical mirror
/// swaps UP and DOWN; each is independent and they apply in that order.
pub fn mirror_facing(dir: i32, h: bool, v: bool) -> i32 {
    let mut d = dir;
    if h {
        d = match d {
            1 => 2,
            2 => 1,
            other => other,
        };
    }
    if v {
        d = match d {
            3 => 0,
            0 => 3,
            other => other,
        };
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_rows_and_masking() {
        let rows: Vec<_> = (0..8).map(|m| cell_orientation(f64::from(m))).collect();
        assert_eq!(
            rows[4],
            Orientation {
                flip_x: false,
                flip_y: true,
                angle: 90
            }
        );
        assert_eq!(
            rows[6],
            Orientation {
                flip_x: false,
                flip_y: false,
                angle: 270
            }
        );
        assert_eq!(
            rows[7],
            Orientation {
                flip_x: true,
                flip_y: false,
                angle: 90
            }
        );
        assert_eq!(cell_orientation(8.0), rows[0]);
        assert_eq!(cell_orientation(15.0), rows[7]);
        assert_eq!(cell_orientation(-1.0), rows[7]);
        assert_eq!(cell_orientation(2.5), rows[2]);
        assert_eq!(cell_orientation(f64::NAN), rows[0]);
        assert_eq!(orientation_of(true, false, true), rows[5]);
    }

    #[test]
    fn recorded_vectors_of_8_3() {
        assert_eq!(turned_extent(32.0, 16.0, Some(37.0)), (35.0, 32.0));
        assert_eq!(turned_extent(32.0, 16.0, Some(90.0)), (16.0, 32.0));
        assert_eq!(turned_extent(32.0, 16.0, Some(180.0)), (32.0, 16.0));
        assert_eq!(turned_extent(32.0, 16.0, Some(45.0)), (34.0, 34.0));
        assert_eq!(turned_extent(32.0, 16.0, None), (32.0, 16.0));
        assert_eq!(turned_extent(16.0, 32.0, Some(-90.0)), (32.0, 16.0));
        let q: Vec<_> = [
            Some(0.0),
            Some(90.0),
            Some(-90.0),
            Some(450.0),
            Some(37.0),
            Some(f64::NAN),
            None,
        ]
        .map(quarter_turns_of)
        .into();
        assert_eq!(q, [Some(0), Some(1), Some(3), Some(1), None, None, Some(0)]);
        let rows: Vec<Vec<i32>> = (0..4)
            .map(|d| {
                [0.0, 90.0, 180.0, 270.0]
                    .map(|a| turn_facing(d, Some(a)))
                    .into()
            })
            .collect();
        assert_eq!(
            rows,
            [
                vec![0, 1, 3, 2],
                vec![1, 3, 2, 0],
                vec![2, 0, 1, 3],
                vec![3, 2, 0, 1]
            ]
        );
        let (w, h) = turned_extent(32.0, 16.0, Some(f64::NAN));
        assert!(w.is_nan() && h.is_nan());
    }

    #[test]
    fn mirrored_facings() {
        assert_eq!(mirror_facing(1, true, false), 2);
        assert_eq!(mirror_facing(3, false, true), 0);
        assert_eq!(mirror_facing(1, true, true), 2);
        assert_eq!(mirror_facing(0, true, false), 0);
        assert_eq!(turn_facing(4, Some(90.0)), 4);
        assert_eq!(turn_facing(1, Some(37.0)), 1);
    }
}
