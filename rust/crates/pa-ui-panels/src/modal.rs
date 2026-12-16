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
use pa_client_core::egui::{self, Color32, CornerRadius, Sense, Vec2};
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
    AgentLinkNew,
    AgentUnlink,
    /// The new messaging token, shown once.
    AgentLinkToken(String),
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
    let mut cancel = false;
    let mut confirm = false;
    let top_id = top.id;
    let first_focus = !top.focused;
    top.focused = true;
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("pa-modal-measure"),
    ));
    let (confirm_label, cancel_label, tone) = match &top.kind {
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
        Kind::Prompt { confirm, .. } => (confirm.clone(), Some("Cancel".to_owned()), Tone::Primary),
        Kind::Form { confirm, danger, .. } => (
            confirm.clone(),
            Some("Cancel".to_owned()),
            if *danger { Tone::Danger } else { Tone::Primary },
        ),
    };
    let mut labels: Vec<&str> = Vec::new();
    if let Some(c) = &cancel_label {
        labels.push(c.as_str());
    }
    labels.push(confirm_label.as_str());
    let mut texts: Vec<&str> = vec![top.message.as_str()];
    if let Kind::Form { error: Some(e), .. } = &top.kind {
        texts.push(e.as_str());
    }
    let mut min_w = kit::modal_foot_width(&painter, &labels);
    if matches!(top.kind, Kind::Prompt { .. }) {
        min_w = min_w.max(kit::MODAL_INPUT_W);
    }
    let mut content_w = kit::modal_content_width(&painter, &texts, min_w);
    if let Kind::Form { qr: Some(_), .. } = &top.kind {
        content_w = content_w.max(200.0);
    }
    let message = top.message.clone();
    let backdrop = kit::modal_window(ctx, egui::Id::new(("pa-modal", top_id)), content_w, |ui| {
        if !message.is_empty() {
            kit::modal_msg(ui, &message, tok::TEXT);
        }
        if let Kind::Form { qr: Some(q), .. } = &top.kind {
            draw_qr(ui, q);
            ui.add_space(kit::MODAL_GAP);
        }
        match &mut top.kind {
            Kind::Alert { .. } | Kind::Confirm { .. } => {}
            Kind::Prompt { value, max_len, .. } => {
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), kit::MODAL_CONTROL_H), Sense::hover());
                let id = egui::Id::new(("pa-modal-input", top_id));
                let r = kit::modal_input(ui, rect, id, value, false, "", usize::MAX);
                if value.chars().count() > *max_len {
                    *value = value.chars().take(*max_len).collect();
                }
                if first_focus {
                    r.request_focus();
                    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(value.chars().count()),
                        )));
                        st.store(ui.ctx(), id);
                    }
                }
                ui.add_space(kit::MODAL_GAP);
            }
            Kind::Form {
                fields, values, error, ..
            } => {
                if let Some(e) = error {
                    kit::modal_msg(ui, e, Color32::from_rgb(0xf6, 0xcd, 0xd4));
                }
                let label_font = egui::FontId::proportional(0.9 * tok::REM);
                for (i, (f, v)) in fields.iter().zip(values.iter_mut()).enumerate() {
                    let (row, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), kit::MODAL_CONTROL_H), Sense::hover());
                    let lw = pa_client_core::emoji::paint_text(
                        ui.painter(),
                        row.left(),
                        row.center().y,
                        f.label,
                        &label_font,
                        tok::MUTED,
                    );
                    let rect =
                        egui::Rect::from_min_max(egui::pos2(row.left() + lw + 8.0, row.top()), row.right_bottom());
                    let id = egui::Id::new(("pa-modal-field", top_id, i));
                    let r = kit::modal_input(ui, rect, id, v, f.password, f.placeholder, f.max_len);
                    if v.chars().count() > f.max_len {
                        *v = v.chars().take(f.max_len).collect();
                    }
                    if first_focus && i == 0 {
                        r.request_focus();
                    }
                    ui.add_space(kit::MODAL_GAP);
                }
            }
        }
        let mut buttons: Vec<(&str, Tone)> = Vec::new();
        if let Some(c) = &cancel_label {
            buttons.push((c.as_str(), Tone::Plain));
        }
        buttons.push((confirm_label.as_str(), tone));
        if let Some(i) = kit::modal_foot(ui, &buttons) {
            if i + 1 == buttons.len() {
                confirm = true;
            } else {
                cancel = true;
            }
        }
    });
    cancel |= backdrop;
    let (enter, esc) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    if confirm || enter {
        modals.resolve_top(true);
    } else if cancel || esc {
        // An alert has no cancel: every way out dismisses it.
        modals.resolve_top(false);
    }
    true
}

/// The QR, 200×200 on white, two modules of quiet zone, centred, with the key under it on a 16 px
/// line 14 px below (a block 230 px high).
fn draw_qr(ui: &mut egui::Ui, q: &Qr) {
    let size = 200.0;
    let (block, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 230.0), Sense::hover());
    let rect = egui::Rect::from_min_size(
        egui::pos2(block.center().x - size / 2.0, block.top()),
        Vec2::splat(size),
    );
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
    let font = egui::FontId::proportional(0.8 * tok::REM);
    let w = pa_client_core::emoji::text_width(p, &q.key, &font, tok::MUTED);
    pa_client_core::emoji::paint_text(
        p,
        block.center().x - w / 2.0,
        block.top() + 214.0 + 8.0,
        &q.key,
        &font,
        tok::MUTED,
    );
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
