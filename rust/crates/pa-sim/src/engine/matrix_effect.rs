//! `shared/src/office/engine/matrixEffect.ts`: the shared phase of a warp. Presentation curves
//! live in the client; what both sides must agree on is the progress and the flicker hash.

use crate::constants::{MATRIX_FLICKER_FPS, MATRIX_FLICKER_VISIBILITY_THRESHOLD, MATRIX_RAIN_FLICKER_DIM};
use crate::effects::warp_style;
use crate::types::Character;

/// `warpProgress`: 0…1 through the current phase, at the active style's duration.
pub fn warp_progress(ch: &Character) -> f64 {
    let seconds = warp_style(ch.warp_style).duration_sec;
    (ch.matrix_effect_timer / seconds).clamp(0.0, 1.0)
}

/// `matrixRainDim`.
pub fn matrix_rain_dim(ch: &Character) -> f64 {
    let t = (ch.matrix_effect_timer * MATRIX_FLICKER_FPS).floor() as i64;
    let hash = (ch.id as i64 * 7 + t * 31) & 0xff;
    if hash < MATRIX_FLICKER_VISIBILITY_THRESHOLD {
        1.0
    } else {
        MATRIX_RAIN_FLICKER_DIM
    }
}
