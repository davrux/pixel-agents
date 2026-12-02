//! The dialogs the menus open, and what happens when one is answered.
//!
//! The kit's dialog primitives write their answer to an [`Outcome`] slot when they close. A view
//! cannot wait for that, so each one is queued here with the [`Then`] that says what its answer
//! means, and [`Dialogs::poll`] hands back the ones that were answered. Panel dialogs (zone
//! settings, zone admins) draw from state shared with [`crate::MenuState`] and push their intents
//! into the [`Outbox`], which the next `TopBar::show` drains into its result.

use std::sync::{Arc, Mutex};

use egui::{Align, Layout, Pos2, Rect, Sense, Ui, vec2};
use pa_kit::dialogs::{self, DialogOpts, DialogResult, Outcome};
use pa_kit::tokens::*;
use pa_kit::{
    FieldLayout, KitIntent, Modal, ModalPolicy, ModalStack, RichText, TextField, UserTextOpts,
    house_label, user_text_ext,
};

use crate::Intent;
use crate::form::{self, BtnSpec};

/// Intents pushed from inside a dialog body (which only returns kit intents).
pub type Outbox = Arc<Mutex<Vec<Intent>>>;

/// What an answered dialog means.
#[derive(Debug, Clone, PartialEq)]
pub enum Then {
    /// `Delete zone "<label>" and its layouts?` for this zone.
    DeleteZone(String),
    /// `Rename zone "<label>":` for this zone.
    RenameZone(String),
    /// The invitee's answer for this zone.
    InviteJoin(String),
    /// `Regenerate your agent token?`
    RegenerateToken,
    /// `Disconnect <label> from this account?`
    SsoDisconnect,
    /// The two-factor form of this step.
    Totp(TotpStep),
    /// The recovery codes dialog (the codes, for `Copy and close`).
    RecoveryCodes(Vec<String>),
    /// `Name for the new template:`.
    TemplateName,
    /// `Update to <version>?`.
    UpdateConfirm,
    /// `Disconnect and connect to a different server?`.
    ChangeServer,
    /// `Log out`, no question asked in the original beyond the sign-out flow: the app confirms.
    Info,
}

/// The three two-factor flows that ask for a code and a password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TotpStep {
    /// Enrolment: scan, then code and password.
    Setup,
    /// `Turn off`.
    Off,
    /// `New recovery codes`.
    Codes,
}

/// The queue.
#[derive(Default)]
pub struct Dialogs {
    /// The modal stack the menus draw (the app draws no other for these).
    pub stack: ModalStack,
    /// Intents pushed from panel dialogs.
    pub outbox: Outbox,
    pending: Vec<(Outcome, Then)>,
}

impl std::fmt::Debug for Dialogs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dialogs")
            .field("open", &self.stack.len())
            .field("pending", &self.pending.len())
            .finish()
    }
}

impl Dialogs {
    /// `confirmDialog(message, {confirmLabel, danger})`.
    pub fn confirm(&mut self, title: &str, message: &str, ok: &str, danger: bool, then: Then) {
        let o = dialogs::outcome();
        self.stack
            .push(dialogs::confirm(title, message, ok, danger, o.clone()));
        self.pending.push((o, then));
    }

    /// `confirmDialog` with a custom cancel label (`Copy and close` / `Close`).
    pub fn confirm_labels(
        &mut self,
        title: &str,
        message: &str,
        ok: &str,
        cancel: &str,
        then: Then,
    ) {
        let o = dialogs::outcome();
        let opts = DialogOpts {
            ok_label: Some(ok.to_owned()),
            cancel_label: Some(cancel.to_owned()),
            ..DialogOpts::default()
        };
        self.stack.push(dialogs::build(
            dialogs::DialogKind::Confirm,
            title,
            message,
            opts,
            o.clone(),
        ));
        self.pending.push((o, then));
    }

    /// `promptDialog(label, initial, {maxLength})`.
    pub fn prompt(
        &mut self,
        title: &str,
        label: &str,
        initial: &str,
        max: usize,
        ok: Option<&str>,
        then: Then,
    ) {
        let o = dialogs::outcome();
        let opts = DialogOpts {
            max_utf16: Some(max),
            ok_label: ok.map(str::to_owned),
            ..DialogOpts::default()
        };
        self.stack.push(dialogs::build(
            dialogs::DialogKind::Prompt {
                initial: initial.to_owned(),
            },
            title,
            label,
            opts,
            o.clone(),
        ));
        self.pending.push((o, then));
    }

    /// `alertDialog(message)`; nobody waits for the answer.
    pub fn alert(&mut self, title: &str, message: &str) {
        self.stack
            .push(dialogs::alert(title, message, dialogs::outcome()));
    }

    /// Queues a modal of our own that writes to `outcome`.
    pub fn modal(&mut self, m: Box<dyn Modal>, outcome: Outcome, then: Then) {
        self.stack.push(m);
        self.pending.push((outcome, then));
    }

    /// Anything open (the outside-click rule does not apply under a dialog).
    pub fn is_open(&self) -> bool {
        self.stack.is_open()
    }

    /// The answered ones, oldest first.
    pub fn poll(&mut self) -> Vec<(Then, DialogResult)> {
        let mut done = Vec::new();
        let mut keep = Vec::new();
        for (o, then) in self.pending.drain(..) {
            let r = o.lock().unwrap_or_else(|e| e.into_inner()).take();
            match r {
                Some(r) => done.push((then, r)),
                None => keep.push((o, then)),
            }
        }
        self.pending = keep;
        done
    }

    /// Takes what panel dialogs asked for.
    pub fn drain_outbox(&self) -> Vec<Intent> {
        std::mem::take(&mut *self.outbox.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The QR picture of a setup: modules of the `otpauth://` URI, drawn as rectangles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Qr {
    width: usize,
    dark: Vec<bool>,
}

impl Qr {
    /// Encodes `uri`; `None` when it does not fit a QR code or is empty.
    pub fn new(uri: &str) -> Option<Qr> {
        if uri.is_empty() {
            return None;
        }
        let code = qrcode::QrCode::new(uri.as_bytes()).ok()?;
        let width = code.width();
        let dark = code
            .to_colors()
            .into_iter()
            .map(|c| c == qrcode::Color::Dark)
            .collect();
        Some(Qr { width, dark })
    }
    /// Modules per side (without the quiet zone).
    pub fn width(&self) -> usize {
        self.width
    }
    /// Whether module (x, y) is dark.
    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        self.dark.get(y * self.width + x).copied().unwrap_or(false)
    }
}

/// The secret in groups of four: `replace(/(.{4})/g, '$1 ').trim()`.
pub fn group_secret(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    let mut out = String::new();
    for chunk in chars.chunks(4) {
        out.extend(chunk);
        if chunk.len() == 4 {
            out.push(' ');
        }
    }
    out.trim().to_owned()
}

/// What goes above a two-factor form's fields.
#[derive(Debug, Clone)]
pub struct TotpExtra {
    /// The picture.
    pub qr: Option<Qr>,
    /// The key, as typed under it.
    pub secret: String,
}

/// The two-factor form: a message, an error line, optionally the QR, a Code and a Password field.
pub struct TotpForm {
    message: String,
    error: Option<String>,
    ok_label: String,
    danger: bool,
    code_placeholder: &'static str,
    extra: Option<TotpExtra>,
    code: String,
    password: String,
    outcome: Outcome,
    ids: [egui::Id; 2],
    pending_focus: bool,
}

impl TotpForm {
    /// Builds the modal and its outcome.
    pub fn build(
        message: &str,
        ok_label: &str,
        danger: bool,
        code_placeholder: &'static str,
        error: Option<String>,
        extra: Option<TotpExtra>,
    ) -> (Box<dyn Modal>, Outcome) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let outcome = dialogs::outcome();
        let m = TotpForm {
            message: message.to_owned(),
            error,
            ok_label: ok_label.to_owned(),
            danger,
            code_placeholder,
            extra,
            code: String::new(),
            password: String::new(),
            outcome: outcome.clone(),
            ids: [
                egui::Id::unique(("pa-ui-menus/totp-code", n)),
                egui::Id::unique(("pa-ui-menus/totp-password", n)),
            ],
            pending_focus: true,
        };
        (Box::new(m), outcome)
    }

    fn set(&self, r: DialogResult) {
        *self.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
    }
}

impl Modal for TotpForm {
    fn title(&self) -> String {
        "Two-factor sign-in".to_owned()
    }
    fn policy(&self) -> ModalPolicy {
        ModalPolicy::DIALOG
    }
    fn submit(&mut self, _out: &mut Vec<KitIntent>) -> bool {
        self.set(DialogResult::Ok(vec![
            self.code.clone(),
            self.password.clone(),
        ]));
        true
    }
    fn cancel(&mut self) {
        self.set(DialogResult::Cancel);
    }
    fn show(&mut self, ui: &mut Ui, out: &mut Vec<KitIntent>) -> bool {
        ui.set_width(self.max_width());
        // Every gap below is a margin the original states; none comes from the layout.
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut sink = Vec::new();
        user_text_ext(
            ui,
            &RichText::plain(&self.message),
            &UserTextOpts {
                size: 21.0,
                line_height: 29.4,
                ..UserTextOpts::default()
            },
            out,
        );
        ui.add_space(REM);
        if let Some(e) = &self.error {
            user_text_ext(
                ui,
                &RichText::plain(e),
                &UserTextOpts {
                    size: 21.0,
                    line_height: 29.4,
                    color: pa_kit::ERROR_TEXT,
                    ..UserTextOpts::default()
                },
                &mut sink,
            );
            ui.add_space(REM);
        }
        if let Some(x) = &self.extra {
            let side = 200.0;
            ui.vertical_centered(|ui| {
                let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Image,
                        true,
                        "QR code for your authenticator app",
                    )
                });
                ui.painter()
                    .rect_filled(rect, 0.35 * REM, egui::Color32::WHITE);
                if let Some(q) = &x.qr {
                    // Four quiet modules on each side, as the format asks.
                    let n = q.width() + 8;
                    let m = (side / n as f32).floor().max(1.0);
                    let origin = rect.center() - vec2(m * n as f32 / 2.0, m * n as f32 / 2.0);
                    for y in 0..q.width() {
                        for xx in 0..q.width() {
                            if q.is_dark(xx, y) {
                                let p = origin + vec2((xx + 4) as f32 * m, (y + 4) as f32 * m);
                                ui.painter().rect_filled(
                                    Rect::from_min_size(Pos2::new(p.x, p.y), vec2(m, m)),
                                    0.0,
                                    egui::Color32::BLACK,
                                );
                            }
                        }
                    }
                }
            });
            // The image is inline, so it sits on the line's baseline, 4 px above the line's end,
            // and the key is 0.5 rem under that.
            ui.add_space(0.5 * REM + 4.0);
            let grouped = group_secret(&x.secret);
            // Selectable, so the key can be copied by hand; one line, centred in the dialog.
            ui.vertical_centered(|ui| {
                user_text_ext(
                    ui,
                    &RichText::plain(&grouped),
                    &UserTextOpts {
                        size: 16.0,
                        line_height: 16.0,
                        color: MUTED,
                        selectable: true,
                        wrap: false,
                        ..UserTextOpts::default()
                    },
                    out,
                );
            });
            ui.add_space(REM);
        }
        let mut focused = false;
        for (i, (label, value, password, placeholder, max)) in [
            (
                "Code",
                &mut self.code,
                false,
                self.code_placeholder,
                16usize,
            ),
            ("Password", &mut self.password, true, "", 128usize),
        ]
        .into_iter()
        .enumerate()
        {
            if self.pending_focus && i == 0 {
                ui.memory_mut(|m| m.request_focus(self.ids[0]));
            }
            ui.horizontal(|ui| {
                // `.field-row`: the input is 44 px tall and the row is exactly that.
                ui.set_min_height(44.0);
                let l = house_label(ui, label, 18.0, MUTED);
                let tf = TextField {
                    placeholder: placeholder.to_owned(),
                    max_utf16: Some(max),
                    password,
                    label: label.to_owned(),
                };
                let w = ui.available_width().max(60.0);
                let (resp, _) = tf.show_with(
                    ui,
                    value,
                    FieldLayout {
                        id: Some(self.ids[i]),
                        width: Some(w),
                    },
                );
                resp.labelled_by(l.id);
                if i == 0 && ui.memory(|m| m.has_focus(self.ids[0])) {
                    focused = true;
                }
            });
            ui.add_space(REM);
        }
        if self.pending_focus && focused {
            self.pending_focus = false;
        }
        let mut done = false;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.6 * REM;
            // The dialog's buttons: 1 rem type, padding 0.5 by 0.9 rem, so 44 px tall (a `.pa-b` is
            // smaller). Right to left, so the confirm button comes first.
            let ok = if self.danger {
                BtnSpec::DIALOG_DANGER
            } else {
                BtnSpec::DIALOG_OK
            };
            let ok_label = self.ok_label.clone();
            let w = form::dialog_button_width(ui, &ok_label);
            if form::button(ui, &ok_label, ok, Some(w), true).clicked() {
                done = self.submit(&mut Vec::new());
            }
            let w = form::dialog_button_width(ui, "Cancel");
            if form::button(ui, "Cancel", BtnSpec::DIALOG, Some(w), true).clicked() {
                self.cancel();
                done = true;
            }
        });
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_groups_of_four() {
        assert_eq!(group_secret("ABCDEFGHIJ"), "ABCD EFGH IJ");
        assert_eq!(group_secret("ABCDEFGH"), "ABCD EFGH");
        assert_eq!(group_secret(""), "");
    }

    #[test]
    fn qr_encodes_a_uri() {
        let q = Qr::new("otpauth://totp/x?secret=ABCD").unwrap();
        assert!(q.width() >= 21);
        // The finder pattern's corner module is always dark.
        assert!(q.is_dark(0, 0));
        assert!(Qr::new("").is_none());
    }
}
