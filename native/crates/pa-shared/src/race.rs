//! Race data tables and the HUD derivations (SHAREDLOGIC-34, -35). TS: `office/race/*`,
//! `OfficeScene.ts:1400-1445`, `raceHud.ts`.
//!
//! Wire orders are APPEND-ONLY. The server owns the physics; the client only displays the labels
//! and derives the numbers below from synced state.

use std::sync::LazyLock;

use crate::consts::RACE_GREEN_MS;
use crate::js;

// ------------------------------------------------------------------------------------ kart specs

/// One `KART_SPECS` row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KartSpec {
    /// `balanced`, `sprinter`, `gripper`; the id sent as `setKartSpec {spec}`.
    pub id: &'static str,
    /// Label in the picker.
    pub label: &'static str,
    /// `maxSpeed` px/s.
    pub max_speed: f64,
    /// `accel` px/s².
    pub accel: f64,
    /// `brake` px/s².
    pub brake: f64,
    /// `grip` px/s².
    pub grip: f64,
    /// `turnRadius` px.
    pub turn_radius: f64,
}

/// `KART_SPECS` in picker order; the first is `DEFAULT_KART_SPEC`.
pub const KART_SPECS: [KartSpec; 3] = [
    KartSpec {
        id: "balanced",
        label: "Balanced",
        max_speed: 320.0,
        accel: 425.0,
        brake: 665.0,
        grip: 1212.0,
        turn_radius: 82.0,
    },
    KartSpec {
        id: "sprinter",
        label: "Sprinter",
        max_speed: 249.0,
        accel: 325.0,
        brake: 665.0,
        grip: 520.0,
        turn_radius: 98.0,
    },
    KartSpec {
        id: "gripper",
        label: "Gripper",
        max_speed: 184.0,
        accel: 260.0,
        brake: 665.0,
        grip: 700.0,
        turn_radius: 68.0,
    },
];

/// `KART_SPECS`.
pub fn kart_specs() -> &'static [KartSpec] {
    &KART_SPECS
}

/// `kartSpec(id)`: an unknown id is `balanced`.
pub fn kart_spec(id: &str) -> &'static KartSpec {
    KART_SPECS
        .iter()
        .find(|k| k.id == id)
        .unwrap_or(&KART_SPECS[0])
}

// ----------------------------------------------------------------------------------- vehicle art

/// One `VEHICLE_ART` row: a 40x32 sheet at `GET /art/vehicle/{id}` (rows are layers, art points
/// EAST and is rotated by the heading).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VehicleArt {
    /// Sheet id, registered as `"veh:" + id`.
    pub id: &'static str,
    /// Frame width.
    pub w: u32,
    /// Frame height.
    pub h: u32,
}

/// `VEHICLE_ART`, indexed by the wire value of `KartSync.art`.
pub const VEHICLE_ART: [VehicleArt; 8] = [
    VehicleArt {
        id: "car-red",
        w: 40,
        h: 32,
    },
    VehicleArt {
        id: "car-blue",
        w: 40,
        h: 32,
    },
    VehicleArt {
        id: "car-yellow",
        w: 40,
        h: 32,
    },
    VehicleArt {
        id: "car-green",
        w: 40,
        h: 32,
    },
    VehicleArt {
        id: "car-orange",
        w: 40,
        h: 32,
    },
    VehicleArt {
        id: "car-violet",
        w: 40,
        h: 32,
    },
    VehicleArt {
        id: "car-cyan",
        w: 40,
        h: 32,
    },
    VehicleArt {
        id: "car-pink",
        w: 40,
        h: 32,
    },
];

/// `vehicleArt(i)`: `VEHICLE_ART[i] ?? VEHICLE_ART[0]`, so a negative, fractional, NaN or
/// out-of-range index is the first one.
pub fn vehicle_art(i: f64) -> &'static VehicleArt {
    if i.fract() == 0.0 && i >= 0.0 && (i as usize) < VEHICLE_ART.len() {
        &VEHICLE_ART[i as usize]
    } else {
        &VEHICLE_ART[0]
    }
}

// ---------------------------------------------------------------------------------------- helmets

/// One helmet: `"{shell}-{pattern}"`, shell-major order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelmetStyle {
    /// `cherry-plain` ...
    pub id: String,
    /// `Cherry plain`, `Cherry twin stripe`.
    pub label: String,
    /// Shell colour `#rrggbb`.
    pub shell: &'static str,
    /// Trim colour `#rrggbb`.
    pub trim: &'static str,
    /// `plain`, `stripe`, `twin`, `halves`, `spots`.
    pub pattern: &'static str,
}

/// `DEFAULT_HELMET`: the empty id means "derive the colours from the driver's own sheet".
pub const DEFAULT_HELMET: &str = "";

const SHELLS: [(&str, &str, &str, &str); 12] = [
    ("cherry", "Cherry", "#c51a1b", "#f1efec"),
    ("midnight", "Midnight", "#26386f", "#e7da00"),
    ("sun", "Sun", "#e7da00", "#141312"),
    ("moss", "Moss", "#5aa348", "#f1efec"),
    ("amber", "Amber", "#d47a1e", "#141312"),
    ("plum", "Plum", "#8a4cc0", "#f1efec"),
    ("lagoon", "Lagoon", "#2fb3c0", "#141312"),
    ("blossom", "Blossom", "#d6629e", "#f1efec"),
    ("chalk", "Chalk", "#f1efec", "#c51a1b"),
    ("soot", "Soot", "#242220", "#e7da00"),
    ("rust", "Rust", "#7c2634", "#d47a1e"),
    ("mint", "Mint", "#7fbf6a", "#26386f"),
];
const PATTERNS: [(&str, &str); 5] = [
    ("plain", "plain"),
    ("stripe", "stripe"),
    ("twin", "twin stripe"),
    ("halves", "halves"),
    ("spots", "spots"),
];

static HELMETS: LazyLock<Vec<HelmetStyle>> = LazyLock::new(|| {
    let mut v = Vec::with_capacity(60);
    for (sid, slabel, shell, trim) in SHELLS {
        for (pid, plabel) in PATTERNS {
            v.push(HelmetStyle {
                id: format!("{sid}-{pid}"),
                label: format!("{slabel} {plabel}"),
                shell,
                trim,
                pattern: pid,
            });
        }
    }
    v
});

/// `HELMETS`: 12 shells x 5 patterns = 60, shell-major. The picker shows the default
/// ("from my sheet", id `""`) first.
pub fn helmets() -> &'static [HelmetStyle] {
    &HELMETS
}

/// `helmetStyle(id)`: `None` for the empty or an unknown id, meaning "derive from the sheet".
pub fn helmet_style(id: &str) -> Option<&'static HelmetStyle> {
    HELMETS.iter().find(|h| h.id == id)
}

/// `isHelmetId(v)`: the empty default or one of the 60 ids.
pub fn is_helmet_id(v: &str) -> bool {
    v.is_empty() || helmet_style(v).is_some()
}

// ------------------------------------------------------------------------------------------ items

/// `KART_ITEMS` row: kind, label and glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KartItemInfo {
    /// `KartItem` value (1 boost, 2 shield, 3 oil; 0 is none).
    pub kind: u32,
    /// Label.
    pub label: &'static str,
    /// Glyph shown in the HUD.
    pub glyph: &'static str,
}

/// `KART_ITEMS`.
pub const KART_ITEMS: [KartItemInfo; 3] = [
    KartItemInfo {
        kind: 1,
        label: "Boost",
        glyph: "\u{23E9}",
    },
    KartItemInfo {
        kind: 2,
        label: "Shield",
        glyph: "\u{1F6E1}",
    },
    KartItemInfo {
        kind: 3,
        label: "Oil",
        glyph: "\u{1F6E2}",
    },
];

/// `kartItem(kind)`: the row, or `None` for 0 and anything unknown.
pub fn kart_item(kind: f64) -> Option<&'static KartItemInfo> {
    KART_ITEMS.iter().find(|k| f64::from(k.kind) == kind)
}

/// Gadget bitmask (`race.setupGadgets`): bit `kind - 1` is set when that item is allowed.
pub fn gadget_allowed(mask: u32, kind: u32) -> bool {
    (1..=3).contains(&kind) && mask & (1 << (kind - 1)) != 0
}

/// A toggle of one gadget: the FULL list of allowed kinds after the change, which is what
/// `raceSetup {gadgets}` carries.
pub fn toggled_gadgets(mask: u32, kind: u32) -> Vec<u32> {
    let next = if (1..=3).contains(&kind) {
        mask ^ (1 << (kind - 1))
    } else {
        mask
    };
    (1..=3).filter(|&k| next & (1 << (k - 1)) != 0).collect()
}

// -------------------------------------------------------------------------------- points & phases

/// `POINTS` (`championship.ts`).
pub const POINTS: [u32; 10] = [25, 18, 15, 12, 10, 8, 6, 4, 2, 1];

/// `pointsFor(place)`: 0 for `place < 1`, for a non-integer place and for places past 10.
pub fn points_for(place: f64) -> u32 {
    if place < 1.0 || place.fract() != 0.0 || !place.is_finite() {
        return 0;
    }
    POINTS.get(place as usize - 1).copied().unwrap_or(0)
}

/// `RacePhase` (`RACE_PHASES = [idle, countdown, racing, done]`, the synced index).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RacePhase {
    /// No race.
    #[default]
    Idle,
    /// Lights.
    Countdown,
    /// Racing.
    Racing,
    /// Results.
    Done,
}

impl RacePhase {
    /// The wire string.
    pub fn as_str(self) -> &'static str {
        match self {
            RacePhase::Idle => "idle",
            RacePhase::Countdown => "countdown",
            RacePhase::Racing => "racing",
            RacePhase::Done => "done",
        }
    }

    /// `racePhaseOf(i)`: `RACE_PHASES[i] ?? "idle"`; anything outside 0..=3, fractional or NaN
    /// is idle.
    pub fn of(i: f64) -> RacePhase {
        if i.fract() != 0.0 || !(0.0..4.0).contains(&i) {
            return RacePhase::Idle;
        }
        match i as u8 {
            1 => RacePhase::Countdown,
            2 => RacePhase::Racing,
            3 => RacePhase::Done,
            _ => RacePhase::Idle,
        }
    }
}

/// `RACE_DIFFICULTIES` (the wire index of `setupDifficulty`).
pub const RACE_DIFFICULTIES: [&str; 3] = ["easy", "medium", "hard"];

/// `RACE_DIFFICULTIES[(setupDifficulty ?? 1)] ?? "medium"`.
pub fn difficulty_name(index: Option<u32>) -> &'static str {
    RACE_DIFFICULTIES
        .get(index.unwrap_or(1) as usize)
        .copied()
        .unwrap_or("medium")
}

// ------------------------------------------------------------------------------------- the clock

/// `raceClock(ms)`: the HUD's `m:ss.hh`; `"—"` (U+2014) for a missing, zero, negative or NaN
/// time. Minutes are unbounded and not padded. `1.5` is `0:00.00`.
pub fn race_clock(ms: f64) -> String {
    if !js::num_truthy(ms) || ms <= 0.0 {
        return "\u{2014}".to_owned();
    }
    let total = js::math_round(ms);
    let m = (total / 60_000.0).floor();
    let s = ((total % 60_000.0) / 1000.0).floor();
    let cs = ((total % 1000.0) / 10.0).floor();
    format!(
        "{}:{}.{}",
        js::number_to_string(m),
        js::pad2(s),
        js::pad2(cs)
    )
}

/// Start-light state from the synced phase and timer (`OfficeScene.ts:1436`): `secs =
/// ceil((timerMs - 700)/1000)` on the same clock the server releases the cars on; during the
/// countdown `lit` is 3 once `secs <= 0` else `max(0, 3 - secs + 1)`, and `go` is `secs <= 0`.
pub fn lights(phase: RacePhase, timer_ms: f64) -> (u32, bool) {
    if phase != RacePhase::Countdown {
        return (0, false);
    }
    let secs = ((timer_ms - f64::from(RACE_GREEN_MS)) / 1000.0).ceil();
    if secs <= 0.0 {
        (3, true)
    } else {
        ((3.0 - secs + 1.0).max(0.0) as u32, false)
    }
}

/// Sprint "Stage %": the REAL percentage `round(clamp(laps, 0, 1) * 100)` from the wire progress
/// (hundredths of a lap). DEV-25: the TS divides by 100 twice and shows ~0 %.
pub fn stage_percent(progress: u16) -> f64 {
    let laps = f64::from(progress) / 100.0;
    js::math_round(laps.clamp(0.0, 1.0) * 100.0)
}

// ------------------------------------------------------------------------------------ HUD model

/// A synced kart, reduced to what the HUD reads.
#[derive(Debug, Clone, PartialEq)]
pub struct HudKart {
    /// `driverId` (0 means nobody drives it).
    pub driver_id: u32,
    /// The driver's label, if the character is synced.
    pub label: String,
    /// Place (0 before the first order).
    pub place: u32,
    /// Current lap.
    pub lap: u32,
    /// `totalMs`: finished time, 0 while racing.
    pub total_ms: u32,
    /// `bestLapMs`.
    pub best_lap_ms: u32,
    /// Wire progress in hundredths of a lap.
    pub progress: u32,
    /// Controller of the driver's character: `Some(true)` for a bot (`RACER`), `Some(false)` for
    /// a human, `None` while that character is not synced yet (counts as human).
    pub driver_is_bot: Option<bool>,
}

/// One row of the standings.
#[derive(Debug, Clone, PartialEq)]
pub struct HudDriver {
    /// Label, or `driver`.
    pub name: String,
    /// Place.
    pub place: u32,
    /// Lap.
    pub lap: u32,
    /// Finished time in ms (0 while racing).
    pub finished_ms: u32,
    /// Best lap in ms.
    pub best_lap_ms: u32,
    /// Progress in LAPS (wire / 100, divided once).
    pub progress: f64,
    /// The viewer's own row.
    pub me: bool,
    /// A computer driver.
    pub bot: bool,
}

/// Whether there is a HUD at all: no model when there is no race, or the phase is idle and the
/// viewer has no kart and no grid slots are set up.
pub fn hud_visible(
    race_present: bool,
    phase: RacePhase,
    has_my_kart: bool,
    grid_slots: u32,
) -> bool {
    race_present && !(phase == RacePhase::Idle && !has_my_kart && grid_slots == 0)
}

/// `drivers`: the karts with a driver, mapped to rows.
pub fn drivers(karts: &[HudKart], my_player_id: u32) -> Vec<HudDriver> {
    karts
        .iter()
        .filter(|k| k.driver_id != 0)
        .map(|k| HudDriver {
            name: if k.label.is_empty() {
                "driver".to_owned()
            } else {
                k.label.clone()
            },
            place: k.place,
            lap: k.lap,
            finished_ms: k.total_ms,
            best_lap_ms: k.best_lap_ms,
            progress: f64::from(k.progress) / 100.0,
            me: k.driver_id == my_player_id,
            bot: k.driver_is_bot == Some(true),
        })
        .collect()
}

/// `order`: drivers stably sorted by `place || 99` ascending; element 0 is the leader.
pub fn order(mut rows: Vec<HudDriver>) -> Vec<HudDriver> {
    rows.sort_by_key(|d| if d.place == 0 { 99 } else { d.place });
    rows
}

/// `humansInKarts`: karts with a driver whose character is not a bot (an unsynced driver counts
/// as human).
pub fn humans_in_karts(karts: &[HudKart]) -> usize {
    karts
        .iter()
        .filter(|k| k.driver_id != 0 && k.driver_is_bot != Some(true))
        .count()
}

/// The standings' gap column for `d`, given the leader (`order[0]`; `None` with no drivers) and
/// the track's `recordLapMs`. `d_is_leader` says whether `d` IS that row.
pub fn gap(
    d: &HudDriver,
    leader: Option<&HudDriver>,
    d_is_leader: bool,
    record_lap_ms: u32,
) -> String {
    if d.finished_ms != 0 {
        return race_clock(f64::from(d.finished_ms));
    }
    let Some(leader) = leader.filter(|_| !d_is_leader) else {
        return if d.me {
            "you".to_owned()
        } else {
            String::new()
        };
    };
    let behind = leader.progress - d.progress;
    if behind >= 1.0 {
        let n = behind.floor();
        return format!(
            "+{} lap{}",
            js::number_to_string(n),
            if n > 1.0 { "s" } else { "" }
        );
    }
    let lap_ms = [d.best_lap_ms, leader.best_lap_ms, record_lap_ms]
        .into_iter()
        .find(|&m| m != 0);
    match lap_ms {
        None => String::new(),
        Some(ms) => format!("+{}s", js::to_fixed(behind * f64::from(ms) / 1000.0, 1)),
    }
}

/// The `+points` shown for a row: a human only, and nothing when it is zero.
pub fn points_label(d: &HudDriver) -> Option<String> {
    let p = if d.bot {
        0
    } else {
        points_for(f64::from(d.place))
    };
    (p > 0).then(|| format!("+{p}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, place: u32, progress: f64, best: u32, me: bool) -> HudDriver {
        HudDriver {
            name: name.into(),
            place,
            lap: 1,
            finished_ms: 0,
            best_lap_ms: best,
            progress,
            me,
            bot: false,
        }
    }

    #[test]
    fn clock_vectors() {
        let want = [
            "\u{2014}", "\u{2014}", "0:59.99", "1:00.00", "1:01.23", "59:59.99", "0:00.00",
            "\u{2014}",
        ];
        let got: Vec<String> = [
            0.0,
            -1.0,
            59999.0,
            60000.0,
            61234.0,
            3_599_999.0,
            1.5,
            f64::NAN,
        ]
        .map(race_clock)
        .into();
        assert_eq!(got, want);
        assert_eq!(race_clock(f64::INFINITY), "Infinity:NaN.NaN");
        assert_eq!(race_clock(1_000_000_000.0), "16666:40.00");
    }

    #[test]
    fn points_and_phases() {
        assert_eq!(
            [-1.0, 0.0, 1.0, 2.0, 10.0, 11.0, 1.5].map(points_for),
            [0, 0, 25, 18, 1, 0, 0]
        );
        assert_eq!(points_for(f64::NAN), 0);
        assert_eq!(RacePhase::of(2.0), RacePhase::Racing);
        assert_eq!(RacePhase::of(4.0), RacePhase::Idle);
        assert_eq!(RacePhase::of(1.5), RacePhase::Idle);
        assert_eq!(RacePhase::of(f64::NAN), RacePhase::Idle);
        assert_eq!(difficulty_name(None), "medium");
        assert_eq!(difficulty_name(Some(9)), "medium");
    }

    #[test]
    fn start_lights() {
        // timer = RACE_GREEN_MS + 3000 -> secs 3 -> lit 1; the lamps fill as the timer falls.
        assert_eq!(lights(RacePhase::Countdown, 3700.0), (1, false));
        assert_eq!(lights(RacePhase::Countdown, 2700.0), (2, false));
        assert_eq!(lights(RacePhase::Countdown, 1700.0), (3, false));
        assert_eq!(lights(RacePhase::Countdown, 700.0), (3, true));
        assert_eq!(lights(RacePhase::Countdown, -500.0), (3, true));
        assert_eq!(lights(RacePhase::Racing, 0.0), (0, false));
    }

    #[test]
    fn gap_column() {
        let leader = row("a", 1, 2.5, 30_000, false);
        let b = row("b", 2, 2.0, 0, true);
        assert_eq!(gap(&leader, Some(&leader), true, 0), "");
        let mine_lead = row("me", 1, 1.0, 0, true);
        assert_eq!(gap(&mine_lead, Some(&mine_lead), true, 0), "you");
        assert_eq!(gap(&b, Some(&leader), false, 0), "+15.0s");
        let lapped = row("c", 3, 0.4, 0, false);
        assert_eq!(gap(&lapped, Some(&leader), false, 0), "+2 laps");
        let one = row("d", 3, 1.5, 0, false);
        assert_eq!(gap(&one, Some(&leader), false, 0), "+1 lap");
        let nolap = row("e", 3, 2.4, 0, false);
        assert_eq!(gap(&nolap, Some(&row("l", 1, 2.5, 0, false)), false, 0), "");
        assert_eq!(
            gap(&nolap, Some(&row("l", 1, 2.5, 0, false)), false, 40_000),
            "+4.0s"
        );
        let mut done = row("f", 2, 3.0, 0, false);
        done.finished_ms = 61_234;
        assert_eq!(gap(&done, Some(&leader), false, 0), "1:01.23");
    }

    #[test]
    fn standings_order_is_stable_and_place_zero_sorts_last() {
        let rows = vec![
            row("z", 0, 0.0, 0, false),
            row("a", 2, 0.0, 0, false),
            row("b", 2, 0.0, 0, false),
            row("c", 1, 0.0, 0, false),
        ];
        let names: Vec<_> = order(rows).into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["c", "a", "b", "z"]);
    }

    #[test]
    fn hud_model_rules() {
        assert!(!hud_visible(false, RacePhase::Racing, true, 3));
        assert!(!hud_visible(true, RacePhase::Idle, false, 0));
        assert!(hud_visible(true, RacePhase::Idle, true, 0));
        assert!(hud_visible(true, RacePhase::Idle, false, 4));
        let karts = vec![
            HudKart {
                driver_id: 1,
                label: String::new(),
                place: 1,
                lap: 1,
                total_ms: 0,
                best_lap_ms: 0,
                progress: 150,
                driver_is_bot: Some(true),
            },
            HudKart {
                driver_id: 2,
                label: "Eve".into(),
                place: 2,
                lap: 1,
                total_ms: 0,
                best_lap_ms: 0,
                progress: 50,
                driver_is_bot: None,
            },
            HudKart {
                driver_id: 0,
                label: String::new(),
                place: 0,
                lap: 0,
                total_ms: 0,
                best_lap_ms: 0,
                progress: 0,
                driver_is_bot: None,
            },
        ];
        assert_eq!(humans_in_karts(&karts), 1);
        let d = drivers(&karts, 2);
        assert_eq!(
            (d[0].name.as_str(), d[0].bot, d[0].progress),
            ("driver", true, 1.5)
        );
        assert!(d[1].me);
        assert_eq!(points_label(&d[0]), None);
        assert_eq!(points_label(&d[1]).as_deref(), Some("+18"));
    }

    #[test]
    fn sprint_stage_percentage_is_real() {
        assert_eq!(
            [0, 50, 100, 150, 4000].map(stage_percent),
            [0.0, 50.0, 100.0, 100.0, 100.0]
        );
    }

    #[test]
    fn gadgets_and_tables() {
        assert!(gadget_allowed(0b101, 1) && !gadget_allowed(0b101, 2) && gadget_allowed(0b101, 3));
        assert_eq!(toggled_gadgets(0b101, 2), vec![1, 2, 3]);
        assert_eq!(toggled_gadgets(0b101, 1), vec![3]);
        assert_eq!(helmets().len(), 60);
        assert_eq!(helmets()[2].label, "Cherry twin stripe");
        assert_eq!(helmets()[5].id, "midnight-plain");
        assert!(is_helmet_id("") && !is_helmet_id("cherry") && !is_helmet_id("cherry-plain "));
        assert!(helmet_style("").is_none());
        assert_eq!(vehicle_art(-1.0).id, "car-red");
        assert_eq!(vehicle_art(1.5).id, "car-red");
        assert_eq!(vehicle_art(7.0).id, "car-pink");
        assert_eq!(vehicle_art(8.0).id, "car-red");
        assert_eq!(kart_spec("zzz").id, "balanced");
        assert!(kart_item(0.0).is_none() && kart_item(2.0).is_some());
    }
}
