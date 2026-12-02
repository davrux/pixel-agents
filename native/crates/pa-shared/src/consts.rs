//! Wire constants, the protocol version gate and the numeric constants of
//! `shared/src/office/constants.ts` (SHAREDLOGIC-01, -31, -32).
//!
//! The numbers are checked name by name against the recorded `constants.json` fixture
//! (`tests/sharedlogic_fixtures.rs`), which was produced by importing the TypeScript module.

/// `PROTOCOL_VERSION` the native client speaks (`shared/src/protocol.ts:111`). The server and
/// this number are the fixed contract.
pub const PROTOCOL_VERSION: u32 = 31;
/// Layout format version the client accepts, and nothing else (WIRE-20).
pub const LAYOUT_VERSION: u32 = 3;
/// `WORLD_ROOM`.
pub const WORLD_ROOM: &str = "world";
/// `DEFAULT_ZONE`.
pub const DEFAULT_ZONE: &str = "uponu";
/// `KICK_CLOSE_CODE` (must not collide with Colyseus 4000, 4002, 4010).
pub const KICK_CLOSE_CODE: u16 = 4100;
/// `MAX_WS_PAYLOAD_BYTES`: the server limit; the client must not send a larger frame.
pub const MAX_WS_PAYLOAD_BYTES: usize = 12 * 1024 * 1024;
/// `MAX_NAME_LEN`.
pub const MAX_NAME_LEN: usize = 32;
/// `MAX_TEXT_LABEL_LEN` (save-time cap, informational for a read-only client).
pub const MAX_TEXT_LABEL_LEN: u32 = 48;
/// `MAX_TEXT_LABELS`.
pub const MAX_TEXT_LABELS: u32 = 200;
/// `MAX_PLACED_IMAGES`.
pub const MAX_PLACED_IMAGES: u32 = 100;
/// `MAX_IMAGE_FOOTPRINT_TILES`.
pub const MAX_IMAGE_FOOTPRINT_TILES: u32 = 128;
/// `PLAYER_AVATAR_SKIN_PREFIX`.
pub const PLAYER_AVATAR_SKIN_PREFIX: &str = "pa:";
/// `TEXT_LABEL_DEFAULT_FONT_SIZE` (px).
pub const TEXT_LABEL_DEFAULT_FONT_SIZE: u32 = 8;
/// `TEXT_LABEL_DEFAULT_FONT_FAMILY`.
pub const TEXT_LABEL_DEFAULT_FONT_FAMILY: &str = "'FS Pixel Sans', monospace";
/// World tile size in CSS pixels.
pub const TILE_SIZE: u32 = 16;
/// Largest map the server accepts, columns (`MAX_COLS`).
pub const MAX_COLS: u32 = 200;
/// Largest map the server accepts, rows (`MAX_ROWS`).
pub const MAX_ROWS: u32 = 160;
/// Chat line cap in UTF-16 units (client input `maxLength`, server cut).
pub const CHAT_MAX_UTF16: usize = 200;
/// Speech-bubble cap in UTF-16 units.
pub const BUBBLE_MAX_UTF16: usize = 120;
/// `RACE_COUNTDOWN_CHOICES` (seconds, panel buttons).
pub const RACE_COUNTDOWN_CHOICES: [u32; 3] = [3, 5, 10];
/// `FINAL_LAP_AT` (`raceState.ts`).
pub const FINAL_LAP_AT: f64 = 0.95;
/// `RACE_GREEN_MS` (`raceState.ts`): the clock the server releases the cars on.
pub const RACE_GREEN_MS: u32 = 700;

/// Result of comparing the server's `protocol` with ours (WIRE-11, the version-gate chip).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolCheck {
    /// Server speaks an older protocol than this build.
    ServerOlder,
    /// Same protocol.
    Equal,
    /// Server is newer: this build must offer an update.
    ServerNewer,
}

/// Compares a server-reported protocol number with [`PROTOCOL_VERSION`].
pub fn check_protocol(server: u32) -> ProtocolCheck {
    use std::cmp::Ordering::*;
    match server.cmp(&PROTOCOL_VERSION) {
        Less => ProtocolCheck::ServerOlder,
        Equal => ProtocolCheck::Equal,
        Greater => ProtocolCheck::ServerNewer,
    }
}

/// How the version chip words a mismatch (`versionGate.ts` `checkProtocol`, desktop branch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionFlag {
    /// `"protocol: server {s}, this build {o}"` plus `" · server {v}"` when the server sent its
    /// build version.
    pub detail: String,
    /// `behind` (offer an update) when the server is newer, `ahead` when it is older.
    pub standing: Standing,
}

/// The chip's standing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// The server is newer than this build: offer the update.
    Behind,
    /// The server is older than this build: no update offered.
    Ahead,
    /// Raised by `reportStateMismatch` (undecodable state).
    Unknown,
}

/// `checkProtocol(serverProtocol, ownProtocol, serverVersion?)` for a desktop build. `None` when
/// the protocols are equal or the server sent no number (an old server is treated as compatible).
pub fn version_flag(
    server_protocol: Option<u32>,
    own_protocol: u32,
    server_version: Option<&str>,
) -> Option<VersionFlag> {
    let s = server_protocol?;
    if s == own_protocol {
        return None;
    }
    let mut detail = format!("protocol: server {s}, this build {own_protocol}");
    if let Some(v) = server_version.filter(|v| !v.is_empty()) {
        detail.push_str(&format!(" · server {v}"));
    }
    Some(VersionFlag {
        detail,
        standing: if s > own_protocol {
            Standing::Behind
        } else {
            Standing::Ahead
        },
    })
}

/// `reportStateMismatch(what)`: standing `unknown`, detail `undecodable state: {what}`.
pub fn state_mismatch_flag(what: &str) -> VersionFlag {
    VersionFlag {
        detail: format!("undecodable state: {what}"),
        standing: Standing::Unknown,
    }
}

/// Token fuel gauge colours (SHAREDLOGIC-32).
pub mod fuel {
    use super::{
        MAX_CONTEXT_TOKENS, TOKEN_CRITICAL_THRESHOLD, TOKEN_DANGER_THRESHOLD, TOKEN_WARN_THRESHOLD,
    };

    /// `FUEL_COLOR_OK`.
    pub const COLOR_OK: &str = "#44cc44";
    /// `FUEL_COLOR_WARN`.
    pub const COLOR_WARN: &str = "#ffcc00";
    /// `FUEL_COLOR_DANGER`.
    pub const COLOR_DANGER: &str = "#ff8800";
    /// `FUEL_COLOR_CRITICAL`.
    pub const COLOR_CRITICAL: &str = "#ff2222";

    /// The gauge for a character: bar width in percent (0..=100) and its colour, or `None` when
    /// `inputTokens + outputTokens` is not above zero (no gauge is shown).
    pub fn gauge(input_tokens: u32, output_tokens: u32) -> Option<(f64, &'static str)> {
        let total = f64::from(input_tokens) + f64::from(output_tokens);
        if total <= 0.0 {
            return None;
        }
        let ratio = total / f64::from(MAX_CONTEXT_TOKENS);
        let color = if ratio >= TOKEN_CRITICAL_THRESHOLD {
            COLOR_CRITICAL
        } else if ratio >= TOKEN_DANGER_THRESHOLD {
            COLOR_DANGER
        } else if ratio >= TOKEN_WARN_THRESHOLD {
            COLOR_WARN
        } else {
            COLOR_OK
        };
        Some(((ratio * 100.0).min(100.0), color))
    }
}

/// `CANVAS_ERROR_TILE_COLOR` and the other string constants of `constants.ts`.
pub const CANVAS_ERROR_TILE_COLOR: &str = "#FF00FF";
/// `FUEL_COLOR_*` re-exported next to the thresholds for discoverability.
pub const FUEL_COLOR_OK: &str = fuel::COLOR_OK;
/// `FUEL_COLOR_WARN`.
pub const FUEL_COLOR_WARN: &str = fuel::COLOR_WARN;
/// `FUEL_COLOR_DANGER`.
pub const FUEL_COLOR_DANGER: &str = fuel::COLOR_DANGER;
/// `FUEL_COLOR_CRITICAL`.
pub const FUEL_COLOR_CRITICAL: &str = fuel::COLOR_CRITICAL;

macro_rules! num_consts {
    ($($n:ident : $t:ty = $v:expr;)*) => {
        $(
            #[doc = concat!("`", stringify!($n), "` from `shared/src/office/constants.ts`.")]
            pub const $n: $t = $v;
        )*
        /// Every numeric constant above with its TS name, for the fixture comparison.
        pub const NUMERIC_TABLE: &[(&str, f64)] = &[
            $((stringify!($n), $n as f64),)*
            ("TILE_SIZE", TILE_SIZE as f64),
            ("MAX_COLS", MAX_COLS as f64),
            ("MAX_ROWS", MAX_ROWS as f64),
        ];
    };
}

num_consts! {
    AUTO_ON_FACING_DEPTH: u32 = 3;
    AUTO_ON_SIDE_DEPTH: u32 = 2;
    BOOST_ACCEL_FACTOR: f64 = 2.2;
    BOOST_CARRY_SEC: f64 = 1.5;
    BOOST_SPEED_FACTOR: f64 = 1.45;
    BUBBLE_FADE_DURATION_SEC: f64 = 0.5;
    BUBBLE_SITTING_OFFSET_PX: u32 = 10;
    BUBBLE_VERTICAL_OFFSET_PX: u32 = 24;
    CHARACTER_BASELINE_HEIGHT: u32 = 32;
    CHARACTER_HIT_HALF_WIDTH: u32 = 8;
    CHARACTER_HIT_HEIGHT: u32 = 24;
    CHARACTER_SITTING_OFFSET_PX: u32 = 6;
    CHARACTER_Z_SORT_OFFSET: f64 = 0.5;
    COFFEE_BREAK_CHANCE: f64 = 0.12;
    COFFEE_COOLDOWN_MAX_SEC: u32 = 90;
    COFFEE_COOLDOWN_MIN_SEC: u32 = 30;
    COFFEE_FRAME_COUNT: u32 = 2;
    COFFEE_FRAME_DURATION_SEC: f64 = 0.5;
    COFFEE_STAND_MAX_SEC: u32 = 9;
    COFFEE_STAND_MIN_SEC: u32 = 4;
    DECAL_DEPTH: f64 = -99998.5;
    DEFAULT_COLS: u32 = 20;
    DEFAULT_ROWS: u32 = 11;
    DISMISS_BUBBLE_FAST_FADE_SEC: f64 = 0.3;
    DRIVER_SEAT_OFFSET_PX: u32 = 4;
    ICE_GRIP: f64 = 0.25;
    INACTIVE_SEAT_TIMER_MIN_SEC: u32 = 3;
    INACTIVE_SEAT_TIMER_RANGE_SEC: u32 = 2;
    ITEM_BOOST_SEC: f64 = 2.6;
    ITEM_OIL_SEC: u32 = 20;
    ITEM_SHIELD_SEC: u32 = 6;
    ITEM_SPIN_GRIP: f64 = 0.15;
    ITEM_SPIN_RAD_PER_SEC: u32 = 21;
    ITEM_SPIN_SEC: f64 = 1.5;
    KART_ACCEL_PX_PER_SEC2: u32 = 425;
    KART_BOARD_REACH_TILES: u32 = 5;
    KART_BRAKE_PX_PER_SEC2: u32 = 665;
    KART_BUMP_GAIN: f64 = 1.8;
    KART_BUMP_MIN_PX_PER_SEC: u32 = 25;
    KART_BUMP_TRANSFER: f64 = 0.7;
    KART_DRAG_PER_SEC: f64 = 0.35;
    KART_FALL_SEC: f64 = 1.2;
    KART_GRIP_PX_PER_SEC2: u32 = 1212;
    KART_LOST_MOVE_TILES: u32 = 3;
    KART_LOST_SEC: u32 = 5;
    KART_MAX_REVERSE_PX_PER_SEC: u32 = 55;
    KART_MAX_SPEED_PX_PER_SEC: u32 = 320;
    KART_PARK_REACH_TILES: u32 = 4;
    KART_POWER_GRIP_SHARE: f64 = 0.7;
    KART_RADIUS_PX: u32 = 13;
    KART_RECOVER_SEC: f64 = 1.1;
    KART_RESCUE_NOTICE_SEC: u32 = 2;
    KART_RESPAWN_REACH_TILES: u32 = 6;
    KART_SLIDE_ALIGN_PER_SEC: f64 = 1.6;
    KART_SLIDE_ANGLE_RAD: f64 = 0.2;
    KART_STEER_AT_REST: f64 = 0.35;
    KART_STEER_RAD_PER_SEC: f64 = 3.1;
    KART_STUCK_SEC: f64 = 0.8;
    KART_STUCK_SPEED_PX_PER_SEC: u32 = 14;
    KART_TURN_RADIUS_PX: u32 = 82;
    KART_WRONG_WAY_SEC: f64 = 1.1;
    MATRIX_EFFECT_DURATION_SEC: f64 = 0.7;
    MATRIX_FLICKER_FPS: u32 = 30;
    MATRIX_FLICKER_VISIBILITY_THRESHOLD: u32 = 205;
    MATRIX_RAIN_FLICKER_DIM: f64 = 0.72;
    MAX_CONTEXT_TOKENS: u32 = 200000;
    MAX_DELTA_TIME_SEC: f64 = 0.1;
    PALETTE_COUNT: u32 = 6;
    PET_AFTERMATH_DURATION_SEC: f64 = 1.2;
    PET_CATCH_RADIUS_TILES: u32 = 1;
    PET_CHASE_RANGE_TILES: u32 = 15;
    PET_DRINK_CHANCE: f64 = 0.15;
    PET_DRINK_FRAME_DURATION_SEC: f64 = 0.4;
    PET_DRINK_MAX_SEC: u32 = 10;
    PET_DRINK_MIN_SEC: u32 = 4;
    PET_EFFECT_DURATION_SEC: f64 = 0.3;
    PET_FLEE_RANGE_TILES: u32 = 7;
    PET_HUNTER_WIN_CHANCE: f64 = 0.6;
    PET_IDLE_FRAME_DURATION_SEC: f64 = 0.4;
    PET_LIFESPAN_SEC: u32 = 600;
    PET_REACTION_REPATH_SEC: f64 = 0.5;
    PET_SCUFFLE_COOLDOWN_SEC: u32 = 90;
    PET_SCUFFLE_DURATION_SEC: f64 = 1.5;
    PET_SHOO_RADIUS_TILES: u32 = 5;
    PET_SIT_CHANCE: f64 = 0.4;
    PET_SIT_MAX_SEC: u32 = 25;
    PET_SIT_MIN_SEC: u32 = 8;
    PET_TAIL_WAG_DURATION_SEC: f64 = 0.35;
    PET_TALK_CHANCE: f64 = 0.12;
    PET_TALK_FRAME_DURATION_SEC: f64 = 0.4;
    PET_TALK_MAX_SEC: u32 = 8;
    PET_TALK_MIN_SEC: u32 = 3;
    PET_TARGET_PATH_TRIES: u32 = 3;
    PET_WALK_FRAME_DURATION_SEC: f64 = 0.12;
    PET_WALK_SPEED_PX_PER_SEC: u32 = 40;
    PET_WANDER_PAUSE_MAX_SEC: u32 = 8;
    PET_WANDER_PAUSE_MIN_SEC: f64 = 1.5;
    PET_Z_SORT_OFFSET: f64 = 0.5;
    RACE_COUNTDOWN_MS: u32 = 3700;
    RACE_DEFAULT_BOTS: u32 = 6;
    RACE_DEFAULT_COUNTDOWN_SEC: u32 = 5;
    RACE_GRACE_MS: u32 = 45000;
    RACE_MAX_LAPS: u32 = 30;
    RACE_MAX_MS: u32 = 360000;
    RACE_MIN_LAPS: u32 = 1;
    RACE_RESULTS_MS: u32 = 9000;
    RACE_TICK_HZ: u32 = 60;
    ROUGH_GRIP: f64 = 0.45;
    ROUGH_SPEED: f64 = 0.62;
    SCUFFLE_FRAME_DURATION_SEC: f64 = 0.09;
    SEAT_REST_MAX_SEC: u32 = 240;
    SEAT_REST_MIN_SEC: u32 = 120;
    SPAWN_PROBE_TRIES: u32 = 8;
    SPAWN_SPREAD_TILES: u32 = 6;
    TOKEN_CRITICAL_THRESHOLD: f64 = 0.95;
    TOKEN_DANGER_THRESHOLD: f64 = 0.8;
    TOKEN_WARN_THRESHOLD: f64 = 0.6;
    TOOL_OVERLAY_VERTICAL_OFFSET: u32 = 32;
    TYPE_FRAME_DURATION_SEC: f64 = 0.3;
    WAITING_BUBBLE_DURATION_SEC: u32 = 2;
    WALK_FRAME_DURATION_SEC: f64 = 0.075;
    WALK_OVER_DEPTH: f64 = -99998.0;
    WALK_SPEED_PX_PER_SEC: u32 = 96;
    WANDER_MOVES_BEFORE_REST_MAX: u32 = 6;
    WANDER_MOVES_BEFORE_REST_MIN: u32 = 3;
    WANDER_PAUSE_MAX_SEC: u32 = 20;
    WANDER_PAUSE_MIN_SEC: u32 = 2;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_gate() {
        assert_eq!(check_protocol(30), ProtocolCheck::ServerOlder);
        assert_eq!(check_protocol(31), ProtocolCheck::Equal);
        assert_eq!(check_protocol(32), ProtocolCheck::ServerNewer);
    }

    #[test]
    fn version_chip_wording_and_standing() {
        let f = version_flag(Some(32), 31, Some("1.2.3")).unwrap();
        assert_eq!(
            f.detail,
            "protocol: server 32, this build 31 · server 1.2.3"
        );
        assert_eq!(f.standing, Standing::Behind);
        let f = version_flag(Some(30), 31, None).unwrap();
        assert_eq!(f.detail, "protocol: server 30, this build 31");
        assert_eq!(f.standing, Standing::Ahead);
        assert!(version_flag(Some(31), 31, None).is_none());
        assert!(version_flag(None, 31, None).is_none());
        assert_eq!(
            state_mismatch_flag("character.dir = 9").standing,
            Standing::Unknown
        );
    }

    #[test]
    fn fuel_gauge_thresholds() {
        assert_eq!(fuel::gauge(0, 0), None);
        assert_eq!(fuel::gauge(1000, 0).unwrap().1, FUEL_COLOR_OK);
        assert_eq!(fuel::gauge(120_000, 0).unwrap().1, FUEL_COLOR_WARN);
        assert_eq!(fuel::gauge(160_000, 0).unwrap().1, FUEL_COLOR_DANGER);
        assert_eq!(fuel::gauge(190_000, 0).unwrap().1, FUEL_COLOR_CRITICAL);
        assert_eq!(fuel::gauge(u32::MAX, u32::MAX).unwrap().0, 100.0);
    }
}
