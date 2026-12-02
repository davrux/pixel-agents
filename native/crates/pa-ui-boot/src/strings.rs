//! Every fixed string of the boot chrome, verbatim from ui.md 3.1 - 3.4, 3.19 and 3.4b.

use pa_net::JoinFailure;

/// Status line before anything happened.
pub const STATUS_INITIAL: &str = "connecting…";
/// Status line once the room is joined.
pub const STATUS_CONNECTED: &str = "connected";
/// Auth error on join.
pub const STATUS_SESSION_EXPIRED: &str = "session expired — signing in…";
/// Forbidden on a non-default zone.
pub const STATUS_ZONE_PRIVATE_RETURNING: &str =
    "that zone is private — returning to the default zone…";
/// Forbidden on the default zone.
pub const STATUS_ZONE_PRIVATE: &str = "this zone is private";
/// The alert that goes with [`STATUS_ZONE_PRIVATE`].
pub const ALERT_ZONE_PRIVATE: &str =
    "This zone is private — ask its owner to add you to the access list or invite you in.";

/// Connection screen title.
pub const CONNECT_TITLE: &str = "Connect to server";
/// Connection screen hint.
pub const CONNECT_HINT: &str = "Enter the address of the pixel-agents server you want to join.";
/// Connection screen field label.
pub const CONNECT_LABEL: &str = "Server URL";
/// Connection screen placeholder.
pub const CONNECT_PLACEHOLDER: &str = "https://server.example.com";
/// Connection screen button.
pub const CONNECT_BUTTON: &str = "Connect";
/// Connection screen button while probing.
pub const CONNECT_BUSY: &str = "Checking…";
/// Probe failed or the origin could not be persisted.
pub const UNREACHABLE: &str = "Server unreachable — check the URL";

/// Sign-in: login label.
pub const LABEL_LOGIN: &str = "Login id";
/// Sign-in: password label.
pub const LABEL_PASSWORD: &str = "Password";
/// Sign-in: admin token label.
pub const LABEL_ADMIN_TOKEN: &str = "Admin token";
/// Sign-in: code label.
pub const LABEL_CODE: &str = "Authentication code";
/// Login placeholder.
pub const PLACEHOLDER_LOGIN: &str = "your login id";
/// Admin token placeholder.
pub const PLACEHOLDER_ADMIN_TOKEN: &str = "the server's admin token";
/// Code placeholder.
pub const PLACEHOLDER_CODE: &str = "123456 or a recovery code";
/// Separator under the provider button.
pub const OR_SIGN_IN_WITH_PASSWORD: &str = "or sign in with a password";
/// Provider button while waiting for the browser (it is the Cancel button there).
pub const PROVIDER_CANCEL: &str = "Cancel — waiting for your browser…";
/// Link: change server.
pub const CHANGE_SERVER: &str = "Change server";
/// Link: developer tools.
pub const DEVELOPER_TOOLS: &str = "Developer tools";
/// Tooltip of the developer tools link.
pub const DEVELOPER_TOOLS_TITLE: &str = "Toggle developer tools";
/// No keyring.
pub const NO_KEYCHAIN: &str = "No system keyring available, so your sign-in cannot be stored securely. On Linux, start a keyring service (gnome-keyring or KWallet) and try again.";
/// The "Change server" confirmation of Settings (UI-14), for the menus crate.
pub const CHANGE_SERVER_CONFIRM: &str =
    "Disconnect and connect to a different server? You will need to sign in again.";

/// Reconnect curtain.
pub const CURTAIN_LOST: &str = "Connection lost — reconnecting…";
/// Kicked card title.
pub const KICKED_TITLE: &str = "Kicked";
/// Kicked card body.
pub const KICKED_BODY: &str = "An admin kicked you out of the world. Reload to rejoin.";
/// Kicked card button.
pub const KICKED_BUTTON: &str = "Reload";

/// Loading overlay title.
pub const LOADING_TITLE: &str = "Loading the world…";

/// What one sign-in mode says (ui.md 3.1 table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeText {
    /// Title.
    pub title: &'static str,
    /// Hint.
    pub hint: &'static str,
    /// Submit label.
    pub submit: &'static str,
    /// Submit label while busy.
    pub submit_busy: &'static str,
    /// Toggle button.
    pub toggle: &'static str,
    /// Password placeholder.
    pub password_placeholder: &'static str,
    /// Prefix of the server line.
    pub server_line: &'static str,
}

/// Wording of a mode.
pub fn mode_text(mode: &crate::SignInMode) -> ModeText {
    match mode {
        crate::SignInMode::SignIn => ModeText {
            title: "Sign in",
            hint: "Enter your login id and password.",
            submit: "Sign in",
            submit_busy: "Signing in…",
            toggle: "Create an account",
            password_placeholder: "password",
            server_line: "Signing in to ",
        },
        crate::SignInMode::Register => ModeText {
            title: "Create account",
            hint: "Pick a login id and password, and enter the server's admin token. The account it creates is an admin.",
            submit: "Create account",
            submit_busy: "Creating account…",
            toggle: "Back to sign in",
            password_placeholder: "at least 6 characters",
            server_line: "Creating an account on ",
        },
        crate::SignInMode::Totp => ModeText {
            title: "Two-factor sign-in",
            hint: "Enter the 6-digit code from your authenticator app — or one of your recovery codes.",
            submit: "Verify",
            submit_busy: "Verifying…",
            toggle: "Back to sign in",
            password_placeholder: "",
            server_line: "Signing in to ",
        },
    }
}

/// `Sign in with <label>`.
pub fn provider_button(label: &str) -> String {
    format!("Sign in with {label}")
}

/// The status line for a failed join (ui.md 3.3 and 3.4). A forbidden join on a non-default
/// zone is worded by the controller, which knows the zone; this is the default-zone wording.
pub fn join_failure_text(f: &JoinFailure) -> String {
    match f {
        JoinFailure::Auth => STATUS_SESSION_EXPIRED.to_owned(),
        JoinFailure::Forbidden => STATUS_ZONE_PRIVATE.to_owned(),
        JoinFailure::ZoneLocked => "connection failed: zone-locked".to_owned(),
        JoinFailure::Timeout => "connection failed: timed out waiting for the server".to_owned(),
        JoinFailure::Untrusted(p) => {
            format!("connection failed: certificate not trusted for {}", p.host)
        }
        JoinFailure::Other(m) => format!("connection failed: {m}"),
    }
}
