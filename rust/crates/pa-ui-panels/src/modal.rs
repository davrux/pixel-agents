//! The dialog primitives of `ui/dialog.ts` (UI-68, ui.md §3.15): alert, confirm, prompt and form,
//! modal, centred over a dimmed backdrop, above every other layer.
//!
//! Immediate mode has no `await`, so a dialog carries a [`Tag`] saying what it was asked for, and
//! its answer is queued under that tag; the system that asked drains its own tags
//! ([`Modals::take`]). Rules kept from the TypeScript: Enter confirms (wherever the focus is),
//! Escape and a click on the backdrop cancel, footer buttons are right-aligned Cancel then
//! confirm, the message honours newlines, `error` sits above the fields in `#f6cdd4`, and a form
//! returns every field untrimmed.

use bevy::prelude::*;
use pa_client_core::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Sense, Vec2};
use pa_client_core::kit::{self, Tone, tok};

/// What a dialog was opened for — the key its answer comes back under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tag {
    /// A plain notice; nobody waits for it.
    Notice,
    RegenerateToken,
    TotpSetup,
    TotpOff,
    TotpCodes,
    RecoveryCodes(Vec<String>),
    SsoDisconnect,
    SaveTemplate,
    ChangeServer,
}

/// One form field (`FormField`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub label: &'static str,
    pub password: bool,
    pub placeholder: &'static str,
    pub max_len: usize,
}

/// A QR code to show above a form's fields (the TOTP enrolment).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Qr {
    pub width: usize,
    pub dark: Vec<bool>,
    /// The secret in groups of four, for typing in by hand.
    pub key: String,
}

impl Qr {
    /// Encode `text` (an `otpauth://` URI) at error-correction level M, as the server does.
    pub fn new(text: &str, secret: &str) -> Option<Qr> {
        let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M).ok()?;
        let width = code.width();
        let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
        Some(Qr {
            width,
            dark,
            key: group_key(secret),
        })
    }
}

/// `secret.replace(/(.{4})/g, '$1 ').trim()`.
pub fn group_key(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    chars
        .chunks(4)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Alert {
        ok: String,
    },
    Confirm {
        confirm: String,
        cancel: String,
        danger: bool,
    },
    Prompt {
        value: String,
        max_len: usize,
        confirm: String,
    },
    Form {
        fields: Vec<Field>,
        values: Vec<String>,
        error: Option<String>,
        confirm: String,
        danger: bool,
        qr: Option<Qr>,
    },
}

/// What came back.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Alert (always true) and confirm.
    Confirm(bool),
    /// Prompt: the raw value, or None when cancelled.
    Text(Option<String>),
    /// Form: `(name, value)` for every field, or None when cancelled.
    Form(Option<Vec<(String, String)>>),
}

impl Answer {
    pub fn yes(&self) -> bool {
        matches!(self, Answer::Confirm(true))
    }
    pub fn field<'a>(values: &'a [(String, String)], name: &str) -> &'a str {
        values.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v.as_str())
    }
}

struct Modal {
    id: u64,
    tag: Tag,
    message: String,
    kind: Kind,
    focused: bool,
}

/// The open dialogs (newest on top) and the answers not yet collected.
#[derive(Resource, Default)]
pub struct Modals {
    next: u64,
    open: Vec<Modal>,
    answers: Vec<(Tag, Answer)>,
}

impl Modals {
    pub fn alert(&mut self, message: impl Into<String>) {
        self.push(Tag::Notice, message, Kind::Alert { ok: "OK".into() });
    }
    pub fn confirm(&mut self, tag: Tag, message: impl Into<String>, confirm: &str, danger: bool) {
        self.confirm2(tag, message, confirm, "Cancel", danger);
    }
    pub fn confirm2(&mut self, tag: Tag, message: impl Into<String>, confirm: &str, cancel: &str, danger: bool) {
        self.push(
            tag,
            message,
            Kind::Confirm {
                confirm: confirm.into(),
                cancel: cancel.into(),
                danger,
            },
        );
    }
    pub fn prompt(&mut self, tag: Tag, message: impl Into<String>, value: &str, max_len: usize, confirm: &str) {
        self.push(
            tag,
            message,
            Kind::Prompt {
                value: value.into(),
                max_len,
                confirm: confirm.into(),
            },
        );
    }
    #[allow(clippy::too_many_arguments)]
    pub fn form(
        &mut self,
        tag: Tag,
        message: impl Into<String>,
        fields: Vec<Field>,
        confirm: &str,
        danger: bool,
        error: Option<String>,
        qr: Option<Qr>,
    ) {
        let values = vec![String::new(); fields.len()];
        self.push(
            tag,
            message,
            Kind::Form {
                fields,
                values,
                error,
                confirm: confirm.into(),
                danger,
                qr,
            },
        );
    }

    pub fn push(&mut self, tag: Tag, message: impl Into<String>, kind: Kind) {
        self.next += 1;
        self.open.push(Modal {
            id: self.next,
            tag,
            message: message.into(),
            kind,
            focused: false,
        });
    }

    /// Collect the answers whose tag `want` accepts.
    pub fn take(&mut self, want: impl Fn(&Tag) -> bool) -> Vec<(Tag, Answer)> {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.answers)
            .into_iter()
            .partition(|(t, _)| want(t));
        self.answers = rest;
        mine
    }

    pub fn is_open(&self) -> bool {
        !self.open.is_empty()
    }

    /// Whether a dialog with this tag is open (so a flow does not open a second one).
    pub fn has(&self, tag: &Tag) -> bool {
        self.open.iter().any(|m| &m.tag == tag)
    }

    /// Answer the top dialog as if a button had been pressed (tests, and Escape).
    fn resolve_top(&mut self, confirm: bool) {
        let Some(m) = self.open.pop() else { return };
        let answer = match m.kind {
            Kind::Alert { .. } => Answer::Confirm(true),
            Kind::Confirm { .. } => Answer::Confirm(confirm),
            Kind::Prompt { value, .. } => Answer::Text(confirm.then_some(value)),
            Kind::Form { fields, values, .. } => {
                Answer::Form(confirm.then(|| fields.iter().zip(values).map(|(f, v)| (f.name.to_owned(), v)).collect()))
            }
        };
        // Nobody waits for a notice; keeping its answer would only grow the queue.
        if m.tag != Tag::Notice {
            self.answers.push((m.tag, answer));
        }
    }
}

/// Draw the top dialog. Returns true while one is open.
pub fn show(ctx: &egui::Context, modals: &mut Modals) -> bool {
    let Some(top) = modals.open.last_mut() else {
        return false;
    };
    let screen = ctx.content_rect();
    let mut cancel = false;
    egui::Area::new(egui::Id::new(("pa-modal-backdrop", top.id)))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(140));
            if ui.allocate_rect(screen, Sense::click()).clicked() {
                cancel = true;
            }
        });
    let mut confirm = false;
    egui::Window::new("dialog")
        .id(egui::Id::new(("pa-modal", top.id)))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(ctx, |ui| {
            ui.set_max_width(24.0 * tok::REM);
            ui.set_min_width(18.0 * tok::REM);
            Frame::new().inner_margin(Margin::symmetric(19, 18)).show(ui, |ui| {
                if !top.message.is_empty() {
                    ui.label(RichText::new(&top.message).size(16.5).color(tok::TEXT));
                    ui.add_space(10.0);
                }
                let first_focus = !top.focused;
                top.focused = true;
                let (confirm_label, cancel_label, tone) = match &mut top.kind {
                    Kind::Alert { ok } => (ok.clone(), None, Tone::Primary),
                    Kind::Confirm {
                        confirm,
                        cancel,
                        danger,
                    } => (
                        confirm.clone(),
                        Some(cancel.clone()),
                        if *danger { Tone::Danger } else { Tone::Primary },
                    ),
                    Kind::Prompt {
                        value,
                        max_len,
                        confirm,
                    } => {
                        let r = kit::text_field(ui, value, "", ui.available_width());
                        if value.chars().count() > *max_len {
                            *value = value.chars().take(*max_len).collect();
                        }
                        if first_focus {
                            r.request_focus();
                        }
                        ui.add_space(10.0);
                        (confirm.clone(), Some("Cancel".to_owned()), Tone::Primary)
                    }
                    Kind::Form {
                        fields,
                        values,
                        error,
                        confirm,
                        danger,
                        qr,
                    } => {
                        if let Some(q) = qr {
                            ui.vertical_centered(|ui| draw_qr(ui, q));
                            ui.add_space(8.0);
                        }
                        if let Some(e) = error {
                            ui.label(RichText::new(e.as_str()).color(Color32::from_rgb(0xf6, 0xcd, 0xd4)));
                            ui.add_space(6.0);
                        }
                        for (i, (f, v)) in fields.iter().zip(values.iter_mut()).enumerate() {
                            ui.label(RichText::new(f.label).size(14.5).color(tok::MUTED));
                            let r = ui.add(
                                egui::TextEdit::singleline(v)
                                    .password(f.password)
                                    .hint_text(RichText::new(f.placeholder).color(tok::DIM))
                                    .desired_width(ui.available_width())
                                    .background_color(tok::DEEP_INSET)
                                    .margin(Margin::symmetric(8, 6)),
                            );
                            if v.chars().count() > f.max_len {
                                *v = v.chars().take(f.max_len).collect();
                            }
                            if first_focus && i == 0 {
                                r.request_focus();
                            }
                            ui.add_space(4.0);
                        }
                        ui.add_space(8.0);
                        (
                            confirm.clone(),
                            Some("Cancel".to_owned()),
                            if *danger { Tone::Danger } else { Tone::Primary },
                        )
                    }
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::button(ui, confirm_label, tone).clicked() {
                        confirm = true;
                    }
                    if let Some(c) = cancel_label
                        && kit::button(ui, c, Tone::Plain).clicked()
                    {
                        cancel = true;
                    }
                });
            });
        });
    let (enter, esc) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    if confirm || enter {
        modals.resolve_top(true);
    } else if cancel || esc {
        // An alert has no cancel: every way out dismisses it.
        modals.resolve_top(false);
    }
    true
}

/// The QR, 200×200 on white, two modules of quiet zone, with the key under it.
fn draw_qr(ui: &mut egui::Ui, q: &Qr) {
    let size = 200.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), Color32::WHITE);
    let n = q.width as f32 + 4.0;
    let m = size / n;
    for (i, dark) in q.dark.iter().enumerate() {
        if *dark {
            let (x, y) = ((i % q.width) as f32 + 2.0, (i / q.width) as f32 + 2.0);
            let r = egui::Rect::from_min_size(rect.min + Vec2::new(x * m, y * m), Vec2::splat(m.ceil()));
            p.rect_filled(r, CornerRadius::ZERO, Color32::BLACK);
        }
    }
    ui.add_space(6.0);
    ui.add(egui::Label::new(RichText::new(&q.key).size(13.0).color(tok::MUTED)).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_grouped_by_four() {
        assert_eq!(group_key("ABCDEFGHIJ"), "ABCD EFGH IJ");
        assert_eq!(group_key("ABCDEFGH"), "ABCD EFGH");
        assert_eq!(group_key(""), "");
    }

    #[test]
    fn answers_are_routed_by_tag() {
        let mut m = Modals::default();
        m.confirm(Tag::RegenerateToken, "x", "Regenerate", true);
        m.form(
            Tag::TotpOff,
            "y",
            vec![Field {
                name: "code",
                label: "Code",
                password: false,
                placeholder: "",
                max_len: 16,
            }],
            "Turn off",
            true,
            None,
            None,
        );
        m.alert("notice");
        m.resolve_top(true); // the notice leaves no answer
        m.resolve_top(true);
        m.resolve_top(false);
        assert!(!m.is_open());
        let off = m.take(|t| *t == Tag::TotpOff);
        assert_eq!(
            off,
            vec![(Tag::TotpOff, Answer::Form(Some(vec![("code".into(), String::new())])))]
        );
        let regen = m.take(|t| *t == Tag::RegenerateToken);
        assert_eq!(regen, vec![(Tag::RegenerateToken, Answer::Confirm(false))]);
        assert!(m.take(|_| true).is_empty());
    }

    #[test]
    fn qr_encodes_an_otpauth_uri() {
        let q = Qr::new(
            "otpauth://totp/Pixels:me?secret=ABCDEFGHIJKLMNOP&issuer=Pixels",
            "ABCDEFGHIJKLMNOP",
        )
        .unwrap();
        assert_eq!(q.dark.len(), q.width * q.width);
        assert!(q.width >= 21);
        assert_eq!(q.key, "ABCD EFGH IJKL MNOP");
    }
}
