//! `shared/src/office/effects.ts`: the effect sheets and the warp styles. The duration belongs to
//! the WORLD — the server moves the body between the two phases, so the effect is what hides a
//! real teleport and may not take longer on one machine than another.

/// `EffectSheet`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectSheet {
    pub id: &'static str,
    pub frame_w: u32,
    pub frame_h: u32,
    pub frames: u32,
}

pub const SCUFFLE_SHEET: EffectSheet = EffectSheet {
    id: "scuffle",
    frame_w: 32,
    frame_h: 32,
    frames: 4,
};
pub const MATRIX_RAIN_SHEET: EffectSheet = EffectSheet {
    id: "matrix-rain",
    frame_w: 32,
    frame_h: 128,
    frames: 1,
};
pub const MATRIX_RAIN_BAND_PX: f64 = 28.0;
pub const BEAM_SHEET: EffectSheet = EffectSheet {
    id: "beam",
    frame_w: 32,
    frame_h: 128,
    frames: 1,
};
pub const BEAM_BAND_PX: f64 = 40.0;
pub const PHOENIX_SHEET: EffectSheet = EffectSheet {
    id: "phoenix",
    frame_w: 24,
    frame_h: 32,
    frames: 6,
};
pub const IMPLODE_SHEET: EffectSheet = EffectSheet {
    id: "implode",
    frame_w: 16,
    frame_h: 16,
    frames: 4,
};
pub const SMOKE_SHEET: EffectSheet = EffectSheet {
    id: "smoke",
    frame_w: 24,
    frame_h: 24,
    frames: 5,
};
pub const FOLD_SHEET: EffectSheet = EffectSheet {
    id: "fold",
    frame_w: 32,
    frame_h: 16,
    frames: 4,
};

/// `EFFECT_SHEETS`: what the art route may serve, by id (never used as a path).
pub const EFFECT_SHEETS: [EffectSheet; 7] = [
    SCUFFLE_SHEET,
    MATRIX_RAIN_SHEET,
    BEAM_SHEET,
    PHOENIX_SHEET,
    IMPLODE_SHEET,
    FOLD_SHEET,
    SMOKE_SHEET,
];

/// `WarpStyleId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum WarpStyleId {
    #[default]
    Matrix,
    Beam,
    Phoenix,
    Implode,
    Smoke,
    Fold,
}

impl WarpStyleId {
    pub fn as_str(self) -> &'static str {
        warp_style(Some(self)).key
    }

    /// `isWarpStyleId` + the id: None for anything not in the table.
    pub fn parse(s: &str) -> Option<WarpStyleId> {
        WARP_STYLES.iter().find(|w| w.key == s).map(|w| w.id)
    }
}

/// `WarpStyle`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WarpStyle {
    pub id: WarpStyleId,
    pub key: &'static str,
    pub label: &'static str,
    pub duration_sec: f64,
    pub sheet: Option<EffectSheet>,
}

pub const WARP_STYLES: [WarpStyle; 6] = [
    WarpStyle {
        id: WarpStyleId::Matrix,
        key: "matrix",
        label: "Matrix",
        duration_sec: 0.7,
        sheet: Some(MATRIX_RAIN_SHEET),
    },
    WarpStyle {
        id: WarpStyleId::Beam,
        key: "beam",
        label: "Beam",
        duration_sec: 0.8,
        sheet: Some(BEAM_SHEET),
    },
    WarpStyle {
        id: WarpStyleId::Phoenix,
        key: "phoenix",
        label: "Phoenix",
        duration_sec: 1.0,
        sheet: Some(PHOENIX_SHEET),
    },
    WarpStyle {
        id: WarpStyleId::Implode,
        key: "implode",
        label: "Implosion",
        duration_sec: 0.65,
        sheet: Some(IMPLODE_SHEET),
    },
    WarpStyle {
        id: WarpStyleId::Smoke,
        key: "smoke",
        label: "Smoke",
        duration_sec: 0.55,
        sheet: Some(SMOKE_SHEET),
    },
    WarpStyle {
        id: WarpStyleId::Fold,
        key: "fold",
        label: "Fold",
        duration_sec: 0.45,
        sheet: Some(FOLD_SHEET),
    },
];

pub const DEFAULT_WARP_STYLE: WarpStyleId = WarpStyleId::Matrix;

/// `warpStyle`: an unknown or absent id resolves to the DEFAULT, never to "no effect" — an
/// unstyled warp still has to cover the teleport.
pub fn warp_style(id: Option<WarpStyleId>) -> &'static WarpStyle {
    let id = id.unwrap_or(DEFAULT_WARP_STYLE);
    WARP_STYLES.iter().find(|s| s.id == id).unwrap_or(&WARP_STYLES[0])
}

/// `warpStyle` from a stored string.
pub fn warp_style_str(id: &str) -> &'static WarpStyle {
    warp_style(WarpStyleId::parse(id))
}

/// `matrixRainScrollY`.
pub fn matrix_rain_scroll_y(progress: f64, frame_h: f64) -> f64 {
    MATRIX_RAIN_BAND_PX - progress * (frame_h + MATRIX_RAIN_BAND_PX)
}
