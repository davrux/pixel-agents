//! Dialog primitives (ui.md §3.15, UI-68): alert, confirm, prompt, password prompt, form.
//!
//! Each is a [`Modal`] for the [`ModalStack`](crate::ModalStack); its answer is written to the
//! shared [`Outcome`] slot when it closes. Behaviour is that of `ui/dialog.ts`:
//!
//! * button order is Cancel, then confirm, right-aligned; the confirm button is primary red
//!   (`danger` changes its colours only);
//! * Enter ANYWHERE confirms with the current values, even with keyboard focus on Cancel;
//! * Esc and a backdrop click cancel (an alert has only one answer, so it dismisses);
//! * initial focus is the confirm button (alert, confirm) or the first input (prompt: selected);
//! * message text is plain, `white-space: pre-wrap`, and is painted through pa-text.
//!
//! Only the topmost modal answers Enter. `ui/dialog.ts` registers one window listener per open
//! primitive, so a single Enter resolved every stacked one at once (DEV-KIT-1).

use std::sync::{Arc, Mutex};

use egui::{Align, Id, Layout, Ui, vec2};
use pa_text::{Align as TAlign, RichText};

use crate::KitIntent;
use crate::host::TextHost;
use crate::modal::{Modal, ModalPolicy};
use crate::text_field::{FieldLayout, TextField};
use crate::tokens::*;
use crate::user_text::{UserTextOpts, house_label, user_text_ext};
use crate::widgets::{BtnLook, ButtonKind, ERROR_TEXT, button_named};

/// A dialog's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogResult {
    /// OK / confirm, with the entered value(s) for prompts and forms (raw, untrimmed).
    Ok(Vec<String>),
    /// Cancelled (button, Esc or backdrop).
    Cancel,
}

/// Where a dialog writes its result.
pub type Outcome = Arc<Mutex<Option<DialogResult>>>;

/// A fresh, empty outcome slot.
pub fn outcome() -> Outcome {
    Arc::new(Mutex::new(None))
}

/// The tooltip/name of the reveal toggle while hidden.
pub const SHOW_PASSWORD: &str = "Show password";
/// The tooltip/name of the reveal toggle while shown.
pub const HIDE_PASSWORD: &str = "Hide password";
/// The tooltip/name of the dice button.
pub const GENERATE_PASSWORD: &str = "Generate a password";

/// The alphabet of `generatePassword()`: no I O l o 0 1.
pub const PASSWORD_ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789";

/// 12 characters of [`PASSWORD_ALPHABET`] from the OS CSPRNG, each drawn uniformly by rejection
/// sampling (DEV-27: the TypeScript maps `byte % 56`, which favours the first 32 characters).
pub fn generate_password() -> String {
    let alphabet: Vec<char> = PASSWORD_ALPHABET.chars().collect();
    let n = alphabet.len();
    let limit = 256 - 256 % n;
    let mut out = String::with_capacity(12);
    let mut buf = [0u8; 32];
    while out.chars().count() < 12 {
        if getrandom::fill(&mut buf).is_err() {
            // No entropy source: a dice button that produces nothing is better than a weak one.
            return String::new();
        }
        for b in buf {
            if (b as usize) < limit && out.chars().count() < 12 {
                out.push(alphabet[b as usize % n]);
            }
        }
    }
    out
}

/// One input of a form.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FormField {
    /// Label shown to the left (muted).
    pub label: String,
    /// Initial value.
    pub initial: String,
    /// Mask as a password.
    pub password: bool,
    /// Placeholder.
    pub placeholder: String,
    /// `maxLength` in UTF-16 units.
    pub max_utf16: Option<usize>,
}

/// Options shared by every primitive.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DialogOpts {
    /// Confirm button label (`OK`).
    pub ok_label: Option<String>,
    /// Cancel button label (`Cancel`).
    pub cancel_label: Option<String>,
    /// Confirm button in the danger colours.
    pub danger: bool,
    /// `maxLength` for a prompt or password prompt.
    pub max_utf16: Option<usize>,
    /// Form `error` line, above the fields, `#f6cdd4`.
    pub error: Option<String>,
}

/// What a dialog asks.
#[derive(Debug, Clone)]
pub enum DialogKind {
    /// One OK.
    Alert,
    /// Cancel / OK.
    Confirm,
    /// One line, with an initial value.
    Prompt {
        /// Initial value (selected on open).
        initial: String,
    },
    /// Masked input with reveal and (optionally) generate.
    Password {
        /// Show the dice button.
        with_generate: bool,
        /// Generator; `None` = [`generate_password`].
        generate: Option<fn() -> String>,
    },
    /// Labelled fields.
    Form {
        /// The fields, in order.
        fields: Vec<FormField>,
    },
}

struct Field {
    spec: FormField,
    value: String,
    id: Id,
}

struct Dialog {
    title: String,
    message: String,
    kind: DialogKind,
    opts: DialogOpts,
    fields: Vec<Field>,
    reveal: bool,
    /// The initial focus has not landed yet (an egui area's first pass is a sizing pass that
    /// ignores focus requests, so this is retried until the target really has it).
    pending: bool,
    outcome: Outcome,
}

/// Builds any primitive. The simple constructors below call this.
pub fn build(
    kind: DialogKind,
    title: &str,
    message: &str,
    opts: DialogOpts,
    outcome: Outcome,
) -> Box<dyn Modal> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let specs: Vec<FormField> = match &kind {
        DialogKind::Prompt { initial } => vec![FormField {
            initial: initial.clone(),
            max_utf16: opts.max_utf16,
            ..FormField::default()
        }],
        DialogKind::Password { .. } => vec![FormField {
            password: true,
            max_utf16: opts.max_utf16,
            ..FormField::default()
        }],
        DialogKind::Form { fields } => fields.clone(),
        DialogKind::Alert | DialogKind::Confirm => Vec::new(),
    };
    let fields = specs
        .into_iter()
        .enumerate()
        .map(|(i, spec)| Field {
            value: spec.initial.clone(),
            spec,
            id: Id::unique(("pa-kit/dialog-field", serial, i)),
        })
        .collect();
    Box::new(Dialog {
        title: title.to_owned(),
        message: message.to_owned(),
        kind,
        opts,
        fields,
        reveal: false,
        pending: true,
        outcome,
    })
}

/// Alert with one OK. `title` names the dialog for assistive technology; `message` is shown.
pub fn alert(title: &str, message: &str, outcome: Outcome) -> Box<dyn Modal> {
    build(
        DialogKind::Alert,
        title,
        message,
        DialogOpts::default(),
        outcome,
    )
}

/// Confirm with Cancel/OK (`danger` styles OK as danger).
pub fn confirm(
    title: &str,
    message: &str,
    ok_label: &str,
    danger: bool,
    outcome: Outcome,
) -> Box<dyn Modal> {
    build(
        DialogKind::Confirm,
        title,
        message,
        DialogOpts {
            ok_label: Some(ok_label.to_owned()),
            danger,
            ..DialogOpts::default()
        },
        outcome,
    )
}

/// One-line prompt; `label` is the message above the input.
pub fn prompt(title: &str, label: &str, initial: &str, outcome: Outcome) -> Box<dyn Modal> {
    build(
        DialogKind::Prompt {
            initial: initial.to_owned(),
        },
        title,
        label,
        DialogOpts::default(),
        outcome,
    )
}

/// Password prompt with reveal and (optionally) generate. The title is also the message.
pub fn password_prompt(
    title: &str,
    with_generate: bool,
    generate: Option<fn() -> String>,
    outcome: Outcome,
) -> Box<dyn Modal> {
    build(
        DialogKind::Password {
            with_generate,
            generate,
        },
        title,
        title,
        DialogOpts::default(),
        outcome,
    )
}

/// A form of labelled fields: each `(label, initial, password)`. The title is also the message.
pub fn form(
    title: &str,
    fields: &[(&str, &str, bool)],
    ok_label: &str,
    outcome: Outcome,
) -> Box<dyn Modal> {
    build(
        DialogKind::Form {
            fields: fields
                .iter()
                .map(|(l, i, p)| FormField {
                    label: (*l).to_owned(),
                    initial: (*i).to_owned(),
                    password: *p,
                    ..FormField::default()
                })
                .collect(),
        },
        title,
        title,
        DialogOpts {
            ok_label: Some(ok_label.to_owned()),
            ..DialogOpts::default()
        },
        outcome,
    )
}

fn set(outcome: &Outcome, r: DialogResult) {
    *outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
}

const MSG_SIZE: f32 = 21.0;
const MSG_LINE: f32 = 29.4;
/// A text input's width when nothing sizes it: `size=20` at 1 rem is 254 px with padding and border.
const INPUT_WIDTH: f32 = 254.0;
/// The eye and the dice of a password prompt (`padding:0.5rem 0.6rem` around one emoji).
const ICON_BTN_WIDTH: f32 = 44.0;

impl Dialog {
    fn ok_label(&self) -> &str {
        self.opts.ok_label.as_deref().unwrap_or("OK")
    }
    fn cancel_label(&self) -> &str {
        self.opts.cancel_label.as_deref().unwrap_or("Cancel")
    }
    fn has_cancel(&self) -> bool {
        !matches!(self.kind, DialogKind::Alert)
    }
    fn values(&self) -> Vec<String> {
        self.fields.iter().map(|f| f.value.clone()).collect()
    }

    /// Width of the box: it fits its message (or error line) and its buttons, as a shrink-wrapped
    /// flex child does, up to the 24 rem cap. A field is `width:100%` of that box, so a prompt is
    /// as wide as its question, not as wide as the cap.
    fn width(&self, ui: &Ui) -> f32 {
        let max = self.max_width();
        let host = TextHost::of(ui.ctx());
        let wide = |text: &str| -> f32 {
            if text.is_empty() {
                return 0.0;
            }
            host.layout(
                ui.ctx(),
                &RichText::plain(text),
                MSG_SIZE,
                MSG_LINE,
                TEXT,
                Some(max),
                TAlign::Start,
            )
            .size()
            .0
            .ceil()
        };
        let error = self
            .opts
            .error
            .as_deref()
            .filter(|_| matches!(self.kind, DialogKind::Form { .. }))
            .unwrap_or("");
        let msg = wide(&self.message).max(wide(error));
        let btn = |label: &str| {
            host.layout(
                ui.ctx(),
                &RichText::plain(label),
                20.0,
                0.0,
                TEXT,
                None,
                TAlign::Start,
            )
            .size()
            .0
            .ceil()
                + 36.0
                + 2.0 * BORDER_WIDTH
        };
        let mut foot = btn(self.ok_label());
        if self.has_cancel() {
            foot += btn(self.cancel_label()) + 0.6 * REM;
        }
        // A text input has an intrinsic width of its own (`size=20`), which is what a prompt's box
        // fits when the question is short. A form's input follows its label; a password's is
        // followed by its two buttons.
        let input = match &self.kind {
            DialogKind::Prompt { .. } => INPUT_WIDTH,
            DialogKind::Password { with_generate, .. } => {
                let buttons = if *with_generate { 2.0 } else { 1.0 };
                INPUT_WIDTH + buttons * (ICON_BTN_WIDTH + 0.4 * REM)
            }
            DialogKind::Form { fields } => fields
                .iter()
                .map(|f| {
                    let label = host
                        .layout(
                            ui.ctx(),
                            &RichText::plain(&f.label),
                            18.0,
                            18.0,
                            MUTED,
                            None,
                            TAlign::Start,
                        )
                        .size()
                        .0
                        .ceil();
                    label + 0.4 * REM + INPUT_WIDTH
                })
                .fold(0.0, f32::max),
            DialogKind::Alert | DialogKind::Confirm => 0.0,
        };
        msg.max(foot).max(input).min(max)
    }
}

impl Modal for Dialog {
    fn title(&self) -> String {
        self.title.clone()
    }

    fn policy(&self) -> ModalPolicy {
        ModalPolicy::DIALOG
    }

    fn submit(&mut self, _out: &mut Vec<KitIntent>) -> bool {
        let r = match self.kind {
            DialogKind::Alert | DialogKind::Confirm => DialogResult::Ok(Vec::new()),
            _ => DialogResult::Ok(self.values()),
        };
        set(&self.outcome, r);
        true
    }

    fn cancel(&mut self) {
        let r = match self.kind {
            DialogKind::Alert => DialogResult::Ok(Vec::new()),
            _ => DialogResult::Cancel,
        };
        set(&self.outcome, r);
    }

    fn show(&mut self, ui: &mut Ui, out: &mut Vec<KitIntent>) -> bool {
        let pending = self.pending && ui.is_enabled();
        let mut landed = false;
        let w = self.width(ui);
        ui.set_width(w);
        ui.spacing_mut().item_spacing = vec2(0.4 * REM, 0.0);
        let gap = |ui: &mut Ui| ui.add_space(REM);

        let mut msg_id = None;
        if !self.message.is_empty() {
            msg_id = Some(
                user_text_ext(
                    ui,
                    &RichText::plain(&self.message),
                    &UserTextOpts {
                        size: MSG_SIZE,
                        line_height: MSG_LINE,
                        ..UserTextOpts::default()
                    },
                    out,
                )
                .id,
            );
            gap(ui);
        }
        if let Some(e) = self
            .opts
            .error
            .clone()
            .filter(|_| matches!(self.kind, DialogKind::Form { .. }))
        {
            user_text_ext(
                ui,
                &RichText::plain(e),
                &UserTextOpts {
                    size: MSG_SIZE,
                    line_height: MSG_LINE,
                    color: ERROR_TEXT,
                    ..UserTextOpts::default()
                },
                out,
            );
            gap(ui);
        }

        let select_on_open = matches!(self.kind, DialogKind::Prompt { .. });
        let is_password = matches!(self.kind, DialogKind::Password { .. });
        let is_form = matches!(self.kind, DialogKind::Form { .. });
        let reveal = self.reveal;
        let mut toggle = false;
        let mut roll: Option<String> = None;
        let (with_generate, generator) = match &self.kind {
            DialogKind::Password {
                with_generate,
                generate,
            } => (*with_generate, *generate),
            _ => (false, None),
        };
        for (i, f) in self.fields.iter_mut().enumerate() {
            let tf = TextField {
                placeholder: f.spec.placeholder.clone(),
                max_utf16: f.spec.max_utf16,
                password: f.spec.password && !(is_password && reveal),
                label: String::new(),
            };
            if pending && i == 0 {
                ui.memory_mut(|m| m.request_focus(f.id));
            }
            ui.horizontal(|ui| {
                // One input's height, so a label beside it centres on it instead of the first row.
                ui.set_min_height(46.0);
                let mut width = ui.available_width();
                let mut label_id = None;
                if is_form {
                    let r = house_label(ui, &f.spec.label, 18.0, MUTED);
                    label_id = Some(r.id);
                    width = (ui.available_width()).max(40.0);
                }
                if is_password {
                    // Two small buttons follow the input: reserve their room.
                    width -= 2.0 * 44.0 + 2.0 * 0.4 * REM;
                }
                let (resp, mut o) = tf.show_with(
                    ui,
                    &mut f.value,
                    FieldLayout {
                        id: Some(f.id),
                        width: Some(width.max(60.0)),
                    },
                );
                if let Some(l) = label_id.or(msg_id) {
                    resp.labelled_by(l);
                }
                let has = ui.memory(|m| m.has_focus(f.id));
                if pending && i == 0 && has {
                    landed = true;
                }
                if pending && i == 0 && has && select_on_open {
                    let n = f.value.chars().count();
                    o.state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(n),
                        )));
                    o.state.store(ui.ctx(), f.id);
                }
                if is_password {
                    let look = {
                        let mut l = BtnLook::of(ButtonKind::Normal, true);
                        l.pad = vec2(0.6 * REM, 0.5 * REM);
                        l
                    };
                    let (glyph, name) = if reveal {
                        ("🙈", HIDE_PASSWORD)
                    } else {
                        // VS16 asks for the emoji presentation: bare U+1F441 is text-default and the pixel font
                        // (which has no such glyph) would be asked first.
                        ("👁\u{FE0F}", SHOW_PASSWORD)
                    };
                    let eye = button_named(ui, glyph, name, &look, None).on_hover_ui(|ui| {
                        house_label(ui, name, 17.0, TEXT);
                    });
                    if eye.clicked() {
                        toggle = true;
                    }
                    if with_generate {
                        let dice = button_named(ui, "🎲", GENERATE_PASSWORD, &look, None)
                            .on_hover_ui(|ui| {
                                house_label(ui, GENERATE_PASSWORD, 17.0, TEXT);
                            });
                        if dice.clicked() {
                            roll = Some(generator.map_or_else(generate_password, |g| g()));
                        }
                    }
                }
            });
            gap(ui);
        }
        if toggle {
            self.reveal = !self.reveal;
        }
        if let Some(p) = roll
            && let Some(f) = self.fields.first_mut()
        {
            f.value = p;
            self.reveal = true;
        }

        // Footer: right-aligned, Cancel then confirm (so confirm is rightmost).
        let ok_kind = if self.opts.danger {
            ButtonKind::Danger
        } else {
            ButtonKind::Primary
        };
        let mut done = false;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.6 * REM;
            let ok_label = self.ok_label().to_owned();
            let ok = button_named(ui, &ok_label, &ok_label, &BtnLook::of(ok_kind, true), None);
            if pending && self.fields.is_empty() {
                ok.request_focus();
                if ok.has_focus() {
                    landed = true;
                }
            }
            if ok.clicked() {
                done = self.submit(&mut Vec::new());
            }
            if self.has_cancel() {
                let cl = self.cancel_label().to_owned();
                let c = button_named(ui, &cl, &cl, &BtnLook::of(ButtonKind::Normal, true), None);
                if c.clicked() {
                    self.cancel();
                    done = true;
                }
            }
        });
        if landed {
            self.pending = false;
        }
        done
    }
}
