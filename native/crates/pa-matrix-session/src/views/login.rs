//! The login view (MATRIX-09, MATRIX-10, MATRIX-11, and the boot refusals of MATRIX-18 .. 20).
//!
//! Labels `HOMESERVER` and `ACCOUNT`; placeholders `https://matrix.org`, `user`, `password`; the
//! hint `Enter your homeserver's address. HTTPS required.`. Submitting by the button or by Enter in
//! any of the three fields emits [`Intent::Login`] with the user field untrimmed; while it runs
//! every input is disabled and the button reads `Signing in…`. The homeserver field asks for
//! discovery 300 ms after its last edit and when it loses focus ([`Intent::Discover`]); the app
//! answers by setting [`LoginView::hint`].

use egui::{Id, Key, Ui};
use pa_kit::tokens::*;
use pa_kit::{ButtonKind, FieldLayout, TextField, btn, house_label, house_paragraph};

use super::common::{error, group_label};
use crate::texts;
use crate::types::{BootRefusal, Intent, LoginRequest};

/// Debounce of the background discovery (MATRIX-09).
pub const DISCOVERY_DEBOUNCE_SECS: f64 = 0.3;

/// What the login view shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoginView {
    /// A login is running: inputs disabled, `Signing in…`.
    pub busy: bool,
    /// The error line (`MatrixError::text_for(Surface::Login, ..)`).
    pub error: Option<String>,
    /// `Signing in to <origin>` from the last discovery.
    pub hint: Option<String>,
    /// The homeserver offers no password login (MATRIX-10): the form is replaced.
    pub sso_only: bool,
    /// The boot was refused (MATRIX-18 .. 20): its message shows in the error area.
    pub refusal: Option<BootRefusal>,
}

/// What the user typed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoginDrafts {
    /// The homeserver as typed.
    pub homeserver: String,
    /// The user, untrimmed.
    pub user: String,
    /// The password, untrimmed.
    pub password: String,
    edited_at: Option<f64>,
    discovered: String,
}

fn id(name: &str) -> Id {
    Id::unique("pa-matrix-session/login").with(name)
}

/// Draws the login view. Returns the intents.
pub fn login_view(ui: &mut Ui, view: &LoginView, drafts: &mut LoginDrafts) -> Vec<Intent> {
    let mut out = Vec::new();
    if view.sso_only {
        house_paragraph(ui, texts::SSO_ONLY, 19.0, TEXT);
        ui.add_space(10.0);
        if btn(ui, texts::SSO_ONLY_BUTTON, ButtonKind::Normal, true).clicked() {
            out.push(Intent::TryDifferentServer);
        }
        return out;
    }
    let editable = !view.busy;
    let mut submit = false;
    ui.add_enabled_ui(editable, |ui| {
        group_label(ui, "HOMESERVER");
        let before = drafts.homeserver.clone();
        let tf = TextField {
            placeholder: "https://matrix.org".into(),
            max_utf16: None,
            password: false,
            label: "Homeserver".into(),
        };
        let (resp, _) = tf.show_with(
            ui,
            &mut drafts.homeserver,
            FieldLayout {
                id: Some(id("homeserver")),
                width: None,
            },
        );
        if drafts.homeserver != before {
            drafts.edited_at = Some(ui.input(|i| i.time));
        }
        submit |= resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        // Discovery: on blur, or once the field has been quiet for 300 ms.
        let now = ui.input(|i| i.time);
        let quiet = drafts
            .edited_at
            .is_some_and(|t| now - t >= DISCOVERY_DEBOUNCE_SECS);
        if let Some(t) = drafts.edited_at
            && !quiet
        {
            let wait = (DISCOVERY_DEBOUNCE_SECS - (now - t)).max(0.01);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        if (quiet || resp.lost_focus())
            && !drafts.homeserver.trim().is_empty()
            && drafts.discovered != drafts.homeserver
        {
            drafts.edited_at = None;
            drafts.discovered = drafts.homeserver.clone();
            out.push(Intent::Discover(drafts.homeserver.clone()));
        }
        if let Some(h) = &view.hint {
            ui.add_space(4.0);
            house_label(ui, h, 16.0, MUTED);
        } else {
            ui.add_space(4.0);
            house_paragraph(
                ui,
                "Enter your homeserver's address. HTTPS required.",
                16.0,
                DIM,
            );
        }

        group_label(ui, "ACCOUNT");
        let tf = TextField {
            placeholder: "user".into(),
            max_utf16: None,
            password: false,
            label: "User name".into(),
        };
        let (r, _) = tf.show_with(
            ui,
            &mut drafts.user,
            FieldLayout {
                id: Some(id("user")),
                width: None,
            },
        );
        submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add_space(8.0);
        let tf = TextField {
            placeholder: "password".into(),
            max_utf16: None,
            password: true,
            label: "Password".into(),
        };
        let (r, _) = tf.show_with(
            ui,
            &mut drafts.password,
            FieldLayout {
                id: Some(id("password")),
                width: None,
            },
        );
        submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    });
    ui.add_space(10.0);
    let text = if view.busy {
        "Signing in…"
    } else {
        "Sign in"
    };
    ui.add_enabled_ui(editable, |ui| {
        if btn(ui, text, ButtonKind::Primary, true).clicked() {
            submit = true;
        }
    });
    if submit && editable {
        out.push(Intent::Login(LoginRequest {
            homeserver: drafts.homeserver.clone(),
            user: drafts.user.clone(),
            password: drafts.password.clone(),
        }));
    }
    ui.add_space(8.0);
    if let Some(r) = &view.refusal {
        error(ui, &r.message());
        if matches!(r, BootRefusal::WipePending) {
            house_paragraph(ui, texts::START_FRESH_HINT, 16.0, DIM);
            ui.add_space(6.0);
            if btn(ui, texts::START_FRESH, ButtonKind::Danger, false).clicked() {
                out.push(Intent::StartFresh);
            }
        }
    } else if let Some(e) = &view.error {
        error(ui, e);
    }
    out
}

impl LoginDrafts {
    /// After a successful login the password is cleared (MATRIX-11).
    pub fn clear_password(&mut self) {
        self.password.clear();
    }
}
