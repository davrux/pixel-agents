//! The read-only boards (UI-70, SCENE-54, SCENE-73): the timing board (`raceRecords` held, then
//! `raceSeason` opens it) and the scuffle board (`petScores`). Both are `openPaDialog`s with no
//! buttons of their own, so they get the automatic `Cancel`.
//!
//! The models read the payloads the way the TypeScript does (`String(x ?? '')`, `Number(x ?? 0)`)
//! and add one thing it does not: a number that is not finite reads as 0 where the TS would print
//! `NaN` (DEV-HUD-4).

use egui::{Align, Layout, Ui, vec2};
use pa_kit::tokens::*;
use pa_kit::{ModalId, ModalStack, PaDialog, list_row, open_pa_dialog};
use pa_shared::js;
use pa_shared::race::race_clock;
use serde_json::Value;

use crate::look;

/// `String(v[k] ?? '')`.
pub fn js_string(v: &Value, key: &str) -> String {
    match v.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => js::number_to_string(n.as_f64().unwrap_or(0.0)),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Array(_)) => String::new(),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
    }
}

/// `Number(v[k] ?? 0)`, with a value that is not finite read as 0.
pub fn js_number(v: &Value, key: &str) -> f64 {
    let n = match v.get(key) {
        None | Some(Value::Null) => 0.0,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::String(s)) => {
            let t = js::trim(s);
            if t.is_empty() {
                0.0
            } else {
                t.parse::<f64>().unwrap_or(0.0)
            }
        }
        Some(_) => 0.0,
    };
    if n.is_finite() { n } else { 0.0 }
}

/// A row of the track records.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordRow {
    /// `<n> laps`.
    pub heading: String,
    /// `Best lap` / `Best race`, each with its clock and holder.
    pub entries: [(String, String, String); 2],
}

/// A standings row.
#[derive(Debug, Clone, PartialEq)]
pub struct SeasonRow {
    /// `<rank>.`.
    pub rank: String,
    /// Name.
    pub name: String,
    /// `<n> start(s) · <n> win(s)` and, for the championship, ` · <n> track(s)`.
    pub detail: String,
    /// Points.
    pub points: String,
}

/// A titled standings block with its empty text.
#[derive(Debug, Clone, PartialEq)]
pub struct SeasonBlock {
    /// Heading.
    pub title: String,
    /// Rows in the order received (the server sorts).
    pub rows: Vec<SeasonRow>,
    /// Shown when there are no rows.
    pub empty: &'static str,
}

/// The timing board.
#[derive(Debug, Clone, PartialEq)]
pub struct TimingBoard {
    /// `Timing — <label|zone>`.
    pub title: String,
    /// `None` when `raceRecords` never arrived: shown as no records.
    pub records: Vec<RecordRow>,
    /// This track.
    pub track: SeasonBlock,
    /// Every track.
    pub championship: SeasonBlock,
}

/// Empty text of the records block.
pub const NO_RECORDS: &str = "Nobody has set a time here yet. Get in a car and run /race.";
/// Heading of the records block.
pub const RECORDS_TITLE: &str = "Track records";

fn season_block(
    rows: Option<&Value>,
    title: String,
    empty: &'static str,
    tracks: bool,
) -> SeasonBlock {
    let rows = rows
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    SeasonBlock {
        title,
        empty,
        rows: rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let n = |k| js_number(r, k);
                let (starts, wins, tr) = (n("starts"), n("wins"), n("tracks"));
                let plural = |x: f64| if x == 1.0 { "" } else { "s" };
                let mut detail = format!(
                    "{} start{} \u{b7} {} win{}",
                    js::number_to_string(starts),
                    plural(starts),
                    js::number_to_string(wins),
                    plural(wins)
                );
                if tracks && tr > 0.0 {
                    detail.push_str(&format!(
                        " \u{b7} {} track{}",
                        js::number_to_string(tr),
                        plural(tr)
                    ));
                }
                SeasonRow {
                    rank: format!("{}.", i + 1),
                    name: js_string(r, "name"),
                    detail,
                    points: js::number_to_string(n("points")),
                }
            })
            .collect(),
    }
}

/// Builds the timing board from the `raceSeason` payload and the `raceRecords` that preceded it.
pub fn timing_board(season: &Value, records: Option<&Value>) -> TimingBoard {
    let zone_label = {
        let l = season.get("label").filter(|v| !v.is_null());
        let z = season.get("zone").filter(|v| !v.is_null());
        match l.or(z) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => js::number_to_string(n.as_f64().unwrap_or(0.0)),
            _ => String::new(),
        }
    };
    let rows = records
        .and_then(|r| r.get("rows"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    TimingBoard {
        title: format!("Timing \u{2014} {zone_label}"),
        records: rows
            .iter()
            .map(|r| RecordRow {
                heading: format!("{} laps", js::number_to_string(js_number(r, "laps"))),
                entries: [
                    (
                        "Best lap".to_owned(),
                        race_clock(js_number(r, "lapMs")),
                        js_string(r, "lapBy"),
                    ),
                    (
                        "Best race".to_owned(),
                        race_clock(js_number(r, "raceMs")),
                        js_string(r, "raceBy"),
                    ),
                ],
            })
            .collect(),
        track: season_block(
            season.get("rows"),
            format!("On this track \u{2014} {zone_label}"),
            "No points here yet. Finish a race to score.",
            false,
        ),
        championship: season_block(
            season.get("championship"),
            "Championship \u{2014} every track".to_owned(),
            "No points anywhere yet.",
            true,
        ),
    }
}

impl TimingBoard {
    /// The text of the dialog in document order.
    pub fn tokens(&self) -> Vec<String> {
        let mut v = vec![RECORDS_TITLE.to_owned()];
        if self.records.is_empty() {
            v.push(NO_RECORDS.to_owned());
        }
        for r in &self.records {
            v.push(r.heading.clone());
            for (what, time, by) in &r.entries {
                v.extend([what.clone(), time.clone()]);
                if !by.is_empty() {
                    v.push(by.clone());
                }
            }
        }
        for b in [&self.track, &self.championship] {
            v.push(b.title.clone());
            if b.rows.is_empty() {
                v.push(b.empty.to_owned());
            }
            for r in &b.rows {
                v.extend([
                    r.rank.clone(),
                    r.name.clone(),
                    r.detail.clone(),
                    r.points.clone(),
                ]);
            }
        }
        v.retain(|s| !s.is_empty());
        v
    }
}

/// The scuffle board.
#[derive(Debug, Clone, PartialEq)]
pub struct ScuffleBoard {
    /// `(rank, name, "wins : losses")`.
    pub rows: Vec<(String, String, String)>,
}

/// The scuffle board's title.
pub const SCUFFLE_TITLE: &str = "Scuffle board";
/// Its empty text.
pub const NO_SCUFFLES: &str = "No scuffles here yet.";

/// Builds the scuffle board from a `petScores` payload.
pub fn scuffle_board(m: &Value) -> ScuffleBoard {
    let rows = m
        .get("rows")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    ScuffleBoard {
        rows: rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                (
                    format!("{}.", i + 1),
                    js_string(r, "name"),
                    format!(
                        "{} : {}",
                        js::number_to_string(js_number(r, "wins")),
                        js::number_to_string(js_number(r, "losses"))
                    ),
                )
            })
            .collect(),
    }
}

impl ScuffleBoard {
    /// The text of the dialog in document order.
    pub fn tokens(&self) -> Vec<String> {
        if self.rows.is_empty() {
            return vec![NO_SCUFFLES.to_owned()];
        }
        self.rows
            .iter()
            .flat_map(|(a, b, c)| [a.clone(), b.clone(), c.clone()])
            .collect()
    }
}

fn row(ui: &mut Ui, cells: [(&str, f32, Align, egui::Color32); 4]) {
    list_row(ui, false, |ui| {
        let total = ui.available_width();
        let spacing = ui.spacing().item_spacing.x;
        // A width of 0 on a fixed column means "as wide as its text"; column 1 takes the rest.
        let natural: Vec<f32> = cells
            .iter()
            .map(|(t, w, _, _)| {
                if *w == 0.0 && !t.is_empty() {
                    look::width_of(ui, t, 20.0) + 4.0
                } else {
                    *w
                }
            })
            .collect();
        let fixed: f32 = natural
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != 1)
            .map(|(_, w)| *w)
            .sum();
        let name_w = (total - fixed - 3.0 * spacing).max(20.0);
        for (i, (t, _, align, color)) in cells.iter().enumerate() {
            let w = if i == 1 { name_w } else { natural[i] };
            if w <= 0.0 {
                continue;
            }
            ui.allocate_ui_with_layout(
                vec2(w, 22.0),
                Layout::left_to_right(Align::Center).with_main_align(*align),
                |ui| {
                    ui.set_min_width(w);
                    let shown = look::ellipsize(ui, t, 20.0, w);
                    look::text(ui, &shown, 20.0, *color);
                },
            );
        }
    });
}

fn heading(ui: &mut Ui, s: &str, top: f32) {
    ui.add_space(top);
    look::text(ui, s, 20.0, HIGHLIGHT);
    ui.add_space(0.2 * REM);
}

fn season(ui: &mut Ui, b: &SeasonBlock) {
    heading(ui, &b.title, 0.9 * REM);
    if b.rows.is_empty() {
        look::paragraph(ui, b.empty, 20.0, DIM);
        return;
    }
    for r in &b.rows {
        row(
            ui,
            [
                (&r.rank, 1.6 * REM, Align::Min, DIM),
                (&r.name, 0.0, Align::Min, TEXT),
                (&r.detail, 11.0 * REM, Align::Max, DIM),
                (&r.points, 3.5 * REM, Align::Max, HIGHLIGHT),
            ],
        );
    }
}

fn timing_body(ui: &mut Ui, b: &TimingBoard) {
    heading(ui, RECORDS_TITLE, 0.0);
    if b.records.is_empty() {
        look::paragraph(ui, NO_RECORDS, 20.0, DIM);
    }
    for r in &b.records {
        heading(ui, &r.heading, 0.5 * REM);
        for (what, time, by) in &r.entries {
            row(
                ui,
                [
                    (what, 0.0, Align::Min, TEXT),
                    (time, 5.0 * REM, Align::Max, TEXT),
                    (by, 7.0 * REM, Align::Max, DIM),
                    ("", 0.0, Align::Min, TEXT),
                ],
            );
        }
    }
    season(ui, &b.track);
    season(ui, &b.championship);
}

/// Opens the timing board as a panel dialog (replacing any other).
pub fn open_timing(stack: &mut ModalStack, season: &Value, records: Option<&Value>) -> ModalId {
    let board = timing_board(season, records);
    let title = board.title.clone();
    open_pa_dialog(
        stack,
        PaDialog::new(title, move |ui, _| timing_body(ui, &board)),
    )
}

/// Opens the scuffle board as a panel dialog (replacing any other).
pub fn open_scuffle(stack: &mut ModalStack, payload: &Value) -> ModalId {
    let board = scuffle_board(payload);
    open_pa_dialog(
        stack,
        PaDialog::new(SCUFFLE_TITLE, move |ui, _| {
            if board.rows.is_empty() {
                look::paragraph(ui, NO_SCUFFLES, 20.0, DIM);
            }
            for (rank, name, score) in &board.rows {
                row(
                    ui,
                    [
                        (rank, 1.6 * REM, Align::Min, DIM),
                        (name, 0.0, Align::Min, TEXT),
                        (score, 0.0, Align::Max, TEXT),
                        ("", 0.0, Align::Min, TEXT),
                    ],
                );
            }
        }),
    )
}
