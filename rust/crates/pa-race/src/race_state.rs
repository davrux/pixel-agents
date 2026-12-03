//! `race/raceState.ts`: a race, as opposed to a track — the bounded episode somebody starts on a
//! track: lights, laps, places, records, and the results board. Pure data plus functions; the room
//! turns its notices into chat lines and banners.

use crate::constants::{RACE_COUNTDOWN_MS, RACE_GRACE_MS, RACE_MAX_MS, RACE_RESULTS_MS};
use crate::items::KartItem;
use crate::racer_names::RaceDifficulty;
use crate::track::RaceTrack;

/// `RacePhase`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RacePhase {
    #[default]
    Idle,
    Countdown,
    Racing,
    Done,
}

impl RacePhase {
    pub fn as_str(self) -> &'static str {
        match self {
            RacePhase::Idle => "idle",
            RacePhase::Countdown => "countdown",
            RacePhase::Racing => "racing",
            RacePhase::Done => "done",
        }
    }

    pub fn parse(s: &str) -> Option<RacePhase> {
        RACE_PHASES.iter().copied().find(|p| p.as_str() == s)
    }

    /// The index in `RACE_PHASES` — what `RaceSync.phase` carries.
    pub fn index(self) -> u8 {
        self as u8
    }
}

/// `RACE_PHASES`: the wire order. Never reorder or remove; appending is safe.
pub const RACE_PHASES: [RacePhase; 4] = [
    RacePhase::Idle,
    RacePhase::Countdown,
    RacePhase::Racing,
    RacePhase::Done,
];

/// `RaceNoticeKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RaceNoticeKind {
    Lap,
    FinalLap,
    Finished,
    LapRecord,
    RaceRecord,
    Won,
}

impl RaceNoticeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RaceNoticeKind::Lap => "lap",
            RaceNoticeKind::FinalLap => "finalLap",
            RaceNoticeKind::Finished => "finished",
            RaceNoticeKind::LapRecord => "lapRecord",
            RaceNoticeKind::RaceRecord => "raceRecord",
            RaceNoticeKind::Won => "won",
        }
    }

    pub fn parse(s: &str) -> Option<RaceNoticeKind> {
        use RaceNoticeKind::*;
        [Lap, FinalLap, Finished, LapRecord, RaceRecord, Won]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

/// `RaceNotice`: what a race announces as it happens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaceNotice {
    pub kind: RaceNoticeKind,
    /// Who it is about — a kart id (0 for the final-lap flag).
    pub kart_id: i32,
    /// A time in ms where the notice carries one, else 0.
    pub ms: f64,
    /// 1-based place for `finished`/`won`/`raceRecord`, else 0.
    pub place: i32,
}

/// `RaceEntry`: one kart's race.
#[derive(Clone, Debug, PartialEq)]
pub struct RaceEntry {
    pub kart_id: i32,
    /// A person is driving it. The race ends when the PEOPLE are home.
    pub human: bool,
    /// 1-based finishing (or live) position, 0 while unranked.
    pub place: i32,
    /// Total race time when it finished, in ms; None while running.
    pub finished_ms: Option<f64>,
    /// Milliseconds into the race when the current lap began.
    pub lap_start_ms: f64,
    pub last_lap_ms: f64,
    /// 0 until a lap has been completed.
    pub best_lap_ms: f64,
}

/// `RaceSetup`: what a race is set to before it starts — outlives any one race.
#[derive(Clone, Debug, PartialEq)]
pub struct RaceSetup {
    pub laps: u32,
    /// How many computer drivers join. 0 is legal.
    pub bots: u32,
    pub countdown_sec: f64,
    pub difficulty: RaceDifficulty,
    /// Which gadgets this race can hand out; empty means none and no boxes either.
    pub gadgets: Vec<KartItem>,
}

/// `Race`: one that is HAPPENING (or idle between them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Race {
    pub phase: RacePhase,
    /// Counts DOWN in `countdown` and `done`, UP in `racing`.
    pub timer_ms: f64,
    /// Taken from the track (or the setup) when it starts.
    pub laps: u32,
    pub sprint: bool,
    /// The karts in this race, in the order they entered (the TypeScript Map's order).
    pub entries: Vec<RaceEntry>,
    /// How many have finished — the next finisher's place.
    pub finished: i32,
    /// Latched chequered-flag moment.
    pub final_lap: bool,
    /// The track's standing records when this race started.
    pub record_lap_ms: f64,
    pub record_race_ms: f64,
    /// When the winner came home, in race ms; 0 until then.
    pub won_at_ms: f64,
    /// Drained by the room each tick.
    pub notices: Vec<RaceNotice>,
}

impl Race {
    /// `race.entries.get(kartId)`.
    pub fn entry(&self, kart_id: i32) -> Option<&RaceEntry> {
        self.entries.iter().find(|e| e.kart_id == kart_id)
    }

    pub fn entry_mut(&mut self, kart_id: i32) -> Option<&mut RaceEntry> {
        self.entries.iter_mut().find(|e| e.kart_id == kart_id)
    }

    /// `race.entries.has(kartId)`.
    pub fn has_entry(&self, kart_id: i32) -> bool {
        self.entry(kart_id).is_some()
    }
}

/// `createRace`.
pub fn create_race() -> Race {
    Race::default()
}

/// `takeNotices`: what the race has announced since the last call.
pub fn take_notices(race: &mut Race) -> Vec<RaceNotice> {
    std::mem::take(&mut race.notices)
}

/// `racing`: is this kart in the running race?
pub fn racing(race: &Race, kart_id: i32) -> bool {
    race.phase == RacePhase::Racing && race.has_entry(kart_id)
}

/// One entrant handed to `start_race`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entrant {
    pub kart_id: i32,
    pub human: bool,
}

/// The standing records handed to `start_race` (`{ lapMs, raceMs }`, 0 = none).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RaceRecords {
    pub lap_ms: f64,
    pub race_ms: f64,
}

/// What this particular race was set to (`opts`); None means the map / the constant decides.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StartOpts {
    pub laps: Option<f64>,
    pub countdown_ms: Option<f64>,
}

/// `startRace`: start the lights. False if a race is under way or nobody is in a kart.
pub fn start_race(
    race: &mut Race,
    track: &RaceTrack,
    entrants: &[Entrant],
    records: RaceRecords,
    opts: StartOpts,
) -> bool {
    if race.phase != RacePhase::Idle && race.phase != RacePhase::Done {
        return false;
    }
    if entrants.is_empty() {
        return false;
    }
    race.phase = RacePhase::Countdown;
    race.timer_ms = opts.countdown_ms.unwrap_or(RACE_COUNTDOWN_MS);
    // A stage is one run whatever anybody set.
    race.laps = if track.sprint {
        1
    } else {
        opts.laps.unwrap_or(f64::from(track.laps)).floor().max(1.0) as u32
    };
    race.sprint = track.sprint;
    race.finished = 0;
    race.final_lap = false;
    race.won_at_ms = 0.0;
    race.notices.clear();
    race.record_lap_ms = records.lap_ms;
    race.record_race_ms = records.race_ms;
    race.entries.clear();
    for e in entrants {
        let entry = RaceEntry {
            kart_id: e.kart_id,
            human: e.human,
            place: 0,
            finished_ms: None,
            lap_start_ms: 0.0,
            last_lap_ms: 0.0,
            best_lap_ms: 0.0,
        };
        // A Map keyed by kart id: a repeated id overwrites in place.
        match race.entries.iter_mut().find(|x| x.kart_id == e.kart_id) {
            Some(slot) => *slot = entry,
            None => race.entries.push(entry),
        }
    }
    true
}

/// `stopRace`: abandon a running race and hand the track back. Safe in any phase.
pub fn stop_race(race: &mut Race) {
    race.phase = RacePhase::Idle;
    race.timer_ms = 0.0;
    race.entries.clear();
    race.finished = 0;
}

/// `RACE_GREEN_MS`: how long the green light stays up before the countdown ends.
pub const RACE_GREEN_MS: f64 = 700.0;

/// `lights`: how many lamps are lit (0-3) and whether the last one is GREEN.
pub fn lights(race: &Race) -> (u8, bool) {
    if race.phase == RacePhase::Countdown {
        let secs = ((race.timer_ms - RACE_GREEN_MS) / 1000.0).ceil();
        if secs <= 0.0 {
            return (3, true);
        }
        return ((3.0 - secs + 1.0).max(0.0) as u8, false);
    }
    (0, false)
}

/// What `tick_race` reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RaceTick {
    pub started: bool,
    pub ended: bool,
}

/// `tickRace`: advance the clock.
pub fn tick_race(race: &mut Race, dt_ms: f64) -> RaceTick {
    match race.phase {
        RacePhase::Countdown => {
            race.timer_ms -= dt_ms;
            if race.timer_ms <= 0.0 {
                race.phase = RacePhase::Racing;
                race.timer_ms = 0.0;
                return RaceTick {
                    started: true,
                    ended: false,
                };
            }
        }
        RacePhase::Racing => {
            race.timer_ms += dt_ms;
            // Over when the PEOPLE are home (everyone, if nobody human is in it), when the grace
            // after the winner has run out, or at the cap.
            let any_human = race.entries.iter().any(|e| e.human);
            let all_home = race
                .entries
                .iter()
                .filter(|e| !any_human || e.human)
                .all(|e| e.finished_ms.is_some());
            let grace_up = race.won_at_ms > 0.0 && race.timer_ms - race.won_at_ms >= RACE_GRACE_MS;
            if all_home || grace_up || race.timer_ms >= RACE_MAX_MS {
                race.phase = RacePhase::Done;
                race.timer_ms = RACE_RESULTS_MS;
                return RaceTick {
                    started: false,
                    ended: true,
                };
            }
        }
        RacePhase::Done => {
            race.timer_ms -= dt_ms;
            if race.timer_ms <= 0.0 {
                stop_race(race);
            }
        }
        RacePhase::Idle => {}
    }
    RaceTick::default()
}

/// `completeLap`: a kart crossed the line; `lap` is its count AFTER the crossing. True if that
/// finished its race.
pub fn complete_lap(race: &mut Race, kart_id: i32, lap: i32) -> bool {
    if race.phase != RacePhase::Racing {
        return false;
    }
    let timer = race.timer_ms;
    let Some(entry) = race.entries.iter_mut().find(|e| e.kart_id == kart_id) else {
        return false;
    };
    if entry.finished_ms.is_some() {
        return false;
    }
    let lap_ms = timer - entry.lap_start_ms;
    entry.last_lap_ms = lap_ms;
    if entry.best_lap_ms == 0.0 || lap_ms < entry.best_lap_ms {
        entry.best_lap_ms = lap_ms;
    }
    entry.lap_start_ms = timer;
    // Against the record as it STOOD, raised as we go.
    if race.record_lap_ms == 0.0 || lap_ms < race.record_lap_ms {
        race.record_lap_ms = lap_ms;
        race.notices.push(RaceNotice {
            kind: RaceNoticeKind::LapRecord,
            kart_id,
            ms: lap_ms,
            place: 0,
        });
    } else {
        race.notices.push(RaceNotice {
            kind: RaceNoticeKind::Lap,
            kart_id,
            ms: lap_ms,
            place: 0,
        });
    }
    if lap < race.laps as i32 {
        return false;
    }
    race.finished += 1;
    let place = race.finished;
    let entry = race
        .entries
        .iter_mut()
        .find(|e| e.kart_id == kart_id)
        .expect("entry checked above");
    entry.place = place;
    entry.finished_ms = Some(timer);
    let kind = if place == 1 {
        RaceNoticeKind::Won
    } else {
        RaceNoticeKind::Finished
    };
    race.notices.push(RaceNotice {
        kind,
        kart_id,
        ms: timer,
        place,
    });
    if place == 1 {
        race.won_at_ms = timer;
    }
    if place == 1 && (race.record_race_ms == 0.0 || timer < race.record_race_ms) {
        race.record_race_ms = timer;
        race.notices.push(RaceNotice {
            kind: RaceNoticeKind::RaceRecord,
            kart_id,
            ms: timer,
            place: 1,
        });
    }
    true
}

/// `FINAL_LAP_AT`: how far round their last lap the leader has to be for the flag to come out.
pub const FINAL_LAP_AT: f64 = 0.95;

/// `markFinalLap`: the chequered flag — latched once true. On a one-lap circuit it is out from the
/// start; a stage shows it near the line.
pub fn mark_final_lap(race: &mut Race, leader_lap: i32, fraction: f64) {
    if race.final_lap || race.phase != RacePhase::Racing {
        return;
    }
    let laps = race.laps as i32;
    if leader_lap >= laps - 1 && ((laps == 1 && !race.sprint) || fraction >= FINAL_LAP_AT) {
        race.final_lap = true;
        race.notices.push(RaceNotice {
            kind: RaceNoticeKind::FinalLap,
            kart_id: 0,
            ms: 0.0,
            place: 0,
        });
    }
}

/// `retireKart`: take a kart out of the running race (its driver left); places earned stand.
pub fn retire_kart(race: &mut Race, kart_id: i32) {
    if let Some(i) = race.entries.iter().position(|e| e.kart_id == kart_id)
        && race.entries[i].finished_ms.is_none()
    {
        race.entries.remove(i);
    }
}

/// `standings`: live positions for everyone not yet home, ordered by `progress` (descending,
/// stable); finishers keep the place they earned.
pub fn standings(race: &mut Race, progress: impl Fn(i32) -> f64) {
    let mut running: Vec<(usize, f64)> = race
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.finished_ms.is_none())
        .map(|(i, e)| (i, progress(e.kart_id)))
        .collect();
    // `progress(b) - progress(a)` as JavaScript's comparator: a NaN difference counts as equal.
    running.sort_by(|a, b| (b.1 - a.1).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal));
    let base = race.finished;
    for (place, (i, _)) in running.into_iter().enumerate() {
        race.entries[i].place = base + place as i32 + 1;
    }
}

/// `raceClock`: m:ss.cc, or a dash for "no time".
pub fn race_clock(ms: f64) -> String {
    if ms.is_nan() || ms <= 0.0 {
        return "—".to_owned();
    }
    let total = crate::js_round(ms) as i64;
    let m = total / 60000;
    let s = (total % 60000) / 1000;
    let cs = (total % 1000) / 10;
    format!("{m}:{s:02}.{cs:02}")
}
