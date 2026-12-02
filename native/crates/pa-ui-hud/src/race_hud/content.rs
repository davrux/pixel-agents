//! What each block of the race HUD says. Every string is the TypeScript's (`raceHud.ts`), built from
//! shared logic (`pa_shared::race`: the clock, the gap, the points, the items and kart specs).

use pa_scene::{RaceAction, RaceModel};
use pa_shared::consts::{RACE_COUNTDOWN_CHOICES, RACE_MAX_LAPS, RACE_MIN_LAPS};
use pa_shared::js;
use pa_shared::race::{
    HudDriver, KART_ITEMS, KART_SPECS, RacePhase, gap, kart_item, order, points_label, race_clock,
};

/// How loud a banner is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerTone {
    /// Plain white.
    Plain,
    /// `warn` (`#e7da00`).
    Warn,
    /// `bad` (`#e2585a`).
    Bad,
}

/// The one banner line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    /// Text.
    pub text: String,
    /// Tone.
    pub tone: BannerTone,
}

/// The three lamps (countdown only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lights {
    /// Lamps lit red, 0..=3.
    pub lit: u32,
    /// All green.
    pub go: bool,
}

/// One standings row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandingsRow {
    /// Place or `–`.
    pub place: String,
    /// Driver label.
    pub name: String,
    /// The gap column.
    pub gap: String,
    /// The viewer's own row.
    pub me: bool,
    /// Finished (dimmed).
    pub out: bool,
}

/// The panel on the right: practice, or a race's standings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HudBlock {
    /// No race: your own lap, your times and the record to chase.
    Practice {
        /// `Practice` or `Practice · lap <n>`.
        lap: String,
        /// The last lap's clock.
        clock: String,
        /// `best <t>`.
        times: String,
        /// `record <t>[ · <by>]` or `no record yet — /race to set one`.
        rec: String,
    },
    /// A race.
    Race {
        /// `P<place>` and `/<entries>` when the viewer is in the race.
        pos: Option<(String, String)>,
        /// Lap line.
        lap: String,
        /// The race clock.
        clock: String,
        /// `last <t> · best <t>` (the viewer only).
        times: Option<String>,
        /// The record line (empty when there is no record).
        rec: Option<String>,
        /// The field, ordered.
        rows: Vec<StandingsRow>,
    },
}

/// The item slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemSlot {
    /// The glyph.
    pub glyph: String,
    /// The name, or the seconds of shield left.
    pub name: String,
    /// Shows the `SPACE` hint (an item is held).
    pub key: bool,
    /// An item is held.
    pub armed: bool,
    /// A shield is up (blue border).
    pub shield: bool,
}

/// One result row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultRow {
    /// `<place>.` or `—`.
    pub place: String,
    /// Driver.
    pub name: String,
    /// Race time, or `lap <n>` while unfinished.
    pub time: String,
    /// Best lap.
    pub best: String,
    /// `+<n>` for a human who scored.
    pub points: Option<String>,
    /// The viewer.
    pub me: bool,
}

/// The result board (phase `done`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultBoard {
    /// `Result — <laps> laps`.
    pub title: String,
    /// Rows by place.
    pub rows: Vec<ResultRow>,
    /// The track-record footer.
    pub foot: Option<String>,
}

/// How a setup button is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnClass {
    /// `.pa-race-setup button`.
    Plain,
    /// `.go` (the Start button).
    Go,
    /// `.go.stop` (calling it off).
    Stop,
    /// `.lid` (the speaker).
    Lid,
}

/// One setup button.
#[derive(Debug, Clone, PartialEq)]
pub struct Btn {
    /// What it is labelled.
    pub label: String,
    /// Its tooltip (`title`), when it has one.
    pub title: Option<String>,
    /// What it does.
    pub act: RaceAction,
    /// `data-act`, the TS's own name for the action (the fixtures key on it).
    pub data_act: String,
    /// `class="on"`.
    pub on: bool,
    /// Drawing class.
    pub class: BtnClass,
    /// Not disabled.
    pub enabled: bool,
}

/// A cell of a setup row.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// A button.
    Btn(Btn),
    /// A value (`.val`).
    Val(String),
}

/// One labelled column of the setup panel.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    /// Label over a row of cells.
    Row {
        /// The dim label.
        label: String,
        /// Cells.
        cells: Vec<Cell>,
    },
    /// `on the grid <n>/<slots>`, the Start button and its hint.
    Go {
        /// Drivers on the grid.
        drivers: u32,
        /// Starting slots.
        slots: u32,
        /// The Start button.
        start: Btn,
        /// `get in a kart (E)` while nobody is in one.
        hint: bool,
    },
}

/// The `keys` help rows.
pub const KEYS: [(&str, &str); 7] = [
    (
        "W / S",
        "throttle and brake \u{2014} S reverses once you have stopped",
    ),
    ("A / D", "steer"),
    ("SPACE", "use what you are holding"),
    ("E", "get in or out of your kart"),
    ("double-click", "walk to your kart and get in"),
    ("C", "sit down (on foot)"),
    ("M", "mute the mic, while in a call"),
];

/// The setup panel.
#[derive(Debug, Clone, PartialEq)]
pub struct SetupPanel {
    /// The columns, in order.
    pub fields: Vec<Field>,
    /// The sound column (always last before the keys).
    pub sound: Btn,
    /// Idle: show the folded key help.
    pub keys: bool,
}

/// Everything the HUD shows for one model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RaceHudContent {
    /// Lamps.
    pub lights: Option<Lights>,
    /// Banner.
    pub banner: Option<Banner>,
    /// Standings / practice.
    pub hud: Option<HudBlock>,
    /// Item slot.
    pub item: Option<ItemSlot>,
    /// Results.
    pub board: Option<ResultBoard>,
    /// Setup.
    pub setup: Option<SetupPanel>,
}

fn rec_line(prefix: &str, ms: u32, by: &str) -> String {
    if by.is_empty() {
        format!("{prefix}{}", race_clock(f64::from(ms)))
    } else {
        format!("{prefix}{} \u{b7} {by}", race_clock(f64::from(ms)))
    }
}

fn place_text(p: u32) -> String {
    if p == 0 {
        "\u{2013}".to_owned()
    } else {
        p.to_string()
    }
}

/// The banner, first match wins: `↻ BACK ON TRACK`, a wrong way, the countdown, the final lap.
pub fn banner(m: &RaceModel) -> Option<Banner> {
    let own = m.own.as_ref();
    let b = |text: &str, tone| {
        Some(Banner {
            text: text.to_owned(),
            tone,
        })
    };
    if own.is_some_and(|o| o.rescued) {
        b("\u{21bb} BACK ON TRACK", BannerTone::Warn)
    } else if m.phase == RacePhase::Idle {
        if own.is_some_and(|o| o.wrong_way) {
            b("\u{27f2} WRONG WAY", BannerTone::Bad)
        } else {
            None
        }
    } else if own.is_some_and(|o| o.wrong_way) {
        b("\u{27f2} WRONG WAY", BannerTone::Bad)
    } else if m.phase == RacePhase::Countdown {
        if m.go {
            b("GO!", BannerTone::Warn)
        } else if m.sprint {
            b("Sprint", BannerTone::Plain)
        } else {
            Some(Banner {
                text: format!("{} laps", m.laps),
                tone: BannerTone::Plain,
            })
        }
    } else if m.phase == RacePhase::Racing && m.final_lap {
        b(
            if m.sprint {
                "\u{1f3c1} FINAL STRETCH"
            } else {
                "\u{1f3c1} FINAL LAP"
            },
            BannerTone::Warn,
        )
    } else {
        None
    }
}

fn hud_block(m: &RaceModel) -> Option<HudBlock> {
    if m.phase == RacePhase::Done || (m.phase == RacePhase::Idle && m.own.is_none()) {
        return None;
    }
    let own = m.own.as_ref();
    if let (RacePhase::Idle, Some(o)) = (m.phase, own) {
        return Some(HudBlock::Practice {
            lap: if m.sprint {
                "Practice".to_owned()
            } else {
                format!("Practice \u{b7} lap {}", o.lap + 1)
            },
            clock: race_clock(f64::from(o.last_lap_ms)),
            times: format!("best {}", race_clock(f64::from(o.best_lap_ms))),
            rec: if m.record_lap_ms != 0 {
                rec_line("record ", m.record_lap_ms, &m.record_lap_by)
            } else {
                "no record yet \u{2014} /race to set one".to_owned()
            },
        });
    }
    let rows = order(m.drivers.clone());
    let leader = rows.first().cloned();
    let lap = match (own, m.sprint) {
        (Some(o), true) => format!(
            "Stage {}%",
            js::number_to_string(js::math_round(o.progress.clamp(0.0, 1.0) * 100.0))
        ),
        (Some(o), false) => format!("Lap {}/{}", (o.lap + 1).min(m.laps), m.laps),
        (None, true) => "Sprint".to_owned(),
        (None, false) => format!("{} laps", m.laps),
    };
    Some(HudBlock::Race {
        pos: own.map(|o| {
            (
                format!("P{}", place_text(o.place)),
                format!("/{}", m.entries),
            )
        }),
        lap,
        clock: race_clock(f64::from(m.timer_ms)),
        times: own.map(|o| {
            format!(
                "last {} \u{b7} best {}",
                race_clock(f64::from(o.last_lap_ms)),
                race_clock(f64::from(o.best_lap_ms))
            )
        }),
        rec: (m.record_lap_ms != 0).then(|| rec_line("record ", m.record_lap_ms, &m.record_lap_by)),
        rows: rows
            .iter()
            .enumerate()
            .map(|(i, d)| StandingsRow {
                place: place_text(d.place),
                name: d.name.clone(),
                gap: gap(d, leader.as_ref(), i == 0, m.record_lap_ms),
                me: d.me,
                out: d.finished_ms != 0,
            })
            .collect(),
    })
}

fn item_slot(m: &RaceModel) -> Option<ItemSlot> {
    let own = m.own.as_ref()?;
    let holding = kart_item(f64::from(own.item));
    let shield = own.shield_sec > 0.0;
    if holding.is_none() && !shield {
        return None;
    }
    Some(ItemSlot {
        glyph: if shield {
            "\u{1f6e1}".to_owned()
        } else {
            holding.map(|h| h.glyph.to_owned()).unwrap_or_default()
        },
        // The shield wins the slot while it runs: what it is worth is how long is left.
        name: if shield {
            format!("{}s", js::number_to_string(own.shield_sec.ceil()))
        } else {
            holding.map(|h| h.label.to_owned()).unwrap_or_default()
        },
        key: holding.is_some(),
        armed: holding.is_some(),
        shield,
    })
}

fn result_board(m: &RaceModel) -> Option<ResultBoard> {
    if m.phase != RacePhase::Done {
        return None;
    }
    let rows: Vec<HudDriver> = order(m.drivers.clone());
    let foot = (m.record_lap_ms != 0).then(|| {
        let mut s = format!("Track record {}", race_clock(f64::from(m.record_lap_ms)));
        if !m.record_lap_by.is_empty() {
            s.push_str(&format!(" \u{2014} {}", m.record_lap_by));
        }
        if m.record_race_ms != 0 {
            s.push_str(&format!(
                " \u{b7} race {}",
                race_clock(f64::from(m.record_race_ms))
            ));
            if !m.record_race_by.is_empty() {
                s.push_str(&format!(" \u{2014} {}", m.record_race_by));
            }
        }
        s
    });
    Some(ResultBoard {
        title: format!("Result \u{2014} {} laps", m.laps),
        rows: rows
            .iter()
            .map(|d| ResultRow {
                place: if d.place != 0 {
                    format!("{}.", d.place)
                } else {
                    "\u{2014}".to_owned()
                },
                name: d.name.clone(),
                time: if d.finished_ms != 0 {
                    race_clock(f64::from(d.finished_ms))
                } else {
                    format!("lap {}", (d.lap + 1).min(m.laps))
                },
                best: race_clock(f64::from(d.best_lap_ms)),
                points: points_label(d),
                me: d.me,
            })
            .collect(),
        foot,
    })
}

impl Btn {
    /// What a screen reader calls the button: its tooltip, or for the bare `−` / `+` of a stepper
    /// what it changes.
    pub fn name(&self) -> String {
        if let Some(t) = &self.title {
            return t.clone();
        }
        match self.data_act.as_str() {
            "laps-" => "Fewer laps".to_owned(),
            "laps+" => "More laps".to_owned(),
            "bots-" => "Fewer computer drivers".to_owned(),
            "bots+" => "More computer drivers".to_owned(),
            _ => self.label.clone(),
        }
    }
}

fn btn(label: &str, data_act: &str, act: RaceAction) -> Btn {
    Btn {
        label: label.to_owned(),
        title: None,
        act,
        data_act: data_act.to_owned(),
        on: false,
        class: BtnClass::Plain,
        enabled: true,
    }
}

fn sound_button(m: &RaceModel) -> Btn {
    Btn {
        label: if m.sound { "\u{1f50a}" } else { "\u{1f507}" }.to_owned(),
        title: Some(
            if m.sound {
                "Sound effects on"
            } else {
                "Sound effects off"
            }
            .to_owned(),
        ),
        act: RaceAction::Sound,
        data_act: "sound".to_owned(),
        on: m.sound,
        class: BtnClass::Lid,
        enabled: true,
    }
}

fn stepper(label: &str, value: String, dec: Btn, inc: Btn) -> Field {
    Field::Row {
        label: label.to_owned(),
        cells: vec![Cell::Btn(dec), Cell::Val(value), Cell::Btn(inc)],
    }
}

fn setup_panel(m: &RaceModel) -> Option<SetupPanel> {
    if !m.here || m.grid_slots == 0 || m.phase == RacePhase::Done {
        return None;
    }
    let sound = sound_button(m);
    if m.phase != RacePhase::Idle {
        // While one is running the panel is one button: the way out.
        let mut stop = btn("Call it off", "stop", RaceAction::Stop);
        stop.class = BtnClass::Stop;
        return Some(SetupPanel {
            fields: vec![Field::Row {
                label: "race under way".to_owned(),
                cells: vec![Cell::Btn(stop)],
            }],
            sound,
            keys: false,
        });
    }
    let s = &m.setup;
    let humans = m.humans_in_karts as u32;
    let drivers = m.grid_slots.min(humans + s.bots);
    let mut fields = Vec::new();
    fields.push(if m.sprint {
        // A stage has no lap count to set: it says what the race IS.
        Field::Row {
            label: "distance".to_owned(),
            cells: vec![Cell::Val("one run".to_owned())],
        }
    } else {
        let mut dec = btn("\u{2212}", "laps-", RaceAction::Laps(-1));
        dec.enabled = s.laps > RACE_MIN_LAPS;
        let mut inc = btn("+", "laps+", RaceAction::Laps(1));
        inc.enabled = s.laps < RACE_MAX_LAPS;
        stepper("laps", s.laps.to_string(), dec, inc)
    });
    let mut dec = btn("\u{2212}", "bots-", RaceAction::Bots(-1));
    dec.enabled = s.bots > 0;
    let mut inc = btn("+", "bots+", RaceAction::Bots(1));
    inc.enabled = humans + s.bots < m.grid_slots;
    fields.push(stepper("computer drivers", s.bots.to_string(), dec, inc));
    fields.push(Field::Row {
        label: "difficulty".to_owned(),
        cells: ["easy", "medium", "hard"]
            .iter()
            .map(|d| {
                let mut b = btn(
                    d,
                    &format!("diff:{d}"),
                    RaceAction::Difficulty((*d).to_owned()),
                );
                b.on = *d == s.difficulty;
                Cell::Btn(b)
            })
            .collect(),
    });
    fields.push(Field::Row {
        label: "lights".to_owned(),
        cells: RACE_COUNTDOWN_CHOICES
            .iter()
            .map(|c| {
                let mut b = btn(
                    &format!("{c}s"),
                    &format!("count:{c}"),
                    RaceAction::Countdown(*c),
                );
                b.on = *c == s.countdown_sec;
                Cell::Btn(b)
            })
            .collect(),
    });
    fields.push(Field::Row {
        label: "gadgets".to_owned(),
        cells: KART_ITEMS
            .iter()
            .map(|i| {
                let mut b = btn(
                    i.glyph,
                    &format!("gadget:{}", i.kind),
                    RaceAction::Gadget(i.kind),
                );
                b.on = m.gadgets & (1 << (i.kind - 1)) != 0;
                b.title = Some(i.label.to_owned());
                Cell::Btn(b)
            })
            .collect(),
    });
    fields.push(Field::Row {
        label: "your kart".to_owned(),
        cells: KART_SPECS
            .iter()
            .map(|k| {
                let mut b = btn(
                    k.label,
                    &format!("kart:{}", k.id),
                    RaceAction::Kart(k.id.to_owned()),
                );
                b.on = k.id == m.kart_spec;
                Cell::Btn(b)
            })
            .collect(),
    });
    let ready = humans > 0;
    let mut start = btn("Start", "start", RaceAction::Start);
    start.class = BtnClass::Go;
    start.enabled = ready;
    fields.push(Field::Go {
        drivers,
        slots: m.grid_slots,
        start,
        hint: !ready,
    });
    Some(SetupPanel {
        fields,
        sound,
        keys: true,
    })
}

/// Everything the HUD shows for `m`.
pub fn content(m: &RaceModel) -> RaceHudContent {
    RaceHudContent {
        lights: (m.phase == RacePhase::Countdown).then_some(Lights {
            lit: m.lit,
            go: m.go,
        }),
        banner: banner(m),
        hud: hud_block(m),
        item: item_slot(m),
        board: result_board(m),
        setup: setup_panel(m),
    }
}

// ----------------------------------------------------------------------------------- flat tokens

fn btn_token(b: &Btn) -> String {
    let class = match (b.class, b.on) {
        (BtnClass::Plain, false) => "",
        (BtnClass::Plain, true) => "on",
        (BtnClass::Go, _) => "go",
        (BtnClass::Stop, _) => "go stop",
        (BtnClass::Lid, false) => "lid ",
        (BtnClass::Lid, true) => "lid on",
    };
    format!(
        "btn|{}|{}|{}|{}|{}",
        b.data_act,
        class.trim(),
        u8::from(!b.enabled),
        b.title.as_deref().unwrap_or(""),
        b.label
    )
}

impl HudBlock {
    /// The text of the block in document order, empty strings left out.
    pub fn tokens(&self) -> Vec<String> {
        let mut v = Vec::new();
        match self {
            HudBlock::Practice {
                lap,
                clock,
                times,
                rec,
            } => {
                v.extend([lap.clone(), clock.clone(), times.clone(), rec.clone()]);
            }
            HudBlock::Race {
                pos,
                lap,
                clock,
                times,
                rec,
                rows,
            } => {
                if let Some((p, e)) = pos {
                    v.extend([p.clone(), e.clone()]);
                }
                v.push(lap.clone());
                v.push(clock.clone());
                v.extend(times.clone());
                v.extend(rec.clone());
                for r in rows {
                    v.extend([r.place.clone(), r.name.clone(), r.gap.clone()]);
                }
            }
        }
        v.retain(|s| !s.is_empty());
        v
    }
}

impl ItemSlot {
    /// Document-order text.
    pub fn tokens(&self) -> Vec<String> {
        let mut v = vec![self.glyph.clone(), self.name.clone()];
        if self.key {
            v.push("SPACE".to_owned());
        }
        v
    }
}

impl ResultBoard {
    /// Document-order text.
    pub fn tokens(&self) -> Vec<String> {
        let mut v = vec![
            self.title.clone(),
            "Driver".into(),
            "Time".into(),
            "Best lap".into(),
            "Pts".into(),
        ];
        for r in &self.rows {
            v.extend([
                r.place.clone(),
                r.name.clone(),
                r.time.clone(),
                r.best.clone(),
            ]);
            v.extend(r.points.clone());
        }
        v.extend(self.foot.clone());
        v.retain(|s| !s.is_empty());
        v
    }
}

impl SetupPanel {
    /// Document-order text and buttons, `btn|<data-act>|<class>|<disabled>|<title>|<label>` for a button.
    pub fn tokens(&self) -> Vec<String> {
        let mut v = Vec::new();
        for f in &self.fields {
            match f {
                Field::Row { label, cells } => {
                    v.push(label.clone());
                    for c in cells {
                        match c {
                            Cell::Btn(b) => v.push(btn_token(b)),
                            Cell::Val(s) => v.push(s.clone()),
                        }
                    }
                }
                Field::Go {
                    drivers,
                    slots,
                    start,
                    hint,
                } => {
                    v.extend([
                        "on the grid".to_owned(),
                        drivers.to_string(),
                        format!("/{slots}"),
                    ]);
                    v.push(btn_token(start));
                    if *hint {
                        v.push("get in a kart (E)".to_owned());
                    }
                }
            }
        }
        v.push("sound".to_owned());
        v.push(btn_token(&self.sound));
        if self.keys {
            v.push("keys".to_owned());
            for (k, what) in KEYS {
                v.push(k.to_owned());
                v.push(what.to_owned());
            }
        }
        v
    }
}
