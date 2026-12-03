//! The race HUD's model (`OfficeScene.raceModel`, scene.md §3.17) and what each block says
//! (`ui/raceHud.ts`, string for string). Pure functions: the ECS side assembles a [`RaceModel`]
//! from replicated state, [`content`] turns it into text, and the view only lays it out.

use pa_race::championship::points_for;
use pa_race::constants::{RACE_COUNTDOWN_CHOICES, RACE_MAX_LAPS, RACE_MIN_LAPS};
use pa_race::items::{KART_ITEMS, kart_item};
use pa_race::kart_spec::KART_SPECS;
use pa_race::race_state::{RACE_GREEN_MS, RACE_PHASES, RacePhase, race_clock};
use pa_race::racer_names::RACE_DIFFICULTIES;

/// `ControllerKind` values the HUD distinguishes.
pub const HUMAN: u8 = 1;
pub const RACER: u8 = 4;

/// `characterLabel`.
pub fn character_label(controller: u8, folder: &str, agent: &str) -> String {
    match controller {
        HUMAN => if folder.is_empty() { agent } else { folder }.to_owned(),
        RACER => folder.to_owned(),
        _ => {
            let owner = if folder.is_empty() { agent } else { folder };
            if owner.is_empty() {
                String::new()
            } else {
                format!("{owner}-Agent")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Driver {
    pub name: String,
    pub place: u32,
    pub lap: u32,
    pub finished_ms: u32,
    pub best_lap_ms: u32,
    /// Laps round the whole race.
    pub progress: f64,
    pub me: bool,
    pub bot: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Own {
    pub lap: u32,
    /// Fraction of the whole race (a stage's "done").
    pub progress: f64,
    pub place: u32,
    pub last_lap_ms: u32,
    pub best_lap_ms: u32,
    pub wrong_way: bool,
    pub item: u8,
    pub shield_sec: f64,
    pub rescued: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Setup {
    pub laps: u32,
    pub bots: u32,
    pub countdown_sec: u32,
    pub difficulty: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct RaceModel {
    pub phase: RacePhase,
    pub timer_ms: u32,
    pub laps: u32,
    pub sprint: bool,
    pub setup: Setup,
    pub grid_slots: u32,
    pub humans_in_karts: u32,
    pub here: bool,
    pub sound: bool,
    pub entries: u32,
    pub lit: u32,
    pub go: bool,
    pub final_lap: bool,
    pub record_lap_ms: u32,
    pub record_lap_by: String,
    pub record_race_ms: u32,
    pub record_race_by: String,
    pub kart_spec: String,
    pub gadgets: u8,
    pub own: Option<Own>,
    pub drivers: Vec<Driver>,
}

/// One kart as the model needs it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct KartIn {
    pub kart: pa_proto::Kart,
    /// The driver's label and controller, when the character is here.
    pub driver: Option<(String, u8)>,
}

/// `raceModel()`: None when there is no race, or nothing to show (idle, not driving, no grid).
pub fn model(
    race: &pa_proto::Race,
    karts: &[KartIn],
    my_id: Option<i32>,
    sound: bool,
    kart_spec: &str,
) -> Option<RaceModel> {
    let phase = RACE_PHASES.get(race.phase as usize).copied().unwrap_or_default();
    let mine = my_id.and_then(|id| karts.iter().find(|k| k.kart.driver_id == id && k.kart.driver_id != 0));
    if phase == RacePhase::Idle && mine.is_none() && race.grid_slots == 0 {
        return None;
    }
    let secs = ((race.timer_ms as f64 - RACE_GREEN_MS) / 1000.0).ceil();
    let countdown = phase == RacePhase::Countdown;
    let (lit, go) = if countdown {
        (
            if secs <= 0.0 {
                3
            } else {
                (3.0 - secs + 1.0).max(0.0) as u32
            },
            secs <= 0.0,
        )
    } else {
        (0, false)
    };
    Some(RaceModel {
        phase,
        timer_ms: race.timer_ms,
        laps: race.laps as u32,
        sprint: race.sprint,
        setup: Setup {
            laps: race.setup_laps as u32,
            bots: race.setup_bots as u32,
            countdown_sec: race.setup_countdown as u32,
            difficulty: RACE_DIFFICULTIES
                .get(race.setup_difficulty as usize)
                .map_or("medium", |d| d.as_str())
                .to_owned(),
        },
        grid_slots: race.grid_slots as u32,
        humans_in_karts: karts
            .iter()
            .filter(|k| k.kart.driver_id != 0 && k.driver.as_ref().is_none_or(|(_, c)| *c != RACER))
            .count() as u32,
        here: my_id.is_some(),
        sound,
        entries: race.entries as u32,
        lit,
        go,
        final_lap: race.final_lap,
        record_lap_ms: race.record_lap_ms,
        record_lap_by: race.record_lap_by.clone(),
        record_race_ms: race.record_race_ms,
        record_race_by: race.record_race_by.clone(),
        kart_spec: kart_spec.to_owned(),
        gadgets: race.setup_gadgets,
        own: mine.map(|k| Own {
            lap: k.kart.lap as u32,
            progress: k.kart.progress as f64 / 10_000.0,
            place: k.kart.place as u32,
            last_lap_ms: k.kart.last_lap_ms,
            best_lap_ms: k.kart.best_lap_ms,
            wrong_way: k.kart.wrong_way,
            item: k.kart.item,
            shield_sec: k.kart.shield_tenths as f64 / 10.0,
            rescued: k.kart.rescued,
        }),
        drivers: karts
            .iter()
            .filter(|k| k.kart.driver_id != 0)
            .map(|k| {
                let (name, ctl) = k.driver.clone().unwrap_or_default();
                Driver {
                    name: if name.is_empty() { "driver".into() } else { name },
                    place: k.kart.place as u32,
                    lap: k.kart.lap as u32,
                    finished_ms: k.kart.total_ms,
                    best_lap_ms: k.kart.best_lap_ms,
                    progress: k.kart.progress as f64 / 100.0,
                    me: Some(k.kart.driver_id) == my_id,
                    bot: ctl == RACER,
                }
            })
            .collect(),
    })
}

/// `[...drivers].sort((a, b) => (a.place || 99) - (b.place || 99))` — stable, like JS's sort.
pub fn order(mut d: Vec<Driver>) -> Vec<Driver> {
    d.sort_by_key(|x| if x.place == 0 { 99 } else { x.place });
    d
}

/// `raceClock`.
pub fn clock(ms: u32) -> String {
    race_clock(ms as f64)
}

/// The gap to the leader: the race time once finished, laps once lapped, else seconds.
pub fn gap(d: &Driver, leader: Option<&Driver>, is_leader: bool, record_lap_ms: u32) -> String {
    if d.finished_ms != 0 {
        return clock(d.finished_ms);
    }
    let Some(leader) = leader.filter(|_| !is_leader) else {
        return if d.me { "you".into() } else { String::new() };
    };
    let behind = leader.progress - d.progress;
    if behind >= 1.0 {
        let n = behind.floor() as i64;
        return format!("+{n} lap{}", if n > 1 { "s" } else { "" });
    }
    let lap_ms = [d.best_lap_ms, leader.best_lap_ms, record_lap_ms]
        .into_iter()
        .find(|v| *v != 0)
        .unwrap_or(0);
    if lap_ms == 0 {
        return String::new();
    }
    format!("+{:.1}s", behind * lap_ms as f64 / 1000.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Warn,
    Bad,
}

/// The item's glyph as the bundled fonts can draw it. `KART_ITEMS` keeps the TypeScript table's
/// characters verbatim (the golden test compares them), but the oil drum (U+1F6E2) is in none of
/// the fonts the client ships and would draw as an empty box, so it shows as a fuel pump.
pub fn drawable_glyph(g: &str) -> &str {
    if g == "\u{1f6e2}" { "\u{26fd}" } else { g }
}

/// The banner, first match wins.
pub fn banner(m: &RaceModel) -> Option<(String, Tone)> {
    let own = m.own.as_ref();
    let b = |t: &str, tone| Some((t.to_owned(), tone));
    if own.is_some_and(|o| o.rescued) {
        return b("\u{21bb} BACK ON TRACK", Tone::Warn);
    }
    if own.is_some_and(|o| o.wrong_way) {
        return b("\u{27f2} WRONG WAY", Tone::Bad);
    }
    match m.phase {
        RacePhase::Countdown if m.go => b("GO!", Tone::Warn),
        RacePhase::Countdown if m.sprint => b("Sprint", Tone::Plain),
        RacePhase::Countdown => Some((format!("{} laps", m.laps), Tone::Plain)),
        RacePhase::Racing if m.final_lap => b(
            if m.sprint {
                "\u{1f3c1} FINAL STRETCH"
            } else {
                "\u{1f3c1} FINAL LAP"
            },
            Tone::Warn,
        ),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub place: String,
    pub name: String,
    pub gap: String,
    pub me: bool,
    pub out: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hud {
    Practice {
        lap: String,
        clock: String,
        times: String,
        rec: String,
    },
    Race {
        pos: Option<(String, String)>,
        lap: String,
        clock: String,
        times: Option<String>,
        rec: Option<String>,
        rows: Vec<Row>,
    },
}

fn rec_line(prefix: &str, ms: u32, by: &str) -> String {
    if by.is_empty() {
        format!("{prefix}{}", clock(ms))
    } else {
        format!("{prefix}{} \u{b7} {by}", clock(ms))
    }
}

fn place_text(p: u32) -> String {
    if p == 0 { "\u{2013}".into() } else { p.to_string() }
}

pub fn hud(m: &RaceModel) -> Option<Hud> {
    if m.phase == RacePhase::Done || (m.phase == RacePhase::Idle && m.own.is_none()) {
        return None;
    }
    let own = m.own.as_ref();
    if let (RacePhase::Idle, Some(o)) = (m.phase, own) {
        return Some(Hud::Practice {
            lap: if m.sprint {
                "Practice".into()
            } else {
                format!("Practice \u{b7} lap {}", o.lap + 1)
            },
            clock: clock(o.last_lap_ms),
            times: format!("best {}", clock(o.best_lap_ms)),
            rec: if m.record_lap_ms != 0 {
                rec_line("record ", m.record_lap_ms, &m.record_lap_by)
            } else {
                "no record yet \u{2014} /race to set one".into()
            },
        });
    }
    let rows = order(m.drivers.clone());
    let leader = rows.first();
    let lap = match (own, m.sprint) {
        (Some(o), true) => format!(
            "Stage {}%",
            pa_race::js_round(o.progress.clamp(0.0, 1.0) * 100.0) as i64
        ),
        (Some(o), false) => format!("Lap {}/{}", (o.lap + 1).min(m.laps), m.laps),
        (None, true) => "Sprint".into(),
        (None, false) => format!("{} laps", m.laps),
    };
    Some(Hud::Race {
        pos: own.map(|o| (format!("P{}", place_text(o.place)), format!("/{}", m.entries))),
        lap,
        clock: clock(m.timer_ms),
        times: own.map(|o| format!("last {} \u{b7} best {}", clock(o.last_lap_ms), clock(o.best_lap_ms))),
        rec: (m.record_lap_ms != 0).then(|| rec_line("record ", m.record_lap_ms, &m.record_lap_by)),
        rows: rows
            .iter()
            .enumerate()
            .map(|(i, d)| Row {
                place: place_text(d.place),
                name: d.name.clone(),
                gap: gap(d, leader, i == 0, m.record_lap_ms),
                me: d.me,
                out: d.finished_ms != 0,
            })
            .collect(),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub glyph: String,
    pub name: String,
    pub armed: bool,
    pub shield: bool,
}

pub fn item(m: &RaceModel) -> Option<Item> {
    let own = m.own.as_ref()?;
    let holding = kart_item(own.item);
    let shield = own.shield_sec > 0.0;
    if holding.is_none() && !shield {
        return None;
    }
    Some(Item {
        glyph: if shield {
            "\u{1f6e1}".into()
        } else {
            holding.map_or(String::new(), |h| drawable_glyph(h.glyph).into())
        },
        name: if shield {
            format!("{}s", own.shield_sec.ceil() as i64)
        } else {
            holding.map_or(String::new(), |h| h.label.into())
        },
        armed: holding.is_some(),
        shield,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResultRow {
    pub place: String,
    pub name: String,
    pub time: String,
    pub best: String,
    pub points: String,
    pub me: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub title: String,
    pub rows: Vec<ResultRow>,
    pub foot: Option<String>,
}

pub fn board(m: &RaceModel) -> Option<Board> {
    if m.phase != RacePhase::Done {
        return None;
    }
    let foot = (m.record_lap_ms != 0).then(|| {
        let mut s = format!("Track record {}", clock(m.record_lap_ms));
        if !m.record_lap_by.is_empty() {
            s.push_str(&format!(" \u{2014} {}", m.record_lap_by));
        }
        if m.record_race_ms != 0 {
            s.push_str(&format!(" \u{b7} race {}", clock(m.record_race_ms)));
            if !m.record_race_by.is_empty() {
                s.push_str(&format!(" \u{2014} {}", m.record_race_by));
            }
        }
        s
    });
    Some(Board {
        title: format!("Result \u{2014} {} laps", m.laps),
        rows: order(m.drivers.clone())
            .iter()
            .map(|d| {
                let pts = if d.bot { 0 } else { points_for(d.place as i32) };
                ResultRow {
                    place: if d.place != 0 {
                        format!("{}.", d.place)
                    } else {
                        "\u{2014}".into()
                    },
                    name: d.name.clone(),
                    time: if d.finished_ms != 0 {
                        clock(d.finished_ms)
                    } else {
                        format!("lap {}", (d.lap + 1).min(m.laps))
                    },
                    best: clock(d.best_lap_ms),
                    points: if pts > 0 { format!("+{pts}") } else { String::new() },
                    me: d.me,
                }
            })
            .collect(),
        foot,
    })
}

/// What a setup button does — the TS's `data-act`.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Start,
    Stop,
    Sound,
    Laps(i32),
    Bots(i32),
    Difficulty(String),
    Countdown(u32),
    Gadget(u8),
    Kart(String),
}

/// The message an action sends: `(type, payload)`; `None` for the speaker, which is the
/// account's sound setting and never a race message (UI-90).
pub fn message(m: &RaceModel, act: &Act) -> Option<(&'static str, serde_json::Value)> {
    use serde_json::json;
    let s = &m.setup;
    Some(match act {
        Act::Start => ("raceStart", serde_json::Value::Null),
        Act::Stop => ("raceStop", serde_json::Value::Null),
        Act::Sound => return None,
        Act::Laps(d) => ("raceSetup", json!({ "laps": s.laps as i32 + d })),
        Act::Bots(d) => ("raceSetup", json!({ "bots": s.bots as i32 + d })),
        Act::Difficulty(d) => ("raceSetup", json!({ "difficulty": d })),
        Act::Countdown(c) => ("raceSetup", json!({ "countdownSec": c })),
        Act::Gadget(kind) => {
            let now: Vec<u8> = KART_ITEMS
                .iter()
                .map(|i| i.kind as u8)
                .filter(|k| m.gadgets & (1 << (k - 1)) != 0)
                .collect();
            let next: Vec<u8> = if now.contains(kind) {
                now.into_iter().filter(|k| k != kind).collect()
            } else {
                [now, vec![*kind]].concat()
            };
            ("raceSetup", json!({ "gadgets": next }))
        }
        Act::Kart(id) => ("setKartSpec", json!({ "spec": id })),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Btn {
    pub label: String,
    pub title: Option<String>,
    pub act: Act,
    pub on: bool,
    pub enabled: bool,
}

fn btn(label: &str, act: Act) -> Btn {
    Btn {
        label: label.into(),
        title: None,
        act,
        on: false,
        enabled: true,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Btn(Btn),
    Val(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SetupPanel {
    /// Labelled rows of cells; empty while a race runs.
    pub rows: Vec<(String, Vec<Cell>)>,
    /// `on the grid <n>/<slots>` and whether Start is possible (idle only).
    pub grid: Option<(u32, u32, bool)>,
    /// `race under way` + `Call it off` (running).
    pub running: bool,
    pub sound: bool,
}

/// The `keys` help rows.
pub const KEYS: [(&str, &str); 7] = [
    ("W / S", "throttle and brake \u{2014} S reverses once you have stopped"),
    ("A / D", "steer"),
    ("SPACE", "use what you are holding"),
    ("E", "get in or out of your kart"),
    ("double-click", "walk to your kart and get in"),
    ("C", "sit down (on foot)"),
    ("M", "mute the mic, while in a call"),
];

/// Whether the setup panel is due (`here && gridSlots > 0 && phase != done`).
pub fn setup_due(m: &RaceModel) -> bool {
    m.here && m.grid_slots > 0 && m.phase != RacePhase::Done
}

pub fn setup(m: &RaceModel) -> Option<SetupPanel> {
    if !setup_due(m) {
        return None;
    }
    if m.phase != RacePhase::Idle {
        return Some(SetupPanel {
            rows: Vec::new(),
            grid: None,
            running: true,
            sound: m.sound,
        });
    }
    let s = &m.setup;
    let humans = m.humans_in_karts;
    let mut rows = Vec::new();
    if m.sprint {
        rows.push(("distance".to_owned(), vec![Cell::Val("one run".into())]));
    } else {
        let mut dec = btn("\u{2212}", Act::Laps(-1));
        dec.enabled = (s.laps as f64) > RACE_MIN_LAPS;
        dec.title = Some("Fewer laps".into());
        let mut inc = btn("+", Act::Laps(1));
        inc.enabled = (s.laps as f64) < RACE_MAX_LAPS;
        inc.title = Some("More laps".into());
        rows.push((
            "laps".into(),
            vec![Cell::Btn(dec), Cell::Val(s.laps.to_string()), Cell::Btn(inc)],
        ));
    }
    let mut dec = btn("\u{2212}", Act::Bots(-1));
    dec.enabled = s.bots > 0;
    dec.title = Some("Fewer computer drivers".into());
    let mut inc = btn("+", Act::Bots(1));
    inc.enabled = humans + s.bots < m.grid_slots;
    inc.title = Some("More computer drivers".into());
    rows.push((
        "computer drivers".into(),
        vec![Cell::Btn(dec), Cell::Val(s.bots.to_string()), Cell::Btn(inc)],
    ));
    rows.push((
        "difficulty".into(),
        ["easy", "medium", "hard"]
            .iter()
            .map(|d| {
                let mut b = btn(d, Act::Difficulty((*d).into()));
                b.on = *d == s.difficulty;
                Cell::Btn(b)
            })
            .collect(),
    ));
    rows.push((
        "lights".into(),
        RACE_COUNTDOWN_CHOICES
            .iter()
            .map(|c| {
                let c = *c as u32;
                let mut b = btn(&format!("{c}s"), Act::Countdown(c));
                b.on = c == s.countdown_sec;
                Cell::Btn(b)
            })
            .collect(),
    ));
    rows.push((
        "gadgets".into(),
        KART_ITEMS
            .iter()
            .map(|i| {
                let k = i.kind as u8;
                let mut b = btn(drawable_glyph(i.glyph), Act::Gadget(k));
                b.on = m.gadgets & (1 << (k - 1)) != 0;
                b.title = Some(i.label.into());
                Cell::Btn(b)
            })
            .collect(),
    ));
    rows.push((
        "your kart".into(),
        KART_SPECS
            .iter()
            .map(|k| {
                let mut b = btn(k.label, Act::Kart(k.id.into()));
                b.on = k.id == m.kart_spec;
                Cell::Btn(b)
            })
            .collect(),
    ));
    Some(SetupPanel {
        rows,
        grid: Some((m.grid_slots.min(humans + s.bots), m.grid_slots, humans > 0)),
        running: false,
        sound: m.sound,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(name: &str, place: u32, progress: f64, best: u32) -> Driver {
        Driver {
            name: name.into(),
            place,
            progress,
            best_lap_ms: best,
            ..Default::default()
        }
    }

    #[test]
    fn clock_formats_like_race_clock() {
        assert_eq!(clock(0), "\u{2014}");
        assert_eq!(clock(61_234), "1:01.23");
        assert_eq!(clock(59_999), "0:59.99");
    }

    #[test]
    fn standings_order_puts_unplaced_last_and_is_stable() {
        let o = order(vec![
            d("c", 0, 0.0, 0),
            d("a", 2, 0.0, 0),
            d("x", 0, 0.0, 0),
            d("b", 1, 0.0, 0),
        ]);
        let names: Vec<_> = o.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["b", "a", "c", "x"]);
    }

    #[test]
    fn gap_rules() {
        let leader = d("L", 1, 3.0, 40_000);
        let mut me = d("me", 2, 2.5, 0);
        me.me = true;
        assert_eq!(
            gap(&me, Some(&leader), false, 0),
            "+20.0s",
            "falls back to the leader's best lap"
        );
        assert_eq!(gap(&d("x", 3, 1.5, 0), Some(&leader), false, 0), "+1 lap");
        assert_eq!(gap(&d("x", 3, 0.5, 0), Some(&leader), false, 0), "+2 laps");
        assert_eq!(gap(&me, Some(&leader), true, 0), "you");
        assert_eq!(gap(&d("y", 3, 2.5, 0), Some(&d("L", 1, 3.0, 0)), false, 0), "");
        let mut fin = d("f", 1, 3.0, 0);
        fin.finished_ms = 90_000;
        assert_eq!(gap(&fin, None, true, 0), "1:30.00");
    }

    fn race() -> pa_proto::Race {
        pa_proto::Race {
            laps: 3,
            grid_slots: 6,
            setup_laps: 3,
            setup_bots: 1,
            setup_countdown: 5,
            setup_difficulty: 1,
            setup_gadgets: 0b011,
            ..Default::default()
        }
    }

    #[test]
    fn model_lamps_and_visibility() {
        let mut r = race();
        r.grid_slots = 0;
        assert!(
            model(&r, &[], Some(1), true, "balanced").is_none(),
            "idle, not driving, no grid"
        );
        r.phase = 1;
        r.timer_ms = 3700;
        let m = model(&r, &[], Some(1), true, "balanced").unwrap();
        assert_eq!((m.lit, m.go), (1, false));
        r.timer_ms = 700;
        let m = model(&r, &[], Some(1), true, "balanced").unwrap();
        assert_eq!((m.lit, m.go), (3, true));
        assert_eq!(banner(&m), Some(("GO!".into(), Tone::Warn)));
    }

    #[test]
    fn humans_bots_and_own_kart() {
        let karts = vec![
            KartIn {
                kart: pa_proto::Kart {
                    driver_id: 7,
                    place: 2,
                    progress: 150,
                    ..Default::default()
                },
                driver: Some(("Ada".into(), HUMAN)),
            },
            KartIn {
                kart: pa_proto::Kart {
                    driver_id: 9,
                    place: 1,
                    ..Default::default()
                },
                driver: Some(("Bot".into(), RACER)),
            },
            KartIn {
                kart: pa_proto::Kart {
                    driver_id: 11,
                    ..Default::default()
                },
                driver: None,
            },
            KartIn {
                kart: pa_proto::Kart::default(),
                driver: None,
            },
        ];
        let m = model(&race(), &karts, Some(7), false, "balanced").unwrap();
        assert_eq!(
            m.humans_in_karts, 2,
            "a driver whose character has not arrived counts as human"
        );
        assert_eq!(m.drivers.len(), 3);
        assert_eq!(m.drivers[2].name, "driver");
        let own = m.own.as_ref().unwrap();
        assert!((own.progress - 0.015).abs() < 1e-9);
        assert!((m.drivers[0].progress - 1.5).abs() < 1e-9);
        let p = setup(&m).unwrap();
        assert_eq!(p.grid, Some((3, 6, true)));
        assert!(matches!(&p.rows[0].1[0], Cell::Btn(b) if b.enabled));
    }

    #[test]
    fn gadget_toggle_sends_the_full_list() {
        let m = model(&race(), &[], Some(1), true, "balanced").unwrap();
        assert_eq!(
            message(&m, &Act::Gadget(1)).unwrap().1,
            serde_json::json!({ "gadgets": [2] })
        );
        assert_eq!(
            message(&m, &Act::Gadget(3)).unwrap().1,
            serde_json::json!({ "gadgets": [1, 2, 3] })
        );
        assert!(message(&m, &Act::Sound).is_none());
        assert_eq!(message(&m, &Act::Laps(1)).unwrap().1, serde_json::json!({ "laps": 4 }));
    }

    #[test]
    fn labels() {
        assert_eq!(character_label(HUMAN, "", "ada"), "ada");
        assert_eq!(character_label(2, "ada", ""), "ada-Agent");
        assert_eq!(character_label(2, "", ""), "");
        assert_eq!(character_label(RACER, "Rita", "x"), "Rita");
    }

    #[test]
    fn result_board_points_skip_bots() {
        let mut m = model(&race(), &[], Some(1), true, "balanced").unwrap();
        m.phase = RacePhase::Done;
        let mut b = d("Bot", 1, 3.0, 0);
        b.bot = true;
        b.finished_ms = 60_000;
        let mut ada = d("Ada", 2, 2.0, 0);
        ada.lap = 5;
        m.drivers = vec![b, ada];
        let board = board(&m).unwrap();
        assert_eq!(board.rows[0].points, "");
        assert_eq!(board.rows[1].points, "+18");
        assert_eq!(board.rows[1].time, "lap 3", "capped at the race's laps");
    }
}
