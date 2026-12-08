//! Chat panel, slash commands, chat history, system lines and chat bubbles.
//!
//! Ports: client/src/ui/chatUI.ts, shared/src/commands.ts, OfficeScene's bubbles; ui.md §2.6,
//! §3.6-3.7 (UI-52..61).
//!
//! Panel id [`ids::CHAT`]. Handles `chat` (line + bubble), `chatHistory`, `system`, `furnitureSay`
//! (the ambient line; its bubble is pa-ui-panels'); sends `chat
//! {text}` and `command {name, args}`. Closed at start, every time; Enter (no field focused) or
//! the 💬 HUD button opens it.

use std::collections::{HashMap, VecDeque};

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Modifiers, Order, RichText, Sense, Stroke,
    Vec2,
};
use pa_client_core::kit::{self, tok};
use pa_client_core::net::{Outbox, ServerMsg, Viewer, ZoneData};
use pa_client_core::{Panels, UiFocus};
use pa_proto::{Pawn, PawnPos};
use serde_json::{Value, json};

use crate::commands::{self, Completion, Outcome};
use crate::common::{self, ids, js_arr, js_str, truncate_utf16};
use crate::linkify::linkify;
use pa_client_core::OpenMatrix;
use pa_client_core::app::AppControl;

/// Log lines kept.
pub const LOG_MAX_LINES: usize = 120;
/// Sent lines remembered for ↑/↓.
pub const HISTORY_MAX: usize = 100;
/// The input's cap (UTF-16 units; the server re-truncates).
pub const INPUT_MAX: usize = 200;
/// Activity keeps the panel opaque this long.
pub const ACTIVE_MS: f64 = 8000.0;
/// Opacity while idle.
pub const IDLE_OPACITY: f32 = 0.1;
pub const PLACEHOLDER: &str = "Press Enter to chat\u{2026}";
const DEFAULT_WIDTH: f32 = 24.0 * tok::REM;
const DEFAULT_LOG_H: f32 = 13.0 * tok::REM;
const MIN_WIDTH: f32 = 220.0;
const MIN_LOG_H: f32 = 64.0;
/// Panels above the HUD strip start here (`--pa-hud-bottom`, 3.1 rem).
pub const HUD_BOTTOM: f32 = 3.1 * tok::REM;

/// One log line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub ts: String,
    pub from: String,
    pub text: String,
    pub system: bool,
}

/// The chat's state; everything but drawing is a pure function of what happened.
#[derive(Resource, Debug, Clone)]
pub struct ChatState {
    pub lines: VecDeque<Line>,
    pub input: String,
    pub history: Vec<String>,
    /// -1 = not browsing, else steps back from the newest.
    pub hist_idx: i32,
    pub draft: String,
    pub unread: bool,
    /// Monotonic ms until which the panel counts as active.
    pub active_until: f64,
    pub width: f32,
    pub log_height: f32,
    pub want_focus: bool,
    pub force_bottom: bool,
    /// Whether the panel was open at the last draw (for the open side effects).
    was_open: bool,
}

impl Default for ChatState {
    fn default() -> Self {
        ChatState {
            lines: VecDeque::new(),
            input: String::new(),
            history: Vec::new(),
            hist_idx: -1,
            draft: String::new(),
            unread: false,
            active_until: 0.0,
            width: DEFAULT_WIDTH,
            log_height: DEFAULT_LOG_H,
            want_focus: false,
            force_bottom: false,
            was_open: false,
        }
    }
}

impl ChatState {
    fn trim(&mut self) {
        while self.lines.len() > LOG_MAX_LINES {
            self.lines.pop_front();
        }
    }

    pub fn bump(&mut self, mono_ms: f64) {
        self.active_until = mono_ms + ACTIVE_MS;
    }

    /// A line somebody said; `ambient` (the world talking) never lights the unread dot.
    pub fn add_chat_line(&mut self, from: &str, text: &str, ts: String, ambient: bool, open: bool, mono_ms: f64) {
        self.lines.push_back(Line {
            ts,
            from: from.to_owned(),
            text: text.to_owned(),
            system: false,
        });
        self.trim();
        if !open && !ambient {
            self.unread = true;
        }
        self.bump(mono_ms);
    }

    /// An italic system line: always scrolls to the bottom, never lights the dot.
    pub fn add_system_line(&mut self, text: &str, ts: String, mono_ms: f64) {
        self.lines.push_back(Line {
            ts,
            from: String::new(),
            text: text.to_owned(),
            system: true,
        });
        self.trim();
        self.force_bottom = true;
        self.bump(mono_ms);
    }

    /// `pushHistory`: no consecutive duplicates, the oldest of 100 goes.
    pub fn push_history(&mut self, text: &str) {
        if self.history.last().map(String::as_str) != Some(text) {
            self.history.push(text.to_owned());
        }
        if self.history.len() > HISTORY_MAX {
            self.history.remove(0);
        }
        self.hist_idx = -1;
        self.draft.clear();
    }

    /// `navHistory`: -1 = ↑ (older, clamped), +1 = ↓ (newer; past the newest the draft returns).
    pub fn nav_history(&mut self, dir: i32) {
        if self.history.is_empty() {
            return;
        }
        let n = self.history.len() as i32;
        if dir < 0 {
            if self.hist_idx == -1 {
                self.draft = self.input.clone();
            }
            self.hist_idx = (self.hist_idx + 1).min(n - 1);
        } else {
            if self.hist_idx == -1 {
                return;
            }
            self.hist_idx -= 1;
        }
        self.input = if self.hist_idx == -1 {
            self.draft.clone()
        } else {
            self.history[(n - 1 - self.hist_idx) as usize].clone()
        };
        self.clamp_input();
    }

    pub fn clamp_input(&mut self) {
        let cut = truncate_utf16(&self.input, INPUT_MAX).len();
        self.input.truncate(cut);
    }

    /// Enter: the trimmed text (if any) goes to the history and is routed; the input clears.
    pub fn submit(&mut self, is_admin: bool, identity_known: bool) -> Option<Outcome> {
        let text = self.input.trim().to_owned();
        self.input.clear();
        self.hist_idx = -1;
        if text.is_empty() {
            return None;
        }
        self.push_history(&text);
        Some(commands::route(&text, is_admin, identity_known))
    }

    /// TAB.
    pub fn autocomplete(&mut self, is_admin: bool, mono_ms: f64) {
        match commands::complete(&self.input, is_admin) {
            Completion::Nothing => {}
            Completion::Input(s) => self.input = s,
            Completion::List(s) => self.add_system_line(&s, common::local_hhmm(common::epoch_ms()), mono_ms),
        }
    }

    pub fn opacity_target(&self, mono_ms: f64, hot: bool) -> f32 {
        if hot || mono_ms < self.active_until {
            1.0
        } else {
            IDLE_OPACITY
        }
    }
}

/// A line's `HH:MM`: its own `at` when it is a usable epoch time, else now.
pub fn stamp(at: Option<f64>) -> String {
    let t = at
        .filter(|a| a.is_finite() && *a > 0.0 && *a <= 8.64e15)
        .unwrap_or_else(common::epoch_ms);
    common::local_hhmm(t)
}

// --- bubbles -------------------------------------------------------------------------------------

/// Where a bubble hangs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    /// Over a character (engine id). (Furniture speech bubbles are pa-ui-panels'.)
    Character(i32),
}

/// One speech bubble.
#[derive(Debug, Clone, PartialEq)]
pub struct Bubble {
    pub text: String,
    pub until_ms: f64,
}

/// One bubble per anchor (`c:<id>`); a new line replaces the old.
#[derive(Resource, Default, Debug)]
pub struct Bubbles(pub HashMap<String, (Anchor, Bubble)>);

/// Text cut to 120 characters (`slice(0, 119) + '…'`).
pub fn bubble_text(text: &str) -> String {
    let n = text.chars().count();
    if n > 120 {
        format!("{}\u{2026}", text.chars().take(119).collect::<String>())
    } else {
        text.to_owned()
    }
}

/// `clamp(2500 + 55 * len, 5000, 12000)` ms.
pub fn bubble_ms(text: &str) -> f64 {
    (2500.0 + 55.0 * text.chars().count() as f64).clamp(5000.0, 12000.0)
}

impl Bubbles {
    pub fn say(&mut self, anchor: Anchor, text: &str, now_ms: f64) {
        let key = match anchor {
            Anchor::Character(id) => format!("c:{id}"),
        };
        let text = bubble_text(text);
        let until_ms = now_ms + bubble_ms(&text);
        self.0.insert(key, (anchor, Bubble { text, until_ms }));
    }
}

// --- plugin --------------------------------------------------------------------------------------

pub struct ChatPlugin;

impl Plugin for ChatPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChatState>()
            .init_resource::<Bubbles>()
            .add_systems(Update, (reset_on_zone_change, receive).chain())
            .add_systems(EguiPrimaryContextPass, (draw_chat, draw_bubbles));
    }
}

fn mono_ms(time: &Time<Real>) -> f64 {
    time.elapsed_secs_f64() * 1000.0
}

/// A new zone is a new room: the log starts empty and the panel hidden (ui.md §3.5).
fn reset_on_zone_change(
    zone: Res<ZoneData>,
    mut last: Local<Option<String>>,
    mut chat: ResMut<ChatState>,
    mut bubbles: ResMut<Bubbles>,
    mut panels: ResMut<Panels>,
) {
    if !zone.is_changed() || zone.zone.is_none() || *last == zone.zone {
        return;
    }
    if last.is_some() {
        let keep = (chat.history.clone(), chat.width, chat.log_height);
        *chat = ChatState {
            history: keep.0,
            width: keep.1,
            log_height: keep.2,
            ..default()
        };
        bubbles.0.clear();
        panels.close(ids::CHAT);
        panels.close(ids::ONLINE);
    }
    last.clone_from(&zone.zone);
}

fn receive(
    mut rx: MessageReader<ServerMsg>,
    mut chat: ResMut<ChatState>,
    mut bubbles: ResMut<Bubbles>,
    panels: Res<Panels>,
    time: Res<Time<Real>>,
) {
    let now = mono_ms(&time);
    let open = panels.is_open(ids::CHAT);
    for m in rx.read() {
        match m.ty.as_str() {
            "chat" => {
                let from = js_str(&m.body, "from");
                let text = js_str(&m.body, "text");
                let at = m.body.get("at").and_then(Value::as_f64);
                chat.add_chat_line(&from, &text, stamp(at), false, open, now);
                if let Some(id) = m.body.get("id").and_then(Value::as_f64) {
                    bubbles.say(Anchor::Character(id as i32), &text, now);
                }
            }
            "chatHistory" => {
                for l in js_arr(&m.body, "messages") {
                    let from = js_str(l, "from");
                    let from = if from.is_empty() { "?".to_owned() } else { from };
                    let ambient = l.get("ambient").and_then(Value::as_bool).unwrap_or(false);
                    let at = l.get("at").and_then(Value::as_f64);
                    chat.add_chat_line(&from, &js_str(l, "text"), stamp(at), ambient, open, now);
                }
            }
            "system" => {
                let text = js_str(&m.body, "text");
                chat.add_system_line(&text, stamp(None), now);
            }
            "furnitureSay" => {
                let (Some(col), Some(row)) = (
                    m.body.get("col").and_then(Value::as_f64),
                    m.body.get("row").and_then(Value::as_f64),
                ) else {
                    continue;
                };
                let Some(text) = m.body.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) else {
                    continue;
                };
                let from = m.body.get("from").and_then(Value::as_str).map(str::trim).unwrap_or("");
                let from = if from.is_empty() {
                    "Talking object".to_owned()
                } else {
                    from.chars().take(32).collect()
                };
                // The bubble over the piece is pa-ui-panels'; the ambient line is ours.
                let _ = (col, row);
                chat.add_chat_line(&from, text, stamp(None), true, open, now);
            }
            _ => {}
        }
    }
}

fn consume(ctx: &egui::Context, k: Key) -> bool {
    ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k))
}

fn input_id() -> Id {
    Id::new("pa-social/chat-input")
}

#[allow(clippy::too_many_arguments)]
fn draw_chat(
    mut contexts: EguiContexts,
    mut chat: ResMut<ChatState>,
    mut panels: ResMut<Panels>,
    mut outbox: ResMut<Outbox>,
    mut reload: MessageWriter<AppControl>,
    mut matrix: MessageWriter<OpenMatrix>,
    viewer: Res<Viewer>,
    focus: Res<UiFocus>,
    docks: Res<pa_client_core::Docks>,
    probe_docks: Res<pa_client_core::ProbeDocks>,
    time: Res<Time<Real>>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let now = mono_ms(&time);
    let is_admin = viewer.is_admin;
    let identity_known = !viewer.user_id.is_empty();
    let input_id = input_id();
    let had_focus = ctx.memory(|m| m.has_focus(input_id));

    // Enter anywhere (no field focused) opens the chat and puts the cursor in it.
    if !had_focus && !focus.keyboard && !ctx.egui_wants_keyboard_input() && consume(ctx, Key::Enter) {
        panels.open(ids::CHAT);
        chat.want_focus = true;
    }
    let open = panels.is_open(ids::CHAT);
    if open && !chat.was_open {
        chat.unread = false;
        chat.want_focus = true;
        chat.bump(now);
    }
    chat.was_open = open;
    if !open {
        return Ok(());
    }

    let mut outcomes = Vec::new();
    if had_focus {
        if consume(ctx, Key::Enter) {
            outcomes.extend(chat.submit(is_admin, identity_known));
        }
        if consume(ctx, Key::ArrowUp) {
            chat.nav_history(-1);
        }
        if consume(ctx, Key::ArrowDown) {
            chat.nav_history(1);
        }
        if consume(ctx, Key::Tab) {
            chat.autocomplete(is_admin, now);
        }
        if consume(ctx, Key::Escape) {
            chat.input.clear();
            chat.hist_idx = -1;
            ctx.memory_mut(|m| m.surrender_focus(input_id));
        }
        if ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)))
        }) {
            chat.bump(now);
        }
    }

    let screen = ctx.content_rect();
    let width = chat.width.clamp(MIN_WIDTH, (screen.width() * 0.9).max(MIN_WIDTH));
    let log_h = chat.log_height.clamp(MIN_LOG_H, (screen.height() * 0.8).max(MIN_LOG_H));
    let hover_id = Id::new("pa-social/chat-hover");
    let was_hot: bool = ctx.data(|d| d.get_temp(hover_id)).unwrap_or(false);
    let target = chat.opacity_target(now, was_hot || had_focus);
    let opacity = ctx.animate_value_with_time(Id::new("pa-social/chat-fade"), target, 0.8);
    if now < chat.active_until {
        ctx.request_repaint_after(std::time::Duration::from_millis((chat.active_until - now) as u64 + 1));
    }

    let mut close = false;
    let mut grip_delta = Vec2::ZERO;
    let force_bottom = std::mem::take(&mut chat.force_bottom);
    let want_focus = std::mem::take(&mut chat.want_focus);
    let area = egui::Area::new(Id::new("pa-social/chat"))
        .order(Order::Middle)
        .anchor(Align2::LEFT_BOTTOM, Vec2::new(0.5 * tok::REM + probe_docks.0.unwrap_or(*docks).left, -HUD_BOTTOM))
        .show(ctx, |ui| {
            ui.set_opacity(opacity.max(0.0));
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.35 * tok::REM;
            // #pa-chatlog: 2 px border, 0.45 rem x 0.6 rem padding (content-box), 0.45 rem corners.
            let log = Frame::new()
                .fill(Color32::from_rgba_unmultiplied(28, 26, 25, 184))
                .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                .corner_radius(CornerRadius::same(tok::BAR_RADIUS))
                .inner_margin(Margin::symmetric((0.6 * tok::REM) as i8, (0.45 * tok::REM) as i8))
                .show(ui, |ui| {
                    ui.set_width(width - 2.0 * (0.6 * tok::REM + tok::BORDER_W));
                    ui.set_height(log_h);
                    egui::ScrollArea::vertical()
                        .id_salt("pa-social/chat-log")
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add_space(3.0);
                            for l in &chat.lines {
                                line(ui, l);
                            }
                            if force_bottom {
                                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                            }
                        });
                });
            let log_rect = log.response.rect;
            kit::paint_bevel(ui, log_rect, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, tok::BAR_RADIUS);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.35 * tok::REM;
                // The close chip is 1.7 rem wide and as tall as the input; the input takes the rest.
                let chip_w = 1.7 * tok::REM;
                let input_w = width - chip_w - 0.35 * tok::REM;
                let font = egui::FontId::proportional(1.05 * tok::REM);
                // #pa-chatinput: 2 px border, 0.5 rem x 0.7 rem padding, 0.35 rem corners, bevel.
                let boxed = Frame::new()
                    .fill(tok::INSET)
                    .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                    .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
                    .inner_margin(Margin::symmetric((0.7 * tok::REM) as i8, (0.5 * tok::REM) as i8))
                    .show(ui, |ui| {
                        ui.set_width(input_w - 2.0 * (0.7 * tok::REM + tok::BORDER_W));
                        ui.set_height(1.05 * tok::REM);
                        ui.add(
                            egui::TextEdit::singleline(&mut chat.input)
                                .id(input_id)
                                .hint_text(RichText::new(PLACEHOLDER).size(1.05 * tok::REM).color(tok::DIM))
                                .desired_width(f32::INFINITY)
                                .frame(egui::Frame::NONE)
                                .font(font)
                                .margin(Margin::ZERO),
                        )
                    });
                kit::paint_bevel(ui, boxed.response.rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::BUTTON_RADIUS);
                let r = boxed.inner;
                if ctx.memory(|m| m.has_focus(input_id)) {
                    // The browser's focus ring: 1 px of white just outside the border, following its
                    // corners. Painted past the area's own clip, which ends at the field's edge.
                    ui.painter().with_clip_rect(ctx.content_rect()).rect_stroke(
                        boxed.response.rect,
                        CornerRadius::same(tok::BUTTON_RADIUS),
                        Stroke::new(1.0, Color32::WHITE),
                        egui::StrokeKind::Outside,
                    );
                }
                if want_focus {
                    r.request_focus();
                }
                let h = boxed.response.rect.height();
                if kit::close_button_sized(ui, Vec2::new(chip_w, h)).on_hover_text("Close chat").clicked() {
                    close = true;
                }
            });
            // The resize grip on the box's top-right corner: right = wider, up = taller.
            let g = 1.1 * tok::REM;
            let grip = egui::Rect::from_min_size(egui::pos2(log_rect.right() - g, log_rect.top()), Vec2::splat(g));
            let r = ui.interact(grip, Id::new("pa-social/chat-grip"), Sense::drag());
            let hot = r.hovered() || r.dragged();
            if hot {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeNeSw);
            }
            let c = if hot { tok::LINK } else { tok::DIM };
            let (x, y) = (grip.right() - 3.0, grip.top() + 3.0);
            ui.painter().line_segment(
                [egui::pos2(grip.left() + 3.0, y), egui::pos2(x, y)],
                Stroke::new(2.0, c),
            );
            ui.painter().line_segment(
                [egui::pos2(x, y), egui::pos2(x, grip.bottom() - 3.0)],
                Stroke::new(2.0, c),
            );
            if r.dragged() {
                grip_delta = r.drag_delta();
            }
        });
    if grip_delta != Vec2::ZERO {
        chat.width = (chat.width + grip_delta.x).clamp(MIN_WIDTH, screen.width() * 0.9);
        chat.log_height = (chat.log_height - grip_delta.y).clamp(MIN_LOG_H, screen.height() * 0.8);
        chat.bump(now);
    }
    let hot = area.response.contains_pointer();
    if hot != was_hot {
        ctx.data_mut(|d| d.insert_temp(hover_id, hot));
    }
    if hot {
        chat.bump(now);
    }
    chat.clamp_input();
    if ctx.memory(|m| m.has_focus(input_id)) {
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                input_id,
                egui::EventFilter {
                    tab: true,
                    escape: true,
                    horizontal_arrows: false,
                    vertical_arrows: true,
                },
            )
        });
    }
    if close {
        panels.close(ids::CHAT);
    }

    for o in outcomes {
        match o {
            Outcome::Chat(text) => outbox.send("chat", json!({ "text": text })),
            Outcome::Command { name, args } => outbox.send("command", json!({ "name": name, "args": args })),
            Outcome::System(s) => chat.add_system_line(&s, stamp(None), now),
            Outcome::OpenAdmin => panels.open(ids::ADMIN),
            Outcome::Reload => {
                chat.add_system_line("Reloading\u{2026}", stamp(None), now);
                reload.write(AppControl::Reload);
            }
            // The comms UI reads the target (`/matrix @user:server` opens that direct chat).
            Outcome::OpenMatrix(target) => {
                matrix.write(OpenMatrix { target });
                panels.open(ids::MATRIX);
            }
        }
    }
    Ok(())
}

/// Pixels the stamp sits below a centred one, measured against the original's ink rows.
const STAMP_DROP: f32 = -2.0;

/// One log line: `HH:MM`, bold `from:`, the linkified text — or an italic system line.
fn line(ui: &mut egui::Ui, l: &Line) {
    // `#pa-chatlog`: 1 rem type, 1.35 line height; the stamp is .82 em; a system line is italic muted.
    let size = tok::REM;
    // The 1.35 line height is the galley's own row pitch: a long entry wraps INSIDE one label, where
    // the row gap of the layout does not reach.
    let lh = Some(1.35 * size);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
        // The stamp is an inline span at .82 em: it shares the message's BASELINE, which sits lower in
        // the line box than a smaller font centred on its own would put it.
        {
            let galley = ui.painter().layout_no_wrap(format!("{} ", l.ts), egui::FontId::proportional(0.82 * size), tok::DIM);
            let line_h = 1.35 * size;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(galley.size().x, line_h), egui::Sense::hover());
            let dy = (line_h - galley.size().y) / 2.0 + STAMP_DROP;
            ui.painter().galley(egui::pos2(rect.left(), (rect.top() + dy).round()), galley, tok::DIM);
        }
        if l.system {
            ui.add(egui::Label::new(RichText::new(&l.text).italics().size(size).color(tok::MUTED).line_height(lh)).wrap());
            return;
        }
        ui.label(
            RichText::new(format!("{}: ", l.from))
                .strong()
                .size(size)
                .color(tok::LINK)
                .line_height(lh),
        );
        for seg in linkify(&l.text) {
            match seg.link {
                Some(url) => {
                    ui.hyperlink_to(RichText::new(seg.text).size(size).color(tok::LINK).underline().line_height(lh), url);
                }
                None => {
                    ui.add(egui::Label::new(RichText::new(seg.text).size(size).color(tok::TEXT).line_height(lh)).wrap());
                }
            }
        }
    });
}

/// Bubble surface and text (`#f7f5f2` on `#181614`).
const BUBBLE_FILL: Color32 = Color32::from_rgb(0xf7, 0xf5, 0xf2);
const BUBBLE_TEXT: Color32 = Color32::from_rgb(0x18, 0x16, 0x14);

#[allow(clippy::too_many_arguments)]
fn draw_bubbles(
    mut contexts: EguiContexts,
    mut bubbles: ResMut<Bubbles>,
    time: Res<Time<Real>>,
    pawns: Query<(&Pawn, &PawnPos)>,
    cams: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
) -> Result {
    if bubbles.0.is_empty() {
        return Ok(());
    }
    let now = mono_ms(&time);
    let ctx = contexts.ctx_mut()?;
    let Ok((cam, cam_t)) = cams.single() else { return Ok(()) };
    let mut gone = Vec::new();
    for (key, (anchor, b)) in &bubbles.0 {
        if now >= b.until_ms {
            gone.push(key.clone());
            continue;
        }
        // World pixels, y down (the engine's frame).
        let world = match *anchor {
            Anchor::Character(id) => match pawns.iter().find(|(p, _)| p.id == id) {
                Some((p, pos)) => {
                    let sit = if p.state.eq_ignore_ascii_case("type") { 6.0 } else { 0.0 };
                    Vec2::new(pos.0.x, pos.0.y + sit - 32.0)
                }
                None => {
                    gone.push(key.clone());
                    continue;
                }
            },
        };
        let Ok(screen) = cam.world_to_viewport(cam_t, Vec3::new(world.x, -world.y, 0.0)) else {
            continue;
        };
        ctx.request_repaint_after(std::time::Duration::from_millis((b.until_ms - now) as u64 + 1));
        egui::Area::new(Id::new(("pa-social/bubble", key.as_str())))
            .order(Order::Background)
            .interactable(false)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(screen.x, screen.y - 4.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(BUBBLE_FILL)
                    .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(7, 4))
                    .show(ui, |ui| {
                        ui.set_max_width(14.0 * tok::REM);
                        ui.add(egui::Label::new(RichText::new(&b.text).size(13.0).color(BUBBLE_TEXT)).wrap());
                    });
            });
    }
    for k in gone {
        bubbles.0.remove(&k);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_is_capped_and_unread_rules() {
        let mut c = ChatState::default();
        for i in 0..130 {
            c.add_chat_line("a", &i.to_string(), "00:00".into(), true, false, 0.0);
        }
        assert_eq!(c.lines.len(), LOG_MAX_LINES);
        assert_eq!(c.lines.front().unwrap().text, "10");
        assert!(!c.unread, "ambient lines never light the dot");
        c.add_system_line("sys", "00:00".into(), 0.0);
        assert!(!c.unread);
        c.add_chat_line("a", "x", "00:00".into(), false, true, 0.0);
        assert!(!c.unread, "an open panel does not light the dot");
        c.add_chat_line("a", "x", "00:00".into(), false, false, 0.0);
        assert!(c.unread);
    }

    #[test]
    fn history_navigation_restores_the_draft() {
        let mut c = ChatState::default();
        c.push_history("one");
        c.push_history("two");
        c.push_history("two");
        assert_eq!(c.history, ["one", "two"]);
        c.input = "draft".into();
        c.nav_history(-1);
        assert_eq!(c.input, "two");
        c.nav_history(-1);
        assert_eq!(c.input, "one");
        c.nav_history(-1);
        assert_eq!(c.input, "one", "clamped at the oldest");
        c.nav_history(1);
        assert_eq!(c.input, "two");
        c.nav_history(1);
        assert_eq!(c.input, "draft");
        c.nav_history(1);
        assert_eq!(c.input, "draft", "ignored when not browsing");
    }

    #[test]
    fn history_is_capped() {
        let mut c = ChatState::default();
        for i in 0..105 {
            c.push_history(&i.to_string());
        }
        assert_eq!(c.history.len(), HISTORY_MAX);
        assert_eq!(c.history[0], "5");
    }

    #[test]
    fn submit_routes_and_clears() {
        let mut c = ChatState {
            input: "  hi  ".into(),
            ..default()
        };
        assert_eq!(c.submit(false, true), Some(Outcome::Chat("hi".into())));
        assert!(c.input.is_empty());
        c.input = "   ".into();
        assert_eq!(c.submit(false, true), None);
        assert_eq!(c.history, ["hi"]);
    }

    #[test]
    fn input_cap_is_utf16() {
        let mut c = ChatState {
            input: "\u{1F600}".repeat(150),
            ..default()
        };
        c.clamp_input();
        assert_eq!(c.input.chars().count(), 100);
    }

    #[test]
    fn bubble_rules() {
        assert_eq!(bubble_ms("hi"), 5000.0);
        assert_eq!(bubble_ms(&"x".repeat(300)), 12000.0);
        assert_eq!(bubble_ms(&"x".repeat(100)), 8000.0);
        let long = "y".repeat(130);
        let t = bubble_text(&long);
        assert_eq!(t.chars().count(), 120);
        assert!(t.ends_with('\u{2026}'));
        let mut b = Bubbles::default();
        b.say(Anchor::Character(3), "a", 0.0);
        b.say(Anchor::Character(3), "b", 0.0);
        assert_eq!(b.0.len(), 1, "a new line replaces the old");
    }

    #[test]
    fn opacity_fades_when_idle() {
        let mut c = ChatState::default();
        c.bump(0.0);
        assert_eq!(c.opacity_target(7999.0, false), 1.0);
        assert_eq!(c.opacity_target(8001.0, false), IDLE_OPACITY);
        assert_eq!(c.opacity_target(8001.0, true), 1.0);
    }
}
