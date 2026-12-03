//! `shared/src/office/tileOrientation.ts`: Tiled's eight orientations, and what a turn does to a
//! placement's box and facing. Resolved in `entry_for` because the cells a piece occupies decide
//! blocking, seats and depth — a picture-only rotation is a collision bug with a plausible screenshot.

use crate::types::Direction;

pub const ORIENT_H: u8 = 1;
pub const ORIENT_V: u8 = 2;
pub const ORIENT_D: u8 = 4;
pub const ORIENT_MASK: u8 = ORIENT_H | ORIENT_V | ORIENT_D;

/// `CellOrientation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellOrientation {
    pub flip_x: bool,
    pub flip_y: bool,
    /// 0, 90 or 270.
    pub angle: u16,
}

const fn co(flip_x: bool, flip_y: bool, angle: u16) -> CellOrientation {
    CellOrientation { flip_x, flip_y, angle }
}

const TABLE: [CellOrientation; 8] = [
    co(false, false, 0),
    co(true, false, 0),
    co(false, true, 0),
    co(true, true, 0),
    co(false, true, 90),
    co(false, false, 90),
    co(false, false, 270),
    co(true, false, 90),
];

/// `cellOrientation`.
pub fn cell_orientation(bits: u8) -> CellOrientation {
    TABLE[(bits & ORIENT_MASK) as usize]
}

/// `orientationOf`.
pub fn orientation_of(h: bool, v: bool, d: bool) -> CellOrientation {
    cell_orientation((if h { ORIENT_H } else { 0 }) | (if v { ORIENT_V } else { 0 }) | (if d { ORIENT_D } else { 0 }))
}

/// `quarterTurnsOf`: 0-3 for a multiple of 90°, None for any other angle (or a non-finite one).
pub fn quarter_turns_of(angle: Option<f64>) -> Option<u8> {
    let a = angle.unwrap_or(0.0);
    if !a.is_finite() {
        return None;
    }
    if a == 0.0 {
        return Some(0);
    }
    let norm = ((a % 360.0) + 360.0) % 360.0;
    if norm % 90.0 != 0.0 {
        return None;
    }
    Some((norm / 90.0) as u8)
}

/// `turnedExtent`: the box a turned piece OCCUPIES — an exact swap for a quarter turn (cos 90° is
/// 6e-17, which would ceil into an extra blocked cell), the rounded enclosing rectangle otherwise.
pub fn turned_extent(w: f64, h: f64, angle: Option<f64>) -> (f64, f64) {
    match quarter_turns_of(angle) {
        Some(0) | Some(2) => (w, h),
        Some(_) => (h, w),
        None => {
            let rad = ((angle.unwrap_or(0.0) % 360.0) * std::f64::consts::PI) / 180.0;
            let c = rad.cos().abs();
            let s = rad.sin().abs();
            (js_round(w * c + h * s), js_round(w * s + h * c))
        }
    }
}

/// `turnFacing`: a facing turned clockwise by the placement's quarter turns.
pub fn turn_facing(dir: Direction, angle: Option<f64>) -> Direction {
    let q = match quarter_turns_of(angle) {
        Some(q) if q != 0 => q,
        _ => return dir,
    };
    const CW: [Direction; 4] = [Direction::Down, Direction::Left, Direction::Up, Direction::Right];
    let at = CW.iter().position(|d| *d == dir).unwrap_or(0);
    CW[(at + q as usize) % 4]
}

/// `Math.round`: ties go UP (towards +inf), unlike `f64::round`, and without the `x + 0.5`
/// precision trap at 0.49999999999999994.
pub fn js_round(v: f64) -> f64 {
    let f = v.floor();
    if v - f >= 0.5 { f + 1.0 } else { f }
}
