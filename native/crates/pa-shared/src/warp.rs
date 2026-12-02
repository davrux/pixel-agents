//! Warp styles and effect sheets (SHAREDLOGIC-30). TS: `office/effects.ts`.
//!
//! How a pawn arrives and leaves is the owner's choice, from one table. The DURATION belongs to
//! the world, not the renderer: between the two phases the server moves the body, so the effect is
//! what hides a real teleport. The curves (alpha, squeeze, tint, overlay placement) are
//! renderer-private (`render/warpFx.ts`) and live in pa-render, not here.

use crate::js;

/// `MATRIX_RAIN_BAND_PX`.
pub const MATRIX_RAIN_BAND_PX: f64 = 28.0;
/// `BEAM_BAND_PX`.
pub const BEAM_BAND_PX: f64 = 40.0;
/// `DEFAULT_WARP_STYLE`.
pub const DEFAULT_WARP_STYLE: &str = "matrix";
/// `MATRIX_EFFECT_DURATION_SEC`.
pub const MATRIX_EFFECT_DURATION_SEC: f64 = 0.7;

/// An effect sheet: served at `GET {origin}/art/effect/{id}` and registered as `"fx:" + id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectSheet {
    /// Sheet id.
    pub id: &'static str,
    /// Frame width.
    pub frame_w: u32,
    /// Frame height.
    pub frame_h: u32,
    /// Number of frames laid out horizontally.
    pub frames: u32,
}

macro_rules! sheet {
    ($id:literal, $w:literal, $h:literal, $n:literal) => {
        EffectSheet {
            id: $id,
            frame_w: $w,
            frame_h: $h,
            frames: $n,
        }
    };
}

/// `SCUFFLE_SHEET` (the pet fight cloud).
pub const SCUFFLE_SHEET: EffectSheet = sheet!("scuffle", 32, 32, 4);
/// `MATRIX_RAIN_SHEET` (tiled, scrolled).
pub const MATRIX_RAIN_SHEET: EffectSheet = sheet!("matrix-rain", 32, 128, 1);
/// `BEAM_SHEET` (tiled, scrolled).
pub const BEAM_SHEET: EffectSheet = sheet!("beam", 32, 128, 1);
/// `PHOENIX_SHEET`.
pub const PHOENIX_SHEET: EffectSheet = sheet!("phoenix", 24, 32, 6);
/// `IMPLODE_SHEET`.
pub const IMPLODE_SHEET: EffectSheet = sheet!("implode", 16, 16, 4);
/// `FOLD_SHEET`.
pub const FOLD_SHEET: EffectSheet = sheet!("fold", 32, 16, 4);
/// `SMOKE_SHEET`.
pub const SMOKE_SHEET: EffectSheet = sheet!("smoke", 24, 24, 5);

/// `EFFECT_SHEETS`, in TS order.
pub const EFFECT_SHEETS: [EffectSheet; 7] = [
    SCUFFLE_SHEET,
    MATRIX_RAIN_SHEET,
    BEAM_SHEET,
    PHOENIX_SHEET,
    IMPLODE_SHEET,
    FOLD_SHEET,
    SMOKE_SHEET,
];

/// One row of `WARP_STYLES`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WarpStyle {
    /// Id (`matrix`, `beam`, `phoenix`, `implode`, `smoke`, `fold`).
    pub id: &'static str,
    /// Label in settings.
    pub label: &'static str,
    /// Duration of one PHASE in seconds (the world's number, not the renderer's).
    pub duration_sec: f64,
    /// The effect sheet it needs. A sheet that failed to load draws no overlay and the body is
    /// drawn whole.
    pub sheet: EffectSheet,
}

/// `WARP_STYLES`, in TS order.
pub const WARP_STYLES: [WarpStyle; 6] = [
    WarpStyle {
        id: "matrix",
        label: "Matrix",
        duration_sec: 0.7,
        sheet: MATRIX_RAIN_SHEET,
    },
    WarpStyle {
        id: "beam",
        label: "Beam",
        duration_sec: 0.8,
        sheet: BEAM_SHEET,
    },
    WarpStyle {
        id: "phoenix",
        label: "Phoenix",
        duration_sec: 1.0,
        sheet: PHOENIX_SHEET,
    },
    WarpStyle {
        id: "implode",
        label: "Implosion",
        duration_sec: 0.65,
        sheet: IMPLODE_SHEET,
    },
    WarpStyle {
        id: "smoke",
        label: "Smoke",
        duration_sec: 0.55,
        sheet: SMOKE_SHEET,
    },
    WarpStyle {
        id: "fold",
        label: "Fold",
        duration_sec: 0.45,
        sheet: FOLD_SHEET,
    },
];

/// The whole table, in TS order.
pub fn warp_styles() -> &'static [WarpStyle] {
    &WARP_STYLES
}

/// `isWarpStyleId(id)`: one of the six ids exactly.
pub fn is_warp_style_id(id: &str) -> bool {
    WARP_STYLES.iter().any(|s| s.id == id)
}

/// `warpStyle(id)`: an unknown, empty or missing id resolves to the DEFAULT (`matrix`), never to
/// "no effect" (the opposite of the controller rule, for the opposite reason: an unstyled warp
/// still has to cover the teleport).
pub fn warp_style(id: &str) -> &'static WarpStyle {
    WARP_STYLES
        .iter()
        .find(|s| s.id == id)
        .unwrap_or(&WARP_STYLES[0])
}

/// `warpProgress(ch)`: `clamp(timer / duration, 0, 1)` of the pawn's local warp timer.
pub fn warp_progress(timer_sec: f64, style: &WarpStyle) -> f64 {
    js::min(js::max(timer_sec / style.duration_sec, 0.0), 1.0)
}

/// `matrixRainScrollY(progress, frameH)` = `28 - progress*(frameH + 28)`: the tiled sheet's
/// `tilePositionY`. (The renderer's own band function takes the style's band; the beam uses 40.)
pub fn matrix_rain_scroll_y(progress: f64, frame_h: f64) -> f64 {
    MATRIX_RAIN_BAND_PX - progress * (frame_h + MATRIX_RAIN_BAND_PX)
}

/// `matrixRainDim(ch)`: flicker at 30 fps; `hash = ((id*7 + t*31) & 0xff)` after the ToInt32 wrap,
/// `hash < 205 ? 1.0 : 0.72`.
pub fn matrix_rain_dim(id: f64, timer_sec: f64) -> f64 {
    let t = (timer_sec * 30.0).floor();
    let hash = js::to_int32(id * 7.0 + t * 31.0) & 0xff;
    if hash < 205 { 1.0 } else { 0.72 }
}

/// The local warp state of a pawn (`applyChar`, `OfficeScene.ts:1262-1280`). The timer is
/// advanced locally each frame; everything else comes from the synced fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WarpPhase {
    /// `spawn` or `despawn` while a phase runs.
    pub effect: Option<String>,
    /// Seconds into the phase.
    pub timer_sec: f64,
    /// The synced style while a phase runs (`''` is no phase).
    pub style: Option<String>,
}

impl WarpPhase {
    /// Applies one patch. The timer is RE-SEEDED on any change of effect, including
    /// despawn to spawn within one server tick, which is what makes the arrival sweep play
    /// instead of popping; with no effect it resets to 0.
    pub fn apply(&mut self, effect: &str, synced_timer: f64, style: &str) {
        let me = (!effect.is_empty()).then_some(effect);
        if let Some(m) = me {
            if self.effect.as_deref() != Some(m) {
                self.timer_sec = if js::num_truthy(synced_timer) {
                    synced_timer
                } else {
                    0.0
                };
            }
        } else {
            self.timer_sec = 0.0;
        }
        self.effect = me.map(str::to_owned);
        self.style = (!style.is_empty()).then(|| style.to_owned());
    }

    /// Advances the local timer by one frame while a phase runs.
    pub fn tick(&mut self, delta_sec: f64) {
        if self.effect.is_some() {
            self.timer_sec += delta_sec;
        }
    }

    /// Progress 0..=1 of the running phase.
    pub fn progress(&self) -> f64 {
        warp_progress(
            self.timer_sec,
            warp_style(self.style.as_deref().unwrap_or("")),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_vectors() {
        assert_eq!(warp_style("beam").duration_sec, 0.8);
        assert_eq!(warp_style("").id, "matrix");
        assert_eq!(warp_style("zzz").id, "matrix");
        assert_eq!(matrix_rain_scroll_y(0.0, 32.0), 28.0);
        assert_eq!(matrix_rain_scroll_y(1.0, 32.0), -32.0);
        assert_eq!(matrix_rain_scroll_y(0.5, 64.0), -18.0);
        assert_eq!(warp_progress(0.5, warp_style("phoenix")), 0.5);
        assert_eq!(warp_progress(2.0, warp_style("")), 1.0);
        assert_eq!(warp_progress(-1.0, warp_style("x")), 0.0);
        assert_eq!(matrix_rain_dim(3.0, 0.1), 1.0);
        assert_eq!(matrix_rain_dim(3.0, 0.2), 0.72);
        let dims: Vec<f64> = (0..12)
            .map(|i| matrix_rain_dim(7.0, f64::from(i) / 30.0 + 0.001))
            .collect();
        assert_eq!(
            dims,
            [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.72, 1.0, 1.0, 1.0, 1.0, 1.0]
        );
    }

    #[test]
    fn id_check_is_exact() {
        assert!(is_warp_style_id("fold"));
        assert!(!is_warp_style_id("MATRIX") && !is_warp_style_id(""));
    }

    #[test]
    fn despawn_to_spawn_reseeds() {
        let mut w = WarpPhase::default();
        w.apply("despawn", 0.4, "beam");
        assert_eq!(w.timer_sec, 0.4);
        w.tick(0.1);
        w.apply("despawn", 0.1, "beam");
        assert!(
            (w.timer_sec - 0.5).abs() < 1e-12,
            "same effect keeps the local timer"
        );
        w.apply("spawn", 0.0, "beam");
        assert_eq!(w.timer_sec, 0.0);
        w.apply("", 0.3, "");
        assert_eq!(
            (w.effect.clone(), w.style.clone(), w.timer_sec),
            (None, None, 0.0)
        );
    }
}
