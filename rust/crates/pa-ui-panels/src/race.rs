//! The race HUD (UI-72, UI-90; ui.md §3.17, scene.md §3.17-3.18): lights, banner, standings or
//! practice panel, item slot, result board and the setup panel — plus the timing board
//! (`raceRecords` then `raceSeason`, UI-70).
//!
//! It owns no truth: [`race_model::model`] is assembled every frame from the replicated
//! [`pa_proto::Race`] and karts, and every button sends a request (`raceSetup`, `raceStart`,
//! `raceStop`, `setKartSpec`); the speaker flips the account-wide sound setting
//! (`setSoundEnabled`), never a race message.
//!
//! Panel ids: `"race-setup"` — the setup panel; it opens itself whenever it becomes due
//! (`here && gridSlots > 0 && phase != done`) and its ✕ hides it until it is due again.
//! `"race-records"` — the timing board; opened by `raceSeason`.

use bevy::prelude::*;
use pa_client_core::egui::{
    self, Align2, Color32, CornerRadius, FontId, Frame, Margin, RichText, Shadow, Stroke, Vec2,
};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::{Outbox, ServerMsg, Viewer};
use pa_client_core::sound::{Engine, EngineNote, PlaySound, Sound};
use pa_client_core::{Panels, UiFocus};
use pa_proto::{CharacterInfo, Kart, Pawn, Race, ZoneEntity};
use serde_json::{Value, json};

use crate::race_model::{self as rm, Act, Cell, RaceModel};
use crate::state::ViewerSettings;

pub const PANEL_SETUP: &str = "race-setup";
pub const PANEL_RECORDS: &str = "race-records";

pub struct RacePlugin;

impl Plugin for RacePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RaceHud>()
            .init_resource::<TimingBoard>()
            .add_systems(Update, (build_model, race_sound, timing_messages).chain())
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                (draw_hud, draw_timing).in_set(crate::PanelsDraw),
            );
    }
}

/// The model of this frame, and whether the setup panel was due last frame.
#[derive(Resource, Default)]
pub struct RaceHud {
    pub model: Option<RaceModel>,
    setup_was_due: bool,
}

fn build_model(
    races: Query<&Race, With<ZoneEntity>>,
    karts: Query<&Kart>,
    chars: Query<(&Pawn, &CharacterInfo)>,
    viewer: Res<Viewer>,
    settings: Res<ViewerSettings>,
    mut hud: ResMut<RaceHud>,
    mut panels: ResMut<Panels>,
) {
    let Some(race) = races.iter().next() else {
        hud.model = None;
        return;
    };
    let list: Vec<rm::KartIn> = karts
        .iter()
        .map(|k| rm::KartIn {
            kart: k.clone(),
            driver: (k.driver_id != 0)
                .then(|| chars.iter().find(|(p, _)| p.id == k.driver_id))
                .flatten()
                .map(|(p, i)| {
                    (
                        rm::character_label(p.controller, &i.folder_name, &i.agent_name),
                        p.controller,
                    )
                }),
        })
        .collect();
    hud.model = rm::model(race, &list, viewer.player_id, settings.sound_on, &settings.kart_spec);
    let due = hud.model.as_ref().is_some_and(rm::setup_due);
    if due && !hud.setup_was_due {
        panels.open(PANEL_SETUP);
    }
    hud.setup_was_due = due;
}

/// `updateRaceSound`: the engine while we drive, a beep per start lamp, the finish chime. The
/// engine stops on every path that ends driving (no model, not in a kart, sound off), because a
/// continuous sound has no natural end.
fn race_sound(
    hud: Res<RaceHud>,
    karts: Query<&Kart>,
    viewer: Res<Viewer>,
    settings: Res<ViewerSettings>,
    mut engine: ResMut<EngineNote>,
    mut play: MessageWriter<PlaySound>,
    mut last: Local<(i64, bool)>,
) {
    let mine = viewer
        .player_id
        .filter(|id| *id != 0)
        .and_then(|id| karts.iter().find(|k| k.driver_id == id));
    let (Some(m), Some(k)) = (hud.model.as_ref(), mine) else {
        engine.set_if_neq(EngineNote(None));
        *last = (-1, false);
        return;
    };
    if !settings.sound_on {
        engine.set_if_neq(EngineNote(None));
        return;
    }
    let speed = (k.vx as f64).hypot(k.vy as f64);
    let rev = (speed / pa_race::constants::KART_MAX_SPEED_PX_PER_SEC.max(1.0)).clamp(0.0, 1.0) as f32;
    engine.set_if_neq(EngineNote(Some(Engine {
        rev,
        sliding: k.sliding,
    })));
    if m.phase == pa_race::race_state::RacePhase::Countdown {
        if m.lit as i64 != last.0 {
            last.0 = m.lit as i64;
            if m.lit > 0 {
                play.write(PlaySound(Sound::Lights { go: m.go }));
            }
        }
    } else {
        last.0 = -1;
    }
    if k.finished && !last.1 {
        play.write(PlaySound(Sound::Finish { won: k.place == 1 }));
    }
    last.1 = k.finished;
}

const WARN: Color32 = tok::HIGHLIGHT;
const BAD: Color32 = tok::PRIMARY_TOP;

fn hud_frame(fill_bevel: bool) -> Frame {
    let f = Frame::new()
        .fill(tok::SURFACE)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::PANEL_RADIUS))
        .inner_margin(Margin::symmetric(10, 8));
    if fill_bevel {
        f.shadow(Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(140),
        })
    } else {
        f
    }
}

fn shadow_text(p: &egui::Painter, pos: egui::Pos2, text: &str, size: f32, color: Color32) {
    for d in [
        Vec2::new(-1.5, 0.0),
        Vec2::new(1.5, 0.0),
        Vec2::new(0.0, -1.5),
        Vec2::new(0.0, 1.5),
        Vec2::new(0.0, 2.5),
    ] {
        p.text(
            pos + d,
            Align2::CENTER_TOP,
            text,
            FontId::proportional(size),
            Color32::BLACK,
        );
    }
    p.text(pos, Align2::CENTER_TOP, text, FontId::proportional(size), color);
}

#[allow(clippy::too_many_arguments)]
fn draw_hud(
    mut contexts: bevy_egui::EguiContexts,
    hud: Res<RaceHud>,
    mut panels: ResMut<Panels>,
    mut outbox: ResMut<Outbox>,
    mut settings: ResMut<ViewerSettings>,
    mut keys_open: Local<bool>,
    _focus: Res<UiFocus>,
) -> Result {
    let Some(m) = hud.model.as_ref() else { return Ok(()) };
    let ctx = contexts.ctx_mut()?.clone();
    let screen = ctx.content_rect();
    let rem = tok::REM;
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("pa-race-overlay"),
    ));

    // Lights: three lamps, countdown only.
    let top = screen.top() + screen.height() * 0.13;
    if m.phase == pa_race::race_state::RacePhase::Countdown {
        let d = 2.2 * rem;
        let gap = 0.6 * rem;
        let x0 = screen.center().x - (3.0 * d + 2.0 * gap) / 2.0;
        for i in 0..3u32 {
            let c = egui::pos2(x0 + d / 2.0 + i as f32 * (d + gap), top + d / 2.0);
            let fill = if m.go {
                tok::LIVE_DARK
            } else if i < m.lit {
                tok::PRIMARY
            } else {
                tok::DEEP_INSET
            };
            if m.go || i < m.lit {
                painter.circle_filled(c, d / 2.0 + 5.0, fill.gamma_multiply(0.35));
            }
            painter.circle_filled(c, d / 2.0, fill);
            painter.circle_stroke(c, d / 2.0, Stroke::new(tok::BORDER_W, tok::BORDER));
        }
    }
    if let Some((text, tone)) = rm::banner(m) {
        let color = match tone {
            rm::Tone::Plain => tok::TEXT_BRIGHT,
            rm::Tone::Warn => WARN,
            rm::Tone::Bad => BAD,
        };
        shadow_text(
            &painter,
            egui::pos2(screen.center().x, top + 3.4 * rem),
            &text,
            1.5 * rem,
            color,
        );
    }

    // Item slot: left, low on attention.
    if let Some(item) = rm::item(m) {
        egui::Area::new(egui::Id::new("pa-race-item"))
            .order(egui::Order::Background)
            .interactable(false)
            .fixed_pos(screen.min + Vec2::new(0.8 * rem, 4.2 * rem))
            .show(&ctx, |ui| {
                hud_frame(false)
                    .stroke(Stroke::new(
                        tok::BORDER_W,
                        if item.shield { tok::LINK } else { tok::BORDER },
                    ))
                    .show(ui, |ui| {
                        ui.set_min_width(7.5 * rem);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&item.glyph).size(1.7 * rem));
                            ui.label(RichText::new(&item.name).color(if item.armed {
                                tok::TEXT_BRIGHT
                            } else {
                                tok::MUTED
                            }));
                            if item.armed {
                                ui.label(RichText::new("SPACE").size(0.8 * rem).color(tok::DIM));
                            }
                        });
                    });
            });
    }

    // Standings / practice: right.
    if let Some(h) = rm::hud(m) {
        egui::Area::new(egui::Id::new("pa-race-hud"))
            .order(egui::Order::Background)
            .interactable(false)
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(egui::pos2(screen.right() - 0.8 * rem, screen.top() + 4.2 * rem))
            .show(&ctx, |ui| {
                hud_frame(false).show(ui, |ui| {
                    ui.set_min_width(15.0 * rem);
                    match &h {
                        rm::Hud::Practice { lap, clock, times, rec } => {
                            top_line(ui, None, lap, clock);
                            ui.label(RichText::new(times).color(tok::MUTED));
                            ui.label(RichText::new(rec).color(tok::DIM));
                        }
                        rm::Hud::Race {
                            pos,
                            lap,
                            clock,
                            times,
                            rec,
                            rows,
                        } => {
                            top_line(ui, pos.as_ref(), lap, clock);
                            if let Some(t) = times {
                                ui.label(RichText::new(t).color(tok::MUTED));
                            }
                            if let Some(r) = rec {
                                ui.label(RichText::new(r).color(tok::DIM));
                            }
                            if !rows.is_empty() {
                                ui.separator();
                                egui::Grid::new("pa-race-standings")
                                    .num_columns(3)
                                    .spacing([12.0, 1.0])
                                    .show(ui, |ui| {
                                        for r in rows {
                                            let c = if r.me {
                                                WARN
                                            } else if r.out {
                                                tok::DIM
                                            } else {
                                                tok::TEXT
                                            };
                                            let side = if r.me {
                                                WARN
                                            } else if r.out {
                                                tok::DIM
                                            } else {
                                                tok::MUTED
                                            };
                                            ui.label(RichText::new(&r.place).color(side));
                                            ui.label(RichText::new(&r.name).color(c));
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.label(RichText::new(&r.gap).color(side));
                                            });
                                            ui.end_row();
                                        }
                                    });
                            }
                        }
                    }
                });
            });
    }

    // Result board.
    if let Some(b) = rm::board(m) {
        egui::Area::new(egui::Id::new("pa-race-board"))
            .order(egui::Order::Background)
            .interactable(false)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(egui::pos2(screen.center().x, screen.top() + screen.height() * 0.18))
            .show(&ctx, |ui| {
                hud_frame(true).inner_margin(Margin::symmetric(18, 13)).show(ui, |ui| {
                    ui.set_min_width(22.0 * rem);
                    ui.label(RichText::new(&b.title).size(1.2 * rem).color(WARN));
                    egui::Grid::new("pa-race-result")
                        .num_columns(5)
                        .spacing([14.0, 2.0])
                        .show(ui, |ui| {
                            for h in ["", "Driver", "Time", "Best lap", "Pts"] {
                                ui.label(RichText::new(h).color(tok::DIM));
                            }
                            ui.end_row();
                            for r in &b.rows {
                                let c = if r.me { WARN } else { tok::TEXT };
                                ui.label(RichText::new(&r.place).color(c));
                                ui.label(RichText::new(&r.name).color(c));
                                ui.label(RichText::new(&r.time).color(c));
                                ui.label(RichText::new(&r.best).color(c));
                                ui.label(RichText::new(&r.points).color(WARN));
                                ui.end_row();
                            }
                        });
                    if let Some(f) = &b.foot {
                        ui.add_space(6.0);
                        ui.label(RichText::new(f).color(tok::DIM));
                    }
                });
            });
    }

    // Setup panel: bottom centre, the one interactive block.
    let mut act: Option<Act> = None;
    if let Some(s) = rm::setup(m).filter(|_| panels.is_open(PANEL_SETUP)) {
        let mut close = false;
        egui::Area::new(egui::Id::new("pa-race-setup"))
            .order(egui::Order::Middle)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(screen.center().x, screen.bottom() - 2.2 * rem))
            .show(&ctx, |ui| {
                hud_frame(true).inner_margin(Margin::symmetric(13, 10)).show(ui, |ui| {
                    ui.set_max_width(screen.width() - 2.0 * rem);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(16.0, 8.0);
                        if s.running {
                            field(ui, "race under way", |ui| {
                                if kit::button(ui, "Call it off", Tone::Danger).clicked() {
                                    act = Some(Act::Stop);
                                }
                            });
                        }
                        for (label, cells) in &s.rows {
                            field(ui, label, |ui| {
                                for c in cells {
                                    match c {
                                        Cell::Val(v) => {
                                            ui.add_sized(
                                                [2.2 * rem, 20.0],
                                                egui::Label::new(RichText::new(v).size(1.1 * rem)),
                                            );
                                        }
                                        Cell::Btn(b) => {
                                            let tone = if b.on { Tone::Primary } else { Tone::Plain };
                                            let mut r = ui
                                                .add_enabled_ui(b.enabled, |ui| kit::button(ui, b.label.as_str(), tone))
                                                .inner;
                                            if let Some(t) = &b.title {
                                                r = r.on_hover_text(t);
                                            }
                                            if r.clicked() {
                                                act = Some(b.act.clone());
                                            }
                                        }
                                    }
                                }
                            });
                        }
                        if let Some((drivers, slots, ready)) = s.grid {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    ui.label(RichText::new("on the grid ").color(tok::MUTED));
                                    ui.label(RichText::new(drivers.to_string()).color(WARN));
                                    ui.label(RichText::new(format!("/{slots}")).color(tok::MUTED));
                                });
                                let start =
                                    egui::Button::new(RichText::new("Start").size(1.1 * rem).color(tok::TEXT_BRIGHT))
                                        .fill(tok::PRIMARY)
                                        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                                        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
                                        .min_size(Vec2::new(5.0 * rem, 0.0));
                                if ui.add_enabled(ready, start).clicked() {
                                    act = Some(Act::Start);
                                }
                                if !ready {
                                    ui.label(RichText::new("get in a kart (E)").size(0.8 * rem).color(tok::DIM));
                                }
                            });
                        }
                        field(ui, "sound", |ui| {
                            let (glyph, title) = if s.sound {
                                ("\u{1f50a}", "Sound effects on")
                            } else {
                                ("\u{1f507}", "Sound effects off")
                            };
                            if kit::button(ui, glyph, Tone::Plain).on_hover_text(title).clicked() {
                                act = Some(Act::Sound);
                            }
                        });
                        if kit::close_button(ui).clicked() {
                            close = true;
                        }
                    });
                    if !s.running {
                        let label = if *keys_open { "\u{25be} keys" } else { "\u{25b8} keys" };
                        if ui
                            .add(
                                egui::Label::new(RichText::new(label).size(0.8 * rem).color(tok::MUTED))
                                    .sense(egui::Sense::click()),
                            )
                            .clicked()
                        {
                            *keys_open = !*keys_open;
                        }
                        if *keys_open {
                            egui::Grid::new("pa-race-keys")
                                .num_columns(2)
                                .spacing([10.0, 2.0])
                                .show(ui, |ui| {
                                    for (k, what) in rm::KEYS {
                                        ui.label(RichText::new(k).size(0.75 * rem).color(WARN));
                                        ui.label(RichText::new(what).size(0.8 * rem).color(tok::MUTED));
                                        ui.end_row();
                                    }
                                });
                        }
                    }
                });
            });
        if close {
            panels.close(PANEL_SETUP);
        }
    }
    if let Some(a) = act {
        match rm::message(m, &a) {
            Some((ty, payload)) => {
                // The kart is this viewer's own and comes back on no patch: mirror it locally.
                if let Act::Kart(id) = &a {
                    settings.kart_spec = id.clone();
                }
                outbox.send(ty, payload);
            }
            None => {
                settings.sound_on = !settings.sound_on;
                outbox.send("setSoundEnabled", json!({ "enabled": settings.sound_on }));
            }
        }
    }
    Ok(())
}

fn top_line(ui: &mut egui::Ui, pos: Option<&(String, String)>, lap: &str, clock: &str) {
    ui.horizontal(|ui| {
        if let Some((p, of)) = pos {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(RichText::new(p).size(2.0 * tok::REM).color(WARN));
            ui.label(RichText::new(of).size(0.9 * tok::REM).color(tok::MUTED));
            ui.spacing_mut().item_spacing.x = 10.0;
        }
        ui.label(RichText::new(lap).size(1.1 * tok::REM));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(clock).size(1.1 * tok::REM));
        });
    });
}

fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(0.8 * tok::REM).color(tok::DIM));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            add(ui);
        });
    });
}

// ----------------------------------------------------------------------------------------------
// The timing board.

#[derive(Clone, Debug, PartialEq, Default)]
pub struct RecordRow {
    pub laps: i64,
    pub lap_ms: u32,
    pub lap_by: String,
    pub race_ms: u32,
    pub race_by: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SeasonRow {
    pub name: String,
    pub points: i64,
    pub starts: i64,
    pub wins: i64,
    pub tracks: i64,
}

impl SeasonRow {
    /// `<starts> start(s) · <wins> win(s)[ · <tracks> track(s)]`.
    pub fn detail(&self, show_tracks: bool) -> String {
        let pl = |n: i64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        let mut s = format!("{} \u{b7} {}", pl(self.starts, "start"), pl(self.wins, "win"));
        if show_tracks && self.tracks > 0 {
            s.push_str(&format!(" \u{b7} {}", pl(self.tracks, "track")));
        }
        s
    }
}

#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub struct TimingBoard {
    pending_records: Option<Vec<RecordRow>>,
    pub title: String,
    pub track_label: String,
    pub records: Vec<RecordRow>,
    pub season: Vec<SeasonRow>,
    pub championship: Vec<SeasonRow>,
    pub has_data: bool,
}

fn num(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_f64()).map_or(0, |f| f as i64)
}
fn text(v: &Value, k: &str) -> String {
    v.get(k)
        .map(|x| {
            x.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| if x.is_null() { String::new() } else { x.to_string() })
        })
        .unwrap_or_default()
}

pub fn parse_records(b: &Value) -> Vec<RecordRow> {
    b.get("rows").and_then(Value::as_array).map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|r| RecordRow {
                laps: num(r, "laps"),
                lap_ms: num(r, "lapMs").max(0) as u32,
                lap_by: text(r, "lapBy"),
                race_ms: num(r, "raceMs").max(0) as u32,
                race_by: text(r, "raceBy"),
            })
            .collect()
    })
}

pub fn parse_season(rows: Option<&Value>) -> Vec<SeasonRow> {
    rows.and_then(Value::as_array).map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|r| SeasonRow {
                name: text(r, "name"),
                points: num(r, "points"),
                starts: num(r, "starts"),
                wins: num(r, "wins"),
                tracks: num(r, "tracks"),
            })
            .collect()
    })
}

fn timing_messages(mut rx: MessageReader<ServerMsg>, mut board: ResMut<TimingBoard>, mut panels: ResMut<Panels>) {
    for m in rx.read() {
        match m.ty.as_str() {
            // Held until the season arrives, which is what opens the board.
            "raceRecords" => board.pending_records = Some(parse_records(&m.body)),
            "raceSeason" => {
                let label = {
                    let l = text(&m.body, "label");
                    if l.is_empty() { text(&m.body, "zone") } else { l }
                };
                board.records = board.pending_records.take().unwrap_or_default();
                board.title = format!("Timing \u{2014} {label}");
                board.track_label = label;
                board.season = parse_season(m.body.get("rows"));
                board.championship = parse_season(m.body.get("championship"));
                board.has_data = true;
                panels.open(PANEL_RECORDS);
            }
            _ => {}
        }
    }
}

fn draw_timing(mut contexts: bevy_egui::EguiContexts, board: Res<TimingBoard>, mut panels: ResMut<Panels>) -> Result {
    let mut open = panels.is_open(PANEL_RECORDS);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let title = if board.has_data { board.title.as_str() } else { "Timing" };
    let pos = ctx.content_rect().center() - Vec2::new(11.0 * tok::REM, 12.0 * tok::REM);
    kit::panel(&ctx, "pa-race-timing", title, &mut open, pos, 22.0 * tok::REM, |ui| {
        egui::ScrollArea::vertical().max_height(26.0 * tok::REM).show(ui, |ui| {
            if !board.has_data {
                ui.label(RichText::new("Walk up to the timing screen, or type /season in the chat.").color(tok::DIM));
                return;
            }
            ui.label(RichText::new("Track records").color(WARN));
            if board.records.is_empty() {
                ui.label(RichText::new("Nobody has set a time here yet. Get in a car and run /race.").color(tok::DIM));
            }
            for r in &board.records {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("{} laps", r.laps)).color(WARN));
                for (label, ms, by) in [("Best lap", r.lap_ms, &r.lap_by), ("Best race", r.race_ms, &r.race_by)] {
                    kit::list_row(ui, false, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).color(tok::DIM));
                            ui.label(rm::clock(ms));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(by.as_str())
                            });
                        });
                    });
                }
            }
            season_block(
                ui,
                &board.season,
                &format!("On this track \u{2014} {}", board.track_label),
                "No points here yet. Finish a race to score.",
                false,
            );
            season_block(
                ui,
                &board.championship,
                "Championship \u{2014} every track",
                "No points anywhere yet.",
                true,
            );
        });
    });
    panels.set(PANEL_RECORDS, open);
    Ok(())
}

fn season_block(ui: &mut egui::Ui, rows: &[SeasonRow], title: &str, empty: &str, tracks: bool) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).color(WARN));
    if rows.is_empty() {
        ui.label(RichText::new(empty).color(tok::DIM));
        return;
    }
    for (i, r) in rows.iter().enumerate() {
        kit::list_row(ui, false, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}.", i + 1)).color(tok::DIM));
                ui.label(&r.name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(r.points.to_string()).color(WARN));
                    ui.label(RichText::new(r.detail(tracks)).color(tok::DIM));
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn season_detail_plurals() {
        let r = SeasonRow {
            starts: 1,
            wins: 0,
            tracks: 2,
            ..Default::default()
        };
        assert_eq!(r.detail(false), "1 start \u{b7} 0 wins");
        assert_eq!(r.detail(true), "1 start \u{b7} 0 wins \u{b7} 2 tracks");
    }

    #[test]
    fn records_parse() {
        let r = parse_records(
            &json!({ "rows": [{ "laps": 3, "lapMs": 41000, "lapBy": "Ada", "raceMs": 130000, "raceBy": null }] }),
        );
        assert_eq!(
            r,
            vec![RecordRow {
                laps: 3,
                lap_ms: 41000,
                lap_by: "Ada".into(),
                race_ms: 130000,
                race_by: String::new()
            }]
        );
    }
}
