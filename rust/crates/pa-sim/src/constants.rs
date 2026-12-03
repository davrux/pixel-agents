//! `shared/src/office/constants.ts` — the engine's numbers, same values. The race constants live
//! in `pa_race::constants` (the kart model needs them and does not depend on this crate) and are
//! re-exported here, so `constants::KART_RADIUS_PX` works from either side.

pub use pa_race::constants::*;

pub const TILE_SIZE: i32 = 16;
pub const DEFAULT_COLS: i32 = 20;
pub const DEFAULT_ROWS: i32 = 11;
/// Raised for the race tracks (2026-09-13): a car four tiles long wants roads nine to eleven wide.
pub const MAX_COLS: i32 = 200;
pub const MAX_ROWS: i32 = 160;

// ── Character animation / movement ─────────────────────────────
pub const WALK_SPEED_PX_PER_SEC: f64 = 96.0;
pub const WALK_FRAME_DURATION_SEC: f64 = 0.075;
pub const TYPE_FRAME_DURATION_SEC: f64 = 0.3;
pub const WANDER_PAUSE_MIN_SEC: f64 = 2.0;
pub const WANDER_PAUSE_MAX_SEC: f64 = 20.0;
pub const WANDER_MOVES_BEFORE_REST_MIN: i32 = 3;
pub const WANDER_MOVES_BEFORE_REST_MAX: i32 = 6;
pub const SEAT_REST_MIN_SEC: f64 = 120.0;
pub const SEAT_REST_MAX_SEC: f64 = 240.0;

// ── Coffee breaks (idle agents at appliances) ──────────────────
pub const COFFEE_BREAK_CHANCE: f64 = 0.12;
pub const COFFEE_STAND_MIN_SEC: f64 = 4.0;
pub const COFFEE_STAND_MAX_SEC: f64 = 9.0;
pub const COFFEE_FRAME_DURATION_SEC: f64 = 0.5;
pub const COFFEE_FRAME_COUNT: u32 = 2;
pub const COFFEE_COOLDOWN_MIN_SEC: f64 = 30.0;
pub const COFFEE_COOLDOWN_MAX_SEC: f64 = 90.0;

// ── Pets ───────────────────────────────────────────────────────
pub const PET_LIFESPAN_SEC: f64 = 600.0;
pub const PET_WALK_SPEED_PX_PER_SEC: f64 = 40.0;
pub const PET_WALK_FRAME_DURATION_SEC: f64 = 0.12;
pub const PET_TAIL_WAG_DURATION_SEC: f64 = 0.35;
pub const PET_WANDER_PAUSE_MIN_SEC: f64 = 1.5;
pub const PET_WANDER_PAUSE_MAX_SEC: f64 = 8.0;
pub const PET_SIT_MIN_SEC: f64 = 8.0;
pub const PET_SIT_MAX_SEC: f64 = 25.0;
pub const PET_SIT_CHANCE: f64 = 0.4;
pub const PET_SHOO_RADIUS_TILES: i32 = 5;
pub const PET_FLEE_RANGE_TILES: i32 = 7;
/// 3 × the shoo radius, and 10 would be a regression: a diagonal Chebyshev 5 is TEN steps on a
/// 4-connected grid, so twice the radius is the open-floor worst case, not slack.
pub const PET_CHASE_RANGE_TILES: i32 = 3 * PET_SHOO_RADIUS_TILES;
/// Candidates a pet's target search probes before giving up — a map's floor is one component in
/// practice, so the first probe answers (see `pick_reachable`).
pub const PET_TARGET_PATH_TRIES: usize = 3;
/// Random probes a spawn makes for a free tile before the exhaustive filter.
pub const SPAWN_PROBE_TRIES: usize = 8;
/// Hunter and quarry re-aim on the SAME cadence: reacting twice as often is a speed advantage.
pub const PET_REACTION_REPATH_SEC: f64 = 0.5;
pub const PET_CATCH_RADIUS_TILES: i32 = 1;
pub const PET_SCUFFLE_DURATION_SEC: f64 = 1.5;
/// An immunity for both roles after a fight (101 clouds in three minutes when it gated only the
/// hunter; 2 with this).
pub const PET_SCUFFLE_COOLDOWN_SEC: f64 = 90.0;
/// Not even odds (a bird beating the cat is funny because it is rare), not certainty either.
pub const PET_HUNTER_WIN_CHANCE: f64 = 0.6;
pub const PET_AFTERMATH_DURATION_SEC: f64 = 1.2;
pub const SCUFFLE_FRAME_DURATION_SEC: f64 = 0.09;
pub const PET_DRINK_CHANCE: f64 = 0.15;
pub const PET_DRINK_MIN_SEC: f64 = 4.0;
pub const PET_DRINK_MAX_SEC: f64 = 10.0;
pub const PET_DRINK_FRAME_DURATION_SEC: f64 = 0.4;
pub const PET_IDLE_FRAME_DURATION_SEC: f64 = 0.4;
pub const PET_TALK_CHANCE: f64 = 0.12;
pub const PET_TALK_MIN_SEC: f64 = 3.0;
pub const PET_TALK_MAX_SEC: f64 = 8.0;
pub const PET_TALK_FRAME_DURATION_SEC: f64 = 0.4;
pub const PET_EFFECT_DURATION_SEC: f64 = 0.3;
pub const PET_Z_SORT_OFFSET: f64 = 0.5;

// ── Matrix effect ──────────────────────────────────────────────
pub const MATRIX_EFFECT_DURATION_SEC: f64 = 0.7;
pub const MATRIX_RAIN_FLICKER_DIM: f64 = 0.72;
pub const MATRIX_FLICKER_FPS: f64 = 30.0;
pub const MATRIX_FLICKER_VISIBILITY_THRESHOLD: i64 = 205;

// ── Rendering-adjacent numbers the engine reads ────────────────
pub const CHARACTER_BASELINE_HEIGHT: i32 = 32;
pub const CHARACTER_SITTING_OFFSET_PX: f64 = 6.0;
pub const CHARACTER_Z_SORT_OFFSET: f64 = 0.5;
pub const BUBBLE_FADE_DURATION_SEC: f64 = 0.5;
pub const BUBBLE_SITTING_OFFSET_PX: f64 = 10.0;
pub const BUBBLE_VERTICAL_OFFSET_PX: f64 = 24.0;

// ── Game logic ─────────────────────────────────────────────────
pub const MAX_DELTA_TIME_SEC: f64 = 0.1;
pub const WAITING_BUBBLE_DURATION_SEC: f64 = 2.0;
pub const DISMISS_BUBBLE_FAST_FADE_SEC: f64 = 0.3;
pub const INACTIVE_SEAT_TIMER_MIN_SEC: f64 = 3.0;
pub const INACTIVE_SEAT_TIMER_RANGE_SEC: f64 = 2.0;
pub const PALETTE_COUNT: usize = 6;
pub const AUTO_ON_FACING_DEPTH: i32 = 3;
pub const AUTO_ON_SIDE_DEPTH: i32 = 2;
pub const CHARACTER_HIT_HALF_WIDTH: f64 = 8.0;
pub const CHARACTER_HIT_HEIGHT: f64 = 24.0;
pub const TOOL_OVERLAY_VERTICAL_OFFSET: f64 = 32.0;

// ── Token fuel gauge ───────────────────────────────────────────
pub const MAX_CONTEXT_TOKENS: u32 = 200_000;
pub const TOKEN_WARN_THRESHOLD: f64 = 0.6;
pub const TOKEN_DANGER_THRESHOLD: f64 = 0.8;
pub const TOKEN_CRITICAL_THRESHOLD: f64 = 0.95;

/// A walk-over item (a rug) sorts below every entity.
pub const WALK_OVER_DEPTH: f64 = -99998.0;
/// Flat decals: just above the floor, just below walk-over furniture.
pub const DECAL_DEPTH: f64 = -99998.5;
