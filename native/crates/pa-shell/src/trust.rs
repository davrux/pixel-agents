//! The TOFU trust dialog (SHELL-16, shell.md 3.6): Cancel is the default and Enter, Escape and
//! closing all decline; only an accept is remembered, and a decline is not (SHELL-60), so the next
//! connection that fails verification asks again. Concurrent requests for the same
//! `host|fingerprint` share one dialog.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use pa_kit::{
    ButtonKind, KitIntent, Modal, ModalPolicy, ModalStack, RichText, UserTextOpts, btn,
    tokens::{MUTED, REM},
    user_text_ext,
};
use pa_net::tls::{TrustHandle, TrustPrompt};

use crate::Intent;

/// The button labels of the native message box (`certTrust.ts:90`), Cancel first.
pub const BUTTONS: [&str; 2] = ["Cancel", "Trust and Connect"];

/// The decision slot shared with the modal.
type Decision = Arc<Mutex<Option<bool>>>;

struct TrustModal {
    title: String,
    message: String,
    detail: String,
    decision: Decision,
    focus_pending: bool,
}

impl TrustModal {
    fn set(&self, accepted: bool) {
        *self.decision.lock().unwrap_or_else(|e| e.into_inner()) = Some(accepted);
    }
}

impl Modal for TrustModal {
    fn title(&self) -> String {
        self.title.clone()
    }

    /// Escape declines. A backdrop click does not act: a native message box cannot be dismissed
    /// by clicking beside it. Enter is the default button, which is Cancel.
    fn policy(&self) -> ModalPolicy {
        ModalPolicy {
            esc_closes: true,
            backdrop_closes: false,
            enter_submits: true,
        }
    }

    fn submit(&mut self, _out: &mut Vec<KitIntent>) -> bool {
        self.set(false);
        true
    }

    fn cancel(&mut self) {
        self.set(false);
    }

    fn max_width(&self) -> f32 {
        34.0 * REM
    }

    fn show(&mut self, ui: &mut egui::Ui, out: &mut Vec<KitIntent>) -> bool {
        ui.set_width(32.0 * REM);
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
        ui.add_space(0.6 * REM);
        user_text_ext(
            ui,
            &RichText::plain(&self.detail),
            &UserTextOpts {
                size: 17.0,
                line_height: 24.0,
                color: MUTED,
                ..UserTextOpts::default()
            },
            out,
        );
        ui.add_space(REM);
        let mut close = false;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Right to left: the affirmative button is laid out first, Cancel ends up leftmost.
            if btn(ui, BUTTONS[1], ButtonKind::Danger, false).clicked() {
                self.set(true);
                close = true;
            }
            ui.add_space(0.4 * REM);
            let cancel = btn(ui, BUTTONS[0], ButtonKind::Normal, false);
            if self.focus_pending && ui.is_enabled() {
                cancel.request_focus();
                self.focus_pending = !cancel.has_focus();
            }
            if cancel.clicked() {
                self.set(false);
                close = true;
            }
        });
        close
    }
}

/// The TOFU trust dialog.
pub struct TrustDialog {
    /// The prompt.
    pub prompt: TrustPrompt,
    /// What the connection is for (`server`, `voice server`): named in the title and the text.
    pub what: String,
    stack: ModalStack,
    decision: Decision,
    opened: bool,
}

impl TrustDialog {
    /// A dialog for a certificate of the room/HTTP server.
    pub fn new(prompt: TrustPrompt) -> TrustDialog {
        TrustDialog::for_what(prompt, "server")
    }

    /// A dialog that says what the connection is for.
    pub fn for_what(prompt: TrustPrompt, what: &str) -> TrustDialog {
        TrustDialog {
            prompt,
            what: what.to_owned(),
            stack: ModalStack::default(),
            decision: Arc::default(),
            opened: false,
        }
    }

    /// The dialog's title, message and detail (`promptTrustCertificate`).
    pub fn texts(&self) -> (String, String, String) {
        self.prompt.dialog_texts(&self.what)
    }

    /// Draws. `Some` carries the intents to run this frame: the kit's (copy, open link) while the
    /// dialog is open, and, once the user has decided, `TrustAccepted` for an accept or nothing
    /// for a decline (which is not remembered). [`TrustDialog::pending`] says whether it is still
    /// open.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Vec<Intent>> {
        if !self.opened {
            self.opened = true;
            let (title, message, detail) = self.texts();
            self.stack.push(Box::new(TrustModal {
                title,
                message,
                detail,
                decision: self.decision.clone(),
                focus_pending: true,
            }));
        }
        let mut sink = Vec::new();
        self.stack.show(ctx, &mut sink);
        let decided = *self.decision.lock().unwrap_or_else(|e| e.into_inner());
        let mut intents: Vec<Intent> = sink.into_iter().map(Intent::Kit).collect();
        if decided == Some(true) {
            intents.push(Intent::TrustAccepted {
                host: self.prompt.host.clone(),
                fingerprint: self.prompt.fingerprint.clone(),
            });
        }
        (decided.is_some() || !intents.is_empty()).then_some(intents)
    }

    /// Whether the dialog is still waiting for an answer.
    pub fn pending(&self) -> bool {
        self.decision
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
    }
}

/// What asking for a decision resulted in.
pub enum Begin {
    /// The certificate was accepted already (a store hit, or an answer that landed meanwhile).
    AlreadyTrusted,
    /// Another dialog for the same `host|fingerprint` is open: wait for its answer.
    Joined,
    /// A new dialog to show.
    Show(Box<TrustDialog>),
}

/// The in-flight prompts (`pendingTrust`): concurrent requests for one certificate share one
/// dialog, and the entry goes away when the decision settles.
#[derive(Default)]
pub struct TrustPrompts {
    pending: HashSet<String>,
}

impl TrustPrompts {
    fn key(p: &TrustPrompt) -> String {
        format!("{}|{}", p.host, p.fingerprint)
    }

    /// A connection failed verification with `prompt`.
    pub fn begin(&mut self, trust: &TrustHandle, prompt: TrustPrompt, what: &str) -> Begin {
        if trust.is_trusted(&prompt.host, &prompt.fingerprint) {
            return Begin::AlreadyTrusted;
        }
        if !self.pending.insert(TrustPrompts::key(&prompt)) {
            return Begin::Joined;
        }
        Begin::Show(Box::new(TrustDialog::for_what(prompt, what)))
    }

    /// The decision settled: forget the in-flight entry. An accept is remembered in `trust`
    /// (idempotent, written once per accept); a decline is remembered nowhere.
    pub fn settle(&mut self, trust: &TrustHandle, prompt: &TrustPrompt, accepted: bool) {
        self.pending.remove(&TrustPrompts::key(prompt));
        if accepted {
            trust.accept(&prompt.host, &prompt.fingerprint);
        }
    }

    /// Number of dialogs in flight.
    pub fn in_flight(&self) -> usize {
        self.pending.len()
    }
}
