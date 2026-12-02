//! The egui views this crate owns (wave 4): the connection strip, the encryption page with its
//! dialogs, and the login form. Each is a pure function of a view struct (what the session and
//! the app know) and a drafts struct (what the user is typing); each returns [`crate::Intent`]s
//! and only pa-app executes them (WORKSPACE.md).

mod common;
mod encryption;
mod login;
mod strip;

pub use encryption::{
    BackupBusy, EncryptionDrafts, EncryptionView, KeyFileChoice, encryption_dialogs,
    recovery_password_prompt, sign_out_confirm,
};
pub use login::{DISCOVERY_DEBOUNCE_SECS, LoginDrafts, LoginView, login_view};
pub use strip::{
    AVATAR_TITLE, ENCRYPTION_NAME, ENCRYPTION_TITLE, NOTIFICATIONS_NAME, NOTIFICATIONS_OFF_TITLE,
    NOTIFICATIONS_TITLE, SIGN_OUT_NAME, StripView, connection_strip,
};
