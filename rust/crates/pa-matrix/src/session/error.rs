//! The error model (MATRIX-13, MATRIX-101).
//!
//! The TypeScript client normalises everything it catches into `{status, errcode, message,
//! retryAfterMs, softLogout}` and words it with one function (`describeError`). That function is
//! ported exactly as [`describe_error`], and the table of its behaviour is pinned against the
//! original by `tests/fixtures/describe_error.json`.
//!
//! What is NOT reproduced is the routing defect the spec documents in MATRIX-101: the TypeScript
//! gives status 0 to every non-SDK error, so a locally worded error ("Cancelled.", "That message
//! is no longer loaded.") that goes through `describeError` is displayed as "Could not reach ...
//! (CORS)", and every `M_FORBIDDEN` outside login reads "Wrong user name or password.". Owner
//! decision 1 (2026-11-27) is that a defect is fixed, not reproduced: [`ErrorOrigin`] keeps a local
//! error apart from a failed request, and [`text_for`] words each surface accordingly (DEV-MXS-01).
//!
//! Ported from `native/crates/pa-matrix-session/src/error.rs`.

use crate::session::texts;

/// Where an error came from. The TypeScript has no such field, which is the whole defect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ErrorOrigin {
    /// The homeserver answered with an error status.
    #[default]
    Homeserver,
    /// The request itself failed (connection, TLS, timeout, an answer that is not Matrix).
    Transport,
    /// This client refused or failed locally and worded the error itself.
    Local,
}

/// `{status, errcode, message, retry_after_ms, soft_logout}` with the same "status 0 means the
/// request never got an answer" rule as the TypeScript `MatrixError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    /// HTTP status; 0 for anything that is not an HTTP answer.
    pub status: u16,
    /// `errcode`, empty when unknown.
    pub errcode: String,
    /// The text to show when nothing better applies; empty when the server sent none.
    pub message: String,
    /// `retry_after_ms` of a rate limit.
    pub retry_after_ms: Option<u64>,
    /// `soft_logout` of an `M_UNKNOWN_TOKEN`.
    pub soft_logout: bool,
    /// Where it came from.
    pub origin: ErrorOrigin,
}

impl ApiError {
    /// An answer of the homeserver.
    pub fn http(status: u16, errcode: &str, message: &str) -> ApiError {
        ApiError {
            status,
            errcode: errcode.to_owned(),
            message: message.to_owned(),
            retry_after_ms: None,
            soft_logout: false,
            origin: ErrorOrigin::Homeserver,
        }
    }

    /// A request that never got an answer (`new MatrixError(0, 'M_NETWORK', msg)`).
    pub fn transport(message: &str) -> ApiError {
        ApiError {
            status: 0,
            errcode: "M_NETWORK".to_owned(),
            message: message.to_owned(),
            retry_after_ms: None,
            soft_logout: false,
            origin: ErrorOrigin::Transport,
        }
    }

    /// An error this client worded itself.
    pub fn local(message: &str) -> ApiError {
        ApiError {
            status: 0,
            errcode: String::new(),
            message: message.to_owned(),
            retry_after_ms: None,
            soft_logout: false,
            origin: ErrorOrigin::Local,
        }
    }

    /// `soft_logout: true`.
    pub fn with_soft_logout(mut self, soft: bool) -> ApiError {
        self.soft_logout = soft;
        self
    }

    /// `retry_after_ms`.
    pub fn with_retry_after(mut self, ms: Option<u64>) -> ApiError {
        self.retry_after_ms = ms;
        self
    }

    /// `status == 0`: the request got no answer (`isNetwork`).
    pub fn is_network(&self) -> bool {
        self.status == 0
    }

    /// `M_UNKNOWN_TOKEN` or a soft logout (`isUnknownToken`).
    pub fn is_unknown_token(&self) -> bool {
        self.errcode == "M_UNKNOWN_TOKEN" || self.soft_logout
    }

    /// Converts what matrix-sdk reports.
    pub fn from_sdk(e: &matrix_sdk::Error) -> ApiError {
        use matrix_sdk::ruma::api::error::{ErrorBody, ErrorKind, RetryAfter, StandardErrorBody};
        if let Some(api) = e.as_client_api_error() {
            let (errcode, message, kind) = match &api.body {
                ErrorBody::Standard(StandardErrorBody { kind, message, .. }) => {
                    (kind.errcode().to_string(), message.clone(), Some(kind.clone()))
                }
                _ => (String::new(), String::new(), None),
            };
            let mut out = ApiError::http(api.status_code.as_u16(), &errcode, &message);
            match kind {
                Some(ErrorKind::UnknownToken(d)) => out.soft_logout = d.soft_logout,
                Some(ErrorKind::LimitExceeded(d)) => {
                    out.retry_after_ms = match d.retry_after {
                        Some(RetryAfter::Delay(dur)) => u64::try_from(dur.as_millis()).ok(),
                        _ => None,
                    };
                }
                _ => {}
            }
            return out;
        }
        match e {
            matrix_sdk::Error::Http(h) => match h.as_ref() {
                matrix_sdk::HttpError::Reqwest(r) => ApiError::transport(&chain(r)),
                other => ApiError::local(&other.to_string()),
            },
            other => ApiError::local(&other.to_string()),
        }
    }
}

fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let s = c.to_string();
        if !out.contains(&s) {
            out.push_str(": ");
            out.push_str(&s);
        }
        cur = c.source();
    }
    out
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", describe_error(self, ""))
    }
}

impl std::error::Error for ApiError {}

/// MATRIX-13, exactly as `describeError` words it: keyed on status and errcode, never on where
/// the error came from. `host` is `host[:port]` as the calling surface derives it.
pub fn describe_error(e: &ApiError, host: &str) -> String {
    if e.is_network() {
        return texts::network_unreachable(host);
    }
    if e.errcode == "M_FORBIDDEN" {
        return texts::WRONG_CREDENTIALS.to_owned();
    }
    if e.errcode == "M_LIMIT_EXCEEDED" {
        return texts::TOO_MANY_ATTEMPTS.to_owned();
    }
    if e.is_unknown_token() {
        return texts::SESSION_EXPIRED.to_owned();
    }
    if e.message.is_empty() {
        texts::SOMETHING_WENT_WRONG.to_owned()
    } else {
        e.message.clone()
    }
}

/// How a surface words an error (MATRIX-101).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sink {
    /// Through `describeError` (the MATRIX-13 rewrite).
    Described,
    /// The error's own message, no rewrite.
    Raw,
}

/// Every surface that shows an error from the homeserver or the crypto layer, as MATRIX-101 lists
/// them. The panel crates name the surface when they ask for text; the routing lives here once, so
/// it is decided once for all surfaces, as the spec requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    /// The login error line (host from the raw field).
    Login,
    /// Accept / Decline under an invitation row.
    InviteAnswer,
    /// Edit-save toast.
    EditSave,
    /// Reaction toggle toast.
    ReactionToggle,
    /// Delete toast.
    Delete,
    /// Leave-room toast.
    LeaveRoom,
    /// Create-DM toast.
    CreateDm,
    /// Profile-picture toast.
    ProfilePicture,
    /// Room-picture toast.
    RoomPicture,
    /// Members load error.
    MembersLoad,
    /// Invite error.
    InviteSend,
    /// DM directory search error.
    DmSearch,
    /// New-group error.
    NewGroup,
    /// Join error (after its own M_FORBIDDEN / M_NOT_FOUND mapping, which the caller applies).
    Join,
    /// Set-up-recovery error (host = MXID server name).
    SetUpRecovery,
    /// An exception escaping unlock.
    UnlockException,
    /// Connect-backup toast.
    BackupConnect,
    /// Restore-backup toast.
    BackupRestore,
    /// Key-import errors other than the three key-file kinds.
    KeyImport,
    /// Key-export errors.
    KeyExport,
    /// Picture-row caption and file/video chip error.
    TimelineMedia,
    /// Media-overview tile / file error.
    MediaOverview,
    /// The upload status line under the composer.
    UploadStatus,
    /// Clipboard toasts and the lightbox copy tooltip.
    Clipboard,
    /// `Could not load messages. <error>`.
    TimelineLoad,
    /// `Couldn't load older threads — <error>`.
    ThreadsList,
    /// Unlock's own `Couldn't check that key — try again.` family.
    UnlockOwn,
}

impl Surface {
    /// Which of the two sinks the TypeScript uses for this surface.
    pub fn sink(self) -> Sink {
        use Surface::*;
        match self {
            Login | InviteAnswer | EditSave | ReactionToggle | Delete | LeaveRoom | CreateDm | ProfilePicture
            | RoomPicture | MembersLoad | InviteSend | DmSearch | NewGroup | Join | SetUpRecovery | UnlockException
            | BackupConnect | BackupRestore | KeyImport | KeyExport => Sink::Described,
            TimelineMedia | MediaOverview | UploadStatus | Clipboard | TimelineLoad | ThreadsList | UnlockOwn => {
                Sink::Raw
            }
        }
    }
}

/// The text a surface shows for an error. The fix of MATRIX-101 (DEV-MXS-01):
///
/// - a **local** error shows its own words on every surface (the TypeScript shows the CORS
///   sentence for it, which says the wrong thing about what went wrong);
/// - a refused request (`M_FORBIDDEN`) says "Wrong user name or password." only where a password
///   is involved (login), and otherwise the server's own text, or a plain permission sentence when
///   it sent none;
/// - everything else is MATRIX-13 exactly.
pub fn text_for(surface: Surface, e: &ApiError, host: &str) -> String {
    if surface.sink() == Sink::Raw {
        return if e.message.is_empty() {
            texts::SOMETHING_WENT_WRONG.to_owned()
        } else {
            e.message.clone()
        };
    }
    if e.origin == ErrorOrigin::Local && !e.message.is_empty() {
        return e.message.clone();
    }
    if e.errcode == "M_FORBIDDEN" && !e.is_network() && !matches!(surface, Surface::Login) {
        return if e.message.is_empty() {
            texts::NOT_ALLOWED.to_owned()
        } else {
            e.message.clone()
        };
    }
    describe_error(e, host)
}

/// `hostFromInput` (MatrixUI.ts:1193): the host the login view names in a network error, from the
/// raw field. Trimmed; without a `scheme://` prefix `https://` is prepended; the parsed URL's host
/// (with port), else the trimmed input.
pub fn host_from_input(raw: &str) -> String {
    let trimmed = raw.trim();
    let has_scheme = starts_with_scheme(trimmed);
    let with_scheme = if has_scheme {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    match url::Url::parse(&with_scheme) {
        Ok(u) => {
            let host = match (u.host_str(), u.port()) {
                (Some(h), Some(p)) => format!("{h}:{p}"),
                (Some(h), None) => h.to_owned(),
                _ => String::new(),
            };
            if host.is_empty() { trimmed.to_owned() } else { host }
        }
        Err(_) => trimmed.to_owned(),
    }
}

/// `/^[a-z][a-z0-9+.-]*:\/\//i`.
fn starts_with_scheme(s: &str) -> bool {
    let Some(i) = s.find("://") else {
        return false;
    };
    let mut chars = s[..i].chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// `hostFromMxid` (EncryptionUI.ts:1020): the part after the first `:`.
pub fn host_from_mxid(mxid: &str) -> String {
    match mxid.find(':') {
        Some(i) => mxid[i + 1..].to_owned(),
        None => mxid.to_owned(),
    }
}

/// `host[:port]` of a base URL (what the rest of the panel passes as the host).
pub fn host_of_base_url(base_url: &str) -> String {
    match url::Url::parse(base_url) {
        Ok(u) => match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_owned(),
            _ => String::new(),
        },
        Err(_) => String::new(),
    }
}

/// Every error a [`crate::session::SessionHandle`] call can end in.
#[derive(Debug, Clone, thiserror::Error)]
pub enum MatrixError {
    /// Another process holds the store (single writer, MATRIX-18).
    #[error("{}", texts::LOCKED_OUT)]
    LockedOut,
    /// A sign-out did not finish and the namespace is still wiped-pending (MATRIX-19).
    #[error("{}", texts::WIPE_PENDING)]
    WipePending,
    /// Neither the persistent nor the memory crypto store could be opened (MATRIX-20).
    #[error("Encryption unavailable — {0}")]
    EncryptionUnavailable(String),
    /// The typed homeserver address is not usable (MATRIX-08). The text is the message.
    #[error("{0}")]
    Address(String),
    /// The homeserver only offers SSO (MATRIX-10).
    #[error("{}", texts::SSO_ONLY)]
    SsoOnly,
    /// A request failed or the homeserver refused it.
    #[error("{0}")]
    Api(ApiError),
    /// Not signed in / no client.
    #[error("Not signed in.")]
    NotSignedIn,
    /// Encryption is not available in this session (no crypto machine).
    #[error("{}", texts::ENCRYPTION_NOT_AVAILABLE_ERROR)]
    EncryptionNotAvailable,
    /// The user cancelled a prompt.
    #[error("Cancelled.")]
    Cancelled,
    /// The homeserver's UIA needs a stage this client cannot do.
    #[error("Your homeserver needs a sign-in method this client doesn't support.")]
    UnsupportedAuth,
    /// A key file problem, worded as MATRIX-29.
    #[error("{}", .0.text())]
    KeyFile(crate::session::keyfile::KeyFileError),
    /// Anything else, verbatim.
    #[error("{0}")]
    Other(String),
}

impl MatrixError {
    /// The error as the common model (`MatrixError.from`), so a surface can word it.
    pub fn api(&self) -> ApiError {
        match self {
            MatrixError::Api(a) => a.clone(),
            other => ApiError::local(&other.to_string()),
        }
    }

    /// The wording of `surface`; `host` as the surface derives it (MATRIX-13).
    pub fn text_for(&self, surface: Surface, host: &str) -> String {
        text_for(surface, &self.api(), host)
    }
}

impl From<ApiError> for MatrixError {
    fn from(e: ApiError) -> Self {
        MatrixError::Api(e)
    }
}

impl From<&matrix_sdk::Error> for MatrixError {
    fn from(e: &matrix_sdk::Error) -> Self {
        MatrixError::Api(ApiError::from_sdk(e))
    }
}

impl From<matrix_sdk::Error> for MatrixError {
    fn from(e: matrix_sdk::Error) -> Self {
        MatrixError::Api(ApiError::from_sdk(&e))
    }
}
