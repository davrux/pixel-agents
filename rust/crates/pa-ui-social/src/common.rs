//! What every module of this crate shares: JSON readers with the TypeScript's coercions, the
//! panel ids, the popover and `paDialog` frames, the dialog primitives (`confirmDialog`,
//! `promptDialog`, `alertDialog`) and the status line.

use bevy::prelude::*;
use pa_client_core::egui::{
    self, Align2, Color32, CornerRadius, Frame, Id, Margin, Order, RichText, Sense, Stroke, Ui, Vec2,
};
use pa_client_core::kit::{self, Tone, tok};
use serde_json::Value;

/// Panel ids this crate draws, and the ones it opens for other areas (the [`Panels`] contract).
///
/// [`Panels`]: pa_client_core::Panels
pub mod ids {
    /// The chat box (bottom left).
    pub const CHAT: &str = "chat";
    /// The online list (bottom left, exclusive with chat).
    pub const ONLINE: &str = "online";
    /// 🚪 the zone quick-travel list.
    pub const ZONE: &str = "zone";
    /// 🌐 the Space panel (zone table).
    pub const SPACE: &str = "space";
    /// ☰ the menu panel.
    pub const MORE: &str = "more";
    /// ❓ the Controls panel.
    pub const HELP: &str = "help";
    // --- drawn by other areas, opened from here ---
    /// ⚙ Settings (pa-ui-panels).
    pub const SETTINGS: &str = "settings";
    /// 🔊 Audio popover (pa-ui-comms).
    pub const AUDIO: &str = "audio";
    /// 🎧 Mumble docked window (pa-ui-comms).
    pub const MUMBLE: &str = "mumble";
    /// ✉ Matrix docked window (pa-ui-comms).
    pub const MATRIX: &str = "matrix";
    /// 🎨 Assets panel (pa-ui-admin).
    pub const ASSETS: &str = "assets";
    /// 🛡 Admin overlay (pa-ui-admin).
    pub const ADMIN: &str = "admin";
    /// ⏱ Time Clock popover (pa-ui-arcade).
    pub const TIME: &str = "time";

    /// The popovers of which exactly one is open (`MenuId` in `OfficeScene.setMenu`).
    pub const MENUS: &[&str] = &[AUDIO, ZONE, SPACE, ASSETS, TIME, MORE, SETTINGS, HELP];
}

/// The default zone (`DEFAULT_ZONE`).
pub const DEFAULT_ZONE: &str = "uponu";

/// Error text on a dark surface (`#f0a6a2`).
pub const ERR: Color32 = Color32::from_rgb(0xf0, 0xa6, 0xa2);
/// Separator lines (`#2c2a28`).
pub const SEPARATOR: Color32 = Color32::from_rgb(0x2c, 0x2a, 0x28);

// --- JSON with JavaScript's coercions -------------------------------------------------------------

/// `String(v ?? '')` for the shapes a server sends.
pub fn js_str(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => num_to_string(n.as_f64().unwrap_or(0.0)),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// `Number(v) || 0`.
pub fn js_num(v: &Value, key: &str) -> f64 {
    let n = match v.get(key) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    };
    if n.is_finite() { n } else { 0.0 }
}

/// A number as JavaScript prints it (integers without `.0`).
pub fn num_to_string(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// The array at `key`, or an empty slice.
pub fn js_arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// `cleanName(input, max)` (`shared/src/protocol.ts`): collapse whitespace, trim, cut to `max`
/// UTF-16 units (an astral character that would straddle the cut is dropped whole).
pub fn clean_name(input: &str, max: usize) -> String {
    let collapsed = input.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf16(&collapsed, max).to_owned()
}

/// The longest prefix of `s` that is at most `max` UTF-16 units.
pub fn truncate_utf16(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..i];
        }
    }
    s
}

/// `^[a-z0-9-]{1,32}$` — what a zone id looks like.
pub fn is_zone_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Wall-clock now in epoch ms (works in the browser too).
pub fn epoch_ms() -> f64 {
    chrono::Utc::now().timestamp_millis() as f64
}

/// Local `HH:MM` of an epoch time.
pub fn local_hhmm(epoch_ms: f64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(epoch_ms as i64) {
        chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t.format("%H:%M").to_string(),
        chrono::LocalResult::None => "--:--".into(),
    }
}

/// `new Date(ms).toLocaleDateString()` (en-US shape: `12/2/2026`).
pub fn local_date(epoch_ms: f64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(epoch_ms as i64) {
        chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t.format("%-m/%-d/%Y").to_string(),
        chrono::LocalResult::None => "Invalid Date".into(),
    }
}

/// `generatePassword()`: the one implementation, shared with the admin overlay.
pub use pa_client_core::widgets::{PASSWORD_ALPHABET, generate_password};

// --- the status line -----------------------------------------------------------------------------

/// The one status text (`#status`) in the menu bar. The last write stays.
#[derive(Resource, Debug, Clone)]
pub struct StatusLine(pub String);

impl Default for StatusLine {
    fn default() -> Self {
        StatusLine("connecting\u{2026}".into())
    }
}

// --- frames --------------------------------------------------------------------------------------

/// Which side of the screen a popover hangs from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

/// Top of a popover, below the menu bar (3.7 rem).
pub const POPOVER_TOP: f32 = 3.7 * tok::REM;
/// A popover's width (24 rem).
pub const POPOVER_W: f32 = 24.0 * tok::REM;

/// A `.pa-panel` popover hanging under the menu bar: head (title + ✕) and a scrolling body.
/// Clears `open` when its ✕ is pressed.
pub fn popover(ctx: &egui::Context, id: &str, title: &str, side: Side, open: &mut bool, body: impl FnOnce(&mut Ui)) {
    if !*open {
        return;
    }
    let screen = ctx.content_rect();
    let width = POPOVER_W.min(screen.width() - 1.5 * tok::REM).max(16.0 * tok::REM);
    let (anchor, off) = match side {
        Side::Left => (Align2::LEFT_TOP, Vec2::new(0.75 * tok::REM, POPOVER_TOP)),
        Side::Right => (Align2::RIGHT_TOP, Vec2::new(-0.75 * tok::REM, POPOVER_TOP)),
    };
    let max_h = (screen.height() - POPOVER_TOP - 1.0 * tok::REM).max(120.0);
    let mut close = false;
    egui::Area::new(Id::new(("pa-social-popover", id)))
        .order(Order::Middle)
        .anchor(anchor, off)
        .show(ctx, |ui| {
            let r = kit::panel_frame().show(ui, |ui| {
                ui.set_width(width);
                head(ui, title, &mut close, None);
                egui::ScrollArea::vertical()
                    .id_salt(("pa-social-popover-body", id))
                    .max_height(max_h - 3.0 * tok::REM)
                    .show(ui, |ui| {
                        Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.set_width(width - 24.0);
                            body(ui);
                        });
                    });
            });
            kit::paint_bevel(
                ui,
                r.response.rect,
                tok::PANEL_BEVEL_TOP,
                tok::PANEL_BEVEL_BOTTOM,
                tok::PANEL_RADIUS,
            );
        });
    if close {
        *open = false;
    }
}

/// `.pa-head`: title, ✕ (with an optional tooltip), and the rule under it.
pub fn head(ui: &mut Ui, title: &str, close: &mut bool, close_tip: Option<&str>) {
    let r = Frame::new().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(16.0).color(tok::TEXT_BRIGHT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut b = kit::close_button(ui);
                if let Some(t) = close_tip {
                    b = b.on_hover_text(t);
                }
                if b.clicked() {
                    *close = true;
                }
            });
        });
    });
    let rr = r.response.rect;
    ui.painter().line_segment(
        [rr.left_bottom(), rr.right_bottom()],
        Stroke::new(tok::BORDER_W, tok::BORDER),
    );
}

/// A dimmed, click-swallowing backdrop over the whole screen; returns whether it was clicked.
pub fn backdrop(ctx: &egui::Context, id: &str, order: Order) -> bool {
    let screen = ctx.content_rect();
    egui::Area::new(Id::new((id, "backdrop")))
        .order(order)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(140));
            ui.allocate_rect(screen, Sense::click()).clicked()
        })
        .inner
}

/// What happened to a `paDialog` this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DialogOutcome {
    /// ✕, Cancel, Escape or a backdrop click.
    pub cancelled: bool,
}

/// `openPaDialog`: a modal panel with a head (title + ✕), a body, and a footer of right-aligned
/// buttons that always ends in an automatic `Cancel`. `footer` draws the extra buttons (they
/// appear left of Cancel, right-to-left layout: draw them in reverse order).
pub fn pa_dialog(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    width: f32,
    body: impl FnOnce(&mut Ui),
    footer: impl FnOnce(&mut Ui),
) -> DialogOutcome {
    let mut out = DialogOutcome::default();
    if backdrop(ctx, id, Order::Foreground) {
        out.cancelled = true;
    }
    let mut close = false;
    egui::Window::new(title)
        .id(Id::new(("pa-social-dialog", id)))
        .order(Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(ctx, |ui| {
            ui.set_width(width);
            head(ui, title, &mut close, None);
            let max_h = ctx.content_rect().height() * 0.7;
            egui::ScrollArea::vertical()
                .id_salt((id, "body"))
                .max_height(max_h)
                .show(ui, |ui| {
                    Frame::new().inner_margin(Margin::same(14)).show(ui, |ui| {
                        ui.set_width(width - 28.0);
                        body(ui);
                    });
                });
            Frame::new()
                .inner_margin(Margin {
                    left: 14,
                    right: 14,
                    top: 0,
                    bottom: 12,
                })
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if kit::button(ui, "Cancel", Tone::Plain).clicked() {
                            close = true;
                        }
                        footer(ui);
                    });
                });
            kit::paint_bevel(
                ui,
                ui.min_rect(),
                tok::PANEL_BEVEL_TOP,
                tok::PANEL_BEVEL_BOTTOM,
                tok::PANEL_RADIUS,
            );
        });
    if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        out.cancelled = true;
    }
    out
}

/// A small muted group label (`.grouplbl`).
pub fn group_label(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text.to_uppercase()).size(11.5).color(tok::DIM));
}

/// A field label in a form (`.fld label`).
pub fn field_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(tok::MUTED));
}

/// A wrapped small line in a colour.
pub fn note(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(color)).wrap());
}

// --- dialog primitives ---------------------------------------------------------------------------

/// Who asked for a primitive, so the answer goes back to the right module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogTag {
    /// `Delete zone "<label>"…?` for this zone id.
    DeleteZone(String),
    /// `Rename zone "<label>":` for this zone id.
    RenameZone(String),
    /// A zone invite: accept or decline entry into this zone id.
    InviteRespond(String),
    /// The entry password for this zone id (`zoneJoinRefused` with `zone-locked`).
    ZonePassword(String),
    /// An alert nobody waits for.
    Notice,
}

/// One open primitive.
#[derive(Debug, Clone)]
pub struct Primitive {
    pub tag: DialogTag,
    pub message: String,
    pub confirm: String,
    /// `None` for an alert (a single button).
    pub cancel: Option<String>,
    pub danger: bool,
    /// `Some` for a prompt: the input's text and its UTF-16 cap.
    pub input: Option<(String, usize)>,
    /// The input is masked (a password prompt).
    pub masked: bool,
    focus_once: bool,
}

/// An answered primitive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub tag: DialogTag,
    pub confirmed: bool,
    /// The prompt's raw, untrimmed value.
    pub value: Option<String>,
}

/// The open primitives (all modal; several may be open, the newest on top) and their answers.
#[derive(Resource, Default, Debug)]
pub struct Primitives {
    pub open: Vec<Primitive>,
    pub answers: Vec<Answer>,
}

impl Primitives {
    /// `confirmDialog(message, {confirmLabel, danger})`.
    pub fn confirm(&mut self, tag: DialogTag, message: impl Into<String>, confirm: &str, danger: bool) {
        self.open.push(Primitive {
            tag,
            message: message.into(),
            confirm: confirm.into(),
            cancel: Some("Cancel".into()),
            danger,
            input: None,
            masked: false,
            focus_once: true,
        });
    }
    /// `alertDialog(message)`.
    pub fn alert(&mut self, message: impl Into<String>) {
        self.open.push(Primitive {
            tag: DialogTag::Notice,
            message: message.into(),
            confirm: "OK".into(),
            cancel: None,
            danger: false,
            input: None,
            masked: false,
            focus_once: true,
        });
    }
    /// `promptDialog(message, default, {maxLength})`.
    pub fn prompt(&mut self, tag: DialogTag, message: impl Into<String>, default: &str, max: usize) {
        self.open.push(Primitive {
            tag,
            message: message.into(),
            confirm: "OK".into(),
            cancel: Some("Cancel".into()),
            danger: false,
            input: Some((default.to_owned(), max)),
            masked: false,
            focus_once: true,
        });
    }
    /// `passwordPromptDialog(message)`: a masked input, confirm label `Enter`.
    pub fn password(&mut self, tag: DialogTag, message: impl Into<String>) {
        self.prompt(tag, message, "", 256);
        if let Some(p) = self.open.last_mut() {
            p.masked = true;
            p.confirm = "Enter".into();
        }
    }
    /// Take the answers for which `pick` is true.
    pub fn take(&mut self, pick: impl Fn(&DialogTag) -> bool) -> Vec<Answer> {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.answers)
            .into_iter()
            .partition(|a| pick(&a.tag));
        self.answers = rest;
        mine
    }
}

/// Draws the topmost primitive. Enter confirms (window-level, like the TS), Escape and the backdrop
/// cancel.
pub fn draw_primitives(mut contexts: bevy_egui::EguiContexts, mut prims: ResMut<Primitives>) -> Result {
    let ctx = contexts.ctx_mut()?;
    let Some(n) = prims.open.len().checked_sub(1) else {
        return Ok(());
    };
    let dismissed = backdrop(ctx, "pa-social-primitive", Order::Foreground);
    let mut result: Option<bool> = None;
    let p = &mut prims.open[n];
    egui::Window::new("pa-social-primitive")
        .id(Id::new(("pa-social-primitive", n)))
        .order(Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(ctx, |ui| {
            ui.set_width(22.0 * tok::REM);
            Frame::new().inner_margin(Margin::symmetric(18, 16)).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&p.message).size(15.5).color(tok::TEXT)).wrap());
                if let Some((value, max)) = &mut p.input {
                    ui.add_space(8.0);
                    let r = ui.add(
                        egui::TextEdit::singleline(value)
                            .password(p.masked)
                            .desired_width(ui.available_width())
                            .background_color(tok::DEEP_INSET)
                            .margin(Margin::symmetric(8, 6)),
                    );
                    let cut = truncate_utf16(value, *max).len();
                    value.truncate(cut);
                    if p.focus_once {
                        r.request_focus();
                        p.focus_once = false;
                    }
                }
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let tone = if p.danger { Tone::Danger } else { Tone::Primary };
                    if kit::button(ui, p.confirm.as_str(), tone).clicked() {
                        result = Some(true);
                    }
                    if let Some(c) = &p.cancel
                        && kit::button(ui, c.as_str(), Tone::Plain).clicked()
                    {
                        result = Some(false);
                    }
                });
            });
            kit::paint_bevel(
                ui,
                ui.min_rect(),
                tok::PANEL_BEVEL_TOP,
                tok::PANEL_BEVEL_BOTTOM,
                tok::PANEL_RADIUS,
            );
        });
    if result.is_none() {
        let (enter, esc) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if enter {
            result = Some(true);
        } else if esc || dismissed {
            // An alert's only button is its confirm; dismissing it is the same answer.
            result = Some(p.cancel.is_none());
        }
    }
    if let Some(ok) = result {
        let p = prims.open.pop().expect("open primitive");
        prims.answers.push(Answer {
            tag: p.tag,
            confirmed: ok,
            value: p.input.map(|(v, _)| v),
        });
    }
    Ok(())
}

/// Shared slot that keeps `paDialog`s one at a time (opening one closes the current).
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct DialogSlot(pub Option<&'static str>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_name_collapses_and_cuts() {
        assert_eq!(clean_name("  a   b\tc ", 32), "a b c");
        assert_eq!(clean_name("abcdef", 3), "abc");
        // An astral character straddling the cut is dropped whole.
        assert_eq!(clean_name("ab\u{1F600}", 3), "ab");
    }

    #[test]
    fn passwords() {
        assert_eq!(PASSWORD_ALPHABET.len(), 56);
        let p = generate_password();
        assert_eq!(p.len(), 12);
        assert!(p.bytes().all(|b| PASSWORD_ALPHABET.contains(&b)));
        assert_ne!(generate_password(), generate_password());
    }

    #[test]
    fn zone_ids() {
        assert!(is_zone_id("uponu"));
        assert!(is_zone_id("a-1"));
        assert!(!is_zone_id(""));
        assert!(!is_zone_id("Upper"));
        assert!(!is_zone_id(&"a".repeat(33)));
    }

    #[test]
    fn js_coercions() {
        let v = serde_json::json!({"a": 3.0, "b": "4", "c": true, "d": null, "e": "x"});
        assert_eq!(js_str(&v, "a"), "3");
        assert_eq!(js_num(&v, "b"), 4.0);
        assert_eq!(js_num(&v, "c"), 1.0);
        assert_eq!(js_num(&v, "d"), 0.0);
        assert_eq!(js_num(&v, "e"), 0.0);
        assert_eq!(js_str(&v, "missing"), "");
    }

    #[test]
    fn primitives_answer_routing() {
        let mut p = Primitives::default();
        p.answers.push(Answer {
            tag: DialogTag::DeleteZone("x".into()),
            confirmed: true,
            value: None,
        });
        p.answers.push(Answer {
            tag: DialogTag::Notice,
            confirmed: true,
            value: None,
        });
        let mine = p.take(|t| matches!(t, DialogTag::DeleteZone(_)));
        assert_eq!(mine.len(), 1);
        assert_eq!(p.answers.len(), 1);
    }
}
