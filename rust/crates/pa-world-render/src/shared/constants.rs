//! The presentation constants of `shared/src/office/constants.ts` and `client/src/render/*` that
//! the renderer reads (values quoted in native/docs/spec/render.md §3.1).

pub const TILE: f32 = 16.0;
pub const WALK_FRAME_DURATION_SEC: f64 = 0.075;
pub const TYPE_FRAME_DURATION_SEC: f64 = 0.3;
pub const COFFEE_FRAME_DURATION_SEC: f64 = 0.5;
pub const COFFEE_FRAME_COUNT: u32 = 2;
pub const PET_WALK_FRAME_DURATION_SEC: f64 = 0.12;
pub const PET_TAIL_WAG_DURATION_SEC: f64 = 0.35;
pub const PET_DRINK_FRAME_DURATION_SEC: f64 = 0.4;
pub const PET_IDLE_FRAME_DURATION_SEC: f64 = 0.4;
pub const PET_TALK_FRAME_DURATION_SEC: f64 = 0.4;
pub const SCUFFLE_FRAME_DURATION_SEC: f64 = 0.09;
pub const PET_EFFECT_DURATION_SEC: f32 = 0.3;

pub const FLOOR_DEPTH: f32 = -100000.0;
pub const BUBBLE_DEPTH: f32 = 1_000_000.0;
pub const MARKER_DEPTH: f32 = 1_000_001.0;
pub const MATRIX_RAIN_DEPTH_OFFSET: f32 = 0.01;
pub const CHARACTER_Z_SORT_OFFSET: f32 = 0.5;
pub const PET_Z_SORT_OFFSET: f32 = 0.5;
pub const CHARACTER_SITTING_OFFSET_PX: f32 = 6.0;
pub const BUBBLE_SITTING_OFFSET_PX: f32 = 10.0;
pub const BUBBLE_VERTICAL_OFFSET_PX: f32 = 24.0;
pub const BUBBLE_FADE_DURATION_SEC: f32 = 0.5;
pub const CHARACTER_HIT_HEIGHT: f32 = 24.0;
pub const DRIVER_SEAT_OFFSET_PX: f32 = 4.0;
pub const HELMET_SIZE: u32 = 14;
pub const KART_MAX_SPEED_PX_PER_SEC: f32 = 320.0;
pub const KART_BOARD_REACH_TILES: f32 = 5.0;

/// Marker sizes in world px (`PhaserRenderer.ts:128-148`).
pub const MARKER_SIP_SIZE: f32 = 7.5;
pub const MARKER_AFK_SIZE: f32 = 6.0;
pub const PET_BADGE_SIZE: f32 = 6.5;
pub const MARKER_ROW_OFFSET_PX: f32 = 34.0;
pub const MARKER_GAP_PX: f32 = 1.5;
pub const PET_BADGE_OFFSET_PX: f32 = 18.0;
pub const SIP_PERIOD_MS: f64 = 2200.0;

/// Skid marks (`PhaserRenderer.ts:85-90`).
pub const SKID_RING: usize = 96;
pub const SKID_INTERVAL_MS: f64 = 55.0;
pub const SKID_FADE_MS: f64 = 2600.0;
pub const SKID_ALPHA: f32 = 0.4;

/// Camera (`OfficeScene.ts:220, 2098, 2147`).
pub const DEFAULT_ZOOM: f32 = 1.5;
pub const MAX_ZOOM: f32 = 14.0;
pub const CLICK_DRIFT_PX: f32 = 10.0;
pub const DOUBLE_CLICK_MS: f64 = 350.0;
