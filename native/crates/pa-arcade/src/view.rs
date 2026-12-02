//! What the arcade's dialogs show and how they draw it. The view model is plain data written by
//! [`crate::Arcade`]; the drawing reads it and reports clicks as [`UiEvent`]s, which the arcade
//! handles after the modal stack has run. Nothing here decides anything.
//!
//! Every string a server or a user wrote (titles, blurbs, member names) goes through `user_text`
//! and is therefore plain text, never markup (ARCADE-49). The strings the code wrote are the
//! exact ones of arcade.md 3.8.

use egui::{Align, Layout, Ui};
use pa_kit::tokens::{DIM, MUTED, TEXT, TEXT_BRIGHT};
use pa_kit::{
    ButtonKind, KitIntent, RichText, UserTextOpts, btn, chip_on, house_label, house_paragraph,
    icon_btn, list_row, user_text_ext,
};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// A delete-save click arms the button for this long; a second click inside it deletes.
pub const DELETE_ARM_SECS: f64 = 2.5;

/// Picker title.
pub const PICKER_TITLE: &str = "🕹 Arcade";
/// Empty state: the catalog has games but the allow-list empties it.
pub const EMPTY_NOT_ENABLED: &str = "No games are enabled for this cabinet.";
/// Empty state, line one: the catalog is empty.
pub const EMPTY_NO_GAMES: &str = "No games are installed.";
/// Empty state, line two.
pub const EMPTY_NO_GAMES_HINT: &str =
    "Add content to the server's ARCADE_CONTENT_DIR (see docs/design.md).";
/// The lobby before the first `arcadeLobby`.
pub const LOBBY_CONNECTING: &str = "Connecting to the lobby…";
/// Busy notice, a match is running.
pub const BUSY_RUNNING_1: &str = "A match is already running at this cabinet.";
/// Busy notice, a match is running (second line).
pub const BUSY_RUNNING_2: &str = "Wait for it to finish, then try again.";
/// Busy notice, the cabinet has another game.
pub const BUSY_OTHER: &str = "This cabinet is busy with another game.";
/// Armed delete button (arcade.md 3.8).
pub const ARMED: egui::Color32 = egui::Color32::from_rgb(0xf0, 0xa0, 0xa0);
/// Done delete button.
pub const DONE: egui::Color32 = egui::Color32::from_rgb(0x7f, 0xbf, 0x6a);
/// Active deathmatch chip's border.
pub const DM_BORDER: egui::Color32 = egui::Color32::from_rgb(0xe2, 0x58, 0x5a);
/// Active co-op chip's border.
pub const COOP_BORDER: egui::Color32 = egui::Color32::from_rgb(0x6f, 0xae, 0x5c);

/// Draws a 2 px outline in `color` over a widget (pa-kit has no tinted variants; the glyph keeps
/// the kit's colour, the state colour rides on the border).
fn outline(ui: &Ui, resp: &egui::Response, color: egui::Color32) {
    ui.painter().rect_stroke(
        resp.rect,
        7.0,
        egui::Stroke::new(2.0, color),
        egui::StrokeKind::Inside,
    );
}

/// Tooltip of the delete-save button.
pub const DELETE_TOOLTIP: &str = "Delete this game’s saved data";

/// The multiplayer button's tooltip.
pub fn multiplayer_tooltip(max_players: u32) -> String {
    format!("Multiplayer — up to {max_players} players")
}

/// The lobby dialog's title.
pub fn lobby_title(game_title: &str) -> String {
    format!("👥 {game_title} — Multiplayer")
}

/// One picker row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Game id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Blurb with the ` · up to <n>P` suffix when multiplayer.
    pub subtitle: String,
    /// A 👥 button is offered.
    pub lobby: bool,
    /// Max players, for the tooltip.
    pub max_players: u32,
}

/// The picker.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PickerView {
    /// Rows, in catalog order.
    pub rows: Vec<Row>,
    /// The empty state to show instead of rows: `NotEnabled` or `NoGames`.
    pub empty: Option<Empty>,
    /// Delete buttons that are armed, with the egui time they disarm.
    pub armed: HashMap<String, f64>,
    /// Delete buttons that were confirmed.
    pub done: HashSet<String>,
}

/// Which empty state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
    /// Games exist but none is enabled for this cabinet.
    NotEnabled,
    /// No games at all.
    NoGames,
}

/// The lobby body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LobbyView {
    /// Waiting for the first `arcadeLobby`.
    Connecting,
    /// A lobby state.
    State {
        /// Member display names.
        members: Vec<String>,
        /// This client hosts.
        you_are_host: bool,
        /// Co-op rather than deathmatch.
        coop: bool,
        /// Player cap.
        max: u32,
    },
    /// The cabinet is occupied.
    Busy {
        /// A match is running (else: another game).
        running: bool,
    },
}

/// What a dialog shows.
#[derive(Debug, Clone, PartialEq)]
pub enum DialogView {
    /// Game picker.
    Picker(PickerView),
    /// Lobby.
    Lobby(LobbyView),
    /// A message with a Close button (cannot start).
    Notice(String),
}

/// A click in a dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiEvent {
    /// A game row.
    Pick(String),
    /// A 👥 button.
    Multiplayer(String),
    /// A confirmed delete-save.
    Reset(String),
    /// Host chose a mode (`dm` / `coop`).
    Mode(&'static str),
    /// Host pressed Start.
    Start,
    /// The Close button of a notice (the same close path as every dismissal).
    Close,
    /// Esc, backdrop, ✕ or Cancel.
    Dismiss,
}

/// The shared cell between the arcade and its dialog body.
#[derive(Debug, Default)]
pub struct View {
    /// The open dialog's content.
    pub dialog: Option<DialogView>,
    /// Clicks since the arcade last looked.
    pub events: Vec<UiEvent>,
}

/// Draws the dialog body.
pub fn draw(ui: &mut Ui, view: &mut View, out: &mut Vec<KitIntent>) {
    let View { dialog, events } = view;
    match dialog {
        Some(DialogView::Picker(p)) => draw_picker(ui, p, events, out),
        Some(DialogView::Lobby(l)) => draw_lobby(ui, l, events, out),
        Some(DialogView::Notice(text)) => draw_notice(ui, text, events, out),
        None => {}
    }
}

fn plain(ui: &mut Ui, s: &str, size: f32, color: egui::Color32, out: &mut Vec<KitIntent>) {
    user_text_ext(
        ui,
        &RichText::plain(s),
        &UserTextOpts {
            size,
            color,
            selectable: false,
            ..UserTextOpts::default()
        },
        out,
    );
}

fn draw_picker(ui: &mut Ui, p: &mut PickerView, ev: &mut Vec<UiEvent>, out: &mut Vec<KitIntent>) {
    match p.empty {
        Some(Empty::NotEnabled) => {
            house_paragraph(ui, EMPTY_NOT_ENABLED, 19.0, MUTED);
            return;
        }
        Some(Empty::NoGames) => {
            house_paragraph(ui, EMPTY_NO_GAMES, 19.0, MUTED);
            house_paragraph(ui, EMPTY_NO_GAMES_HINT, 19.0, MUTED);
            return;
        }
        None => {}
    }
    let now = ui.input(|i| i.time);
    p.armed.retain(|_, until| *until > now);
    if let Some(next) = p.armed.values().copied().min_by(f64::total_cmp) {
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64((next - now).max(0.0) + 0.02));
    }
    let rows = p.rows.clone();
    for row in &rows {
        let r = list_row(ui, false, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let armed = p.armed.contains_key(&row.id);
                let glyph = if p.done.contains(&row.id) {
                    "✓"
                } else if armed {
                    "⚠"
                } else {
                    "↺"
                };
                let del = icon_btn(ui, glyph, DELETE_TOOLTIP, false);
                if p.done.contains(&row.id) {
                    outline(ui, &del, DONE);
                } else if armed {
                    outline(ui, &del, ARMED);
                }
                if del.clicked() {
                    if armed {
                        p.armed.remove(&row.id);
                        p.done.insert(row.id.clone());
                        ev.push(UiEvent::Reset(row.id.clone()));
                    } else {
                        p.done.remove(&row.id);
                        p.armed.insert(row.id.clone(), now + DELETE_ARM_SECS);
                    }
                }
                if row.lobby
                    && icon_btn(ui, "👥", &multiplayer_tooltip(row.max_players), false).clicked()
                {
                    ev.push(UiEvent::Multiplayer(row.id.clone()));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.vertical(|ui| {
                        plain(ui, &row.title, 20.0, TEXT_BRIGHT, out);
                        plain(ui, &row.subtitle, 16.0, DIM, out);
                    });
                });
            });
        });
        if r.clicked() {
            ev.push(UiEvent::Pick(row.id.clone()));
        }
    }
}

fn draw_lobby(ui: &mut Ui, l: &LobbyView, ev: &mut Vec<UiEvent>, out: &mut Vec<KitIntent>) {
    match l {
        LobbyView::Connecting => {
            house_paragraph(ui, LOBBY_CONNECTING, 19.0, MUTED);
        }
        LobbyView::Busy { running } => {
            if *running {
                house_paragraph(ui, BUSY_RUNNING_1, 19.0, MUTED);
                house_paragraph(ui, BUSY_RUNNING_2, 19.0, MUTED);
            } else {
                house_paragraph(ui, BUSY_OTHER, 19.0, MUTED);
            }
            ui.add_space(12.0);
            if btn(ui, "Close", ButtonKind::Normal, true).clicked() {
                ev.push(UiEvent::Close);
            }
        }
        LobbyView::State {
            members,
            you_are_host,
            coop,
            max,
        } => {
            house_label(
                ui,
                &format!("Players ({}/{max}):", members.len()),
                19.0,
                TEXT,
            );
            ui.add_space(6.0);
            if members.is_empty() {
                house_label(ui, "—", 19.0, TEXT);
            }
            for m in members {
                plain(ui, &format!("• {m}"), 19.0, TEXT, out);
            }
            ui.add_space(10.0);
            if *you_are_host {
                ui.horizontal(|ui| {
                    let dm = chip_on(ui, "Deathmatch", !*coop);
                    if !*coop {
                        outline(ui, &dm, DM_BORDER);
                    }
                    if dm.clicked() {
                        ev.push(UiEvent::Mode("dm"));
                    }
                    let co = chip_on(ui, "Co-op", *coop);
                    if *coop {
                        outline(ui, &co, COOP_BORDER);
                    }
                    if co.clicked() {
                        ev.push(UiEvent::Mode("coop"));
                    }
                });
                ui.add_space(8.0);
                let n = members.len();
                ui.add_enabled_ui(n >= 2, |ui| {
                    let label = if n >= 2 {
                        format!("Start ({n}P)")
                    } else {
                        "Waiting for players…".to_owned()
                    };
                    if btn(ui, &label, ButtonKind::Primary, true).clicked() {
                        ev.push(UiEvent::Start);
                    }
                });
            } else {
                house_paragraph(
                    ui,
                    &format!(
                        "Mode: {} — waiting for the host to start…",
                        if *coop { "Co-op" } else { "Deathmatch" }
                    ),
                    19.0,
                    MUTED,
                );
            }
        }
    }
}

fn draw_notice(ui: &mut Ui, text: &str, ev: &mut Vec<UiEvent>, out: &mut Vec<KitIntent>) {
    for line in text.split('\n') {
        plain(ui, line, 19.0, MUTED, out);
    }
    ui.add_space(12.0);
    if btn(ui, "Close", ButtonKind::Normal, true).clicked() {
        ev.push(UiEvent::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strokes_in(view: &mut View) -> Vec<egui::Color32> {
        let ctx = egui::Context::default();
        pa_kit::install_fonts(&ctx, pa_kit::FS_PIXEL_SANS);
        let mut out = Vec::new();
        let full = ctx.run_ui(egui::RawInput::default(), |ui| draw(ui, view, &mut out));
        let mut full = full;
        full.textures_delta.clear();
        full.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Rect(r) => Some(r.stroke.color),
                _ => None,
            })
            .collect()
    }

    fn lobby(coop: bool) -> View {
        View {
            dialog: Some(DialogView::Lobby(LobbyView::State {
                members: vec!["a".into(), "b".into()],
                you_are_host: true,
                coop,
                max: 4,
            })),
            events: vec![],
        }
    }

    #[test]
    fn the_active_mode_chip_has_its_arcade_md_border() {
        let dm = strokes_in(&mut lobby(false));
        assert!(dm.contains(&DM_BORDER) && !dm.contains(&COOP_BORDER));
        let co = strokes_in(&mut lobby(true));
        assert!(co.contains(&COOP_BORDER) && !co.contains(&DM_BORDER));
    }

    #[test]
    fn armed_and_done_delete_buttons_are_tinted() {
        let row = Row {
            id: "g".into(),
            title: "G".into(),
            subtitle: String::new(),
            lobby: false,
            max_players: 0,
        };
        let mut p = PickerView {
            rows: vec![row],
            ..PickerView::default()
        };
        let mut v = View {
            dialog: Some(DialogView::Picker(p.clone())),
            events: vec![],
        };
        let none = strokes_in(&mut v);
        assert!(!none.contains(&ARMED) && !none.contains(&DONE));
        p.done.insert("g".into());
        v.dialog = Some(DialogView::Picker(p.clone()));
        assert!(strokes_in(&mut v).contains(&DONE));
        p.done.clear();
        p.armed.insert("g".into(), 1e6);
        v.dialog = Some(DialogView::Picker(p));
        assert!(strokes_in(&mut v).contains(&ARMED));
    }
}
