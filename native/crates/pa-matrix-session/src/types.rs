//! The vocabulary of the session service: what it tells the app, and what the app asks of it.

use std::path::PathBuf;
use std::sync::Arc;

use pa_platform::{Notifier, SecretStore};

use crate::texts;

/// Encryption state as the UI shows it (MATRIX-23, derivation in §4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CryptoState {
    /// No client or no crypto machine.
    Unavailable,
    /// The keys live in memory only (the persistent store could not be used).
    MemoryOnly,
    /// Not known yet, or the check failed (never worded as "never set up").
    #[default]
    Unknown,
    /// The account has no secret storage.
    NeverSetUp,
    /// Secret storage exists and this device has not unlocked it.
    Locked,
    /// An unlock is being checked.
    Unlocking,
    /// The last key or phrase did not open it.
    WrongKey,
    /// Unlocked, or this device already holds what unlocking fetches.
    Ready,
}

impl CryptoState {
    /// The 🔐 attention marker is on for every state except `Ready` (§4.4).
    pub fn needs_attention(self) -> bool {
        self != CryptoState::Ready
    }

    /// The unlock panel shows for these states (MATRIX-24).
    pub fn shows_unlock_panel(self) -> bool {
        matches!(
            self,
            CryptoState::Locked | CryptoState::WrongKey | CryptoState::Unlocking
        )
    }

    /// The lock in the header and room rows is the warning variant (MATRIX-34).
    pub fn lock_is_warning(self) -> bool {
        matches!(self, CryptoState::Locked | CryptoState::Unavailable)
    }

    /// The title of the 🔒 for an encrypted room (MATRIX-34).
    pub fn lock_title(self) -> &'static str {
        if self.lock_is_warning() {
            texts::E2EE_TITLE_WARN
        } else {
            texts::E2EE_TITLE
        }
    }
}

/// How the connection strip reads (MATRIX-22, §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnStatus {
    /// Before the first sync request.
    Connecting,
    /// Before the first complete sync.
    Syncing,
    /// Syncing normally.
    Connected,
    /// A sync request failed; retrying.
    Reconnecting,
    /// The OS says there is no network.
    Offline,
    /// Signed out.
    SignedOut,
}

/// The colour of the strip's dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    /// Green.
    Live,
    /// Grey.
    Off,
    /// Amber.
    Warn,
}

impl ConnStatus {
    /// The label.
    pub fn label(self) -> &'static str {
        match self {
            ConnStatus::Connecting => texts::CONNECTING,
            ConnStatus::Syncing => texts::SYNCING,
            ConnStatus::Connected => texts::CONNECTED,
            ConnStatus::Reconnecting => texts::RECONNECTING,
            ConnStatus::Offline => texts::OFFLINE,
            ConnStatus::SignedOut => texts::SIGNED_OUT,
        }
    }

    /// The dot class: connected is live, offline off, syncing / reconnecting / connecting warn.
    pub fn dot(self) -> Dot {
        match self {
            ConnStatus::Connected => Dot::Live,
            ConnStatus::Offline | ConnStatus::SignedOut => Dot::Off,
            _ => Dot::Warn,
        }
    }

    /// `Retry now` is offered while reconnecting or offline.
    pub fn offers_retry(self) -> bool {
        matches!(self, ConnStatus::Reconnecting | ConnStatus::Offline)
    }
}

/// Why the session did not start (boot state other than `ok`, MATRIX-18..20). The login view shows
/// the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootRefusal {
    /// Another process holds the store.
    LockedOut,
    /// A sign-out did not finish; the view offers `Start fresh`.
    WipePending,
    /// Neither crypto store opened; carries the reason.
    Failed(String),
}

impl BootRefusal {
    /// The line shown in the login view.
    pub fn message(&self) -> String {
        match self {
            BootRefusal::LockedOut => texts::LOCKED_OUT.to_owned(),
            BootRefusal::WipePending => texts::WIPE_PENDING.to_owned(),
            BootRefusal::Failed(reason) => format!("Encryption unavailable — {reason}"),
        }
    }
}

/// Session lifecycle signals.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionSignal {
    /// No stored session: show the login.
    SignedOut,
    /// The client is booting; the strip shows this phase instead of the status label (`None`
    /// clears it when the boot returns).
    Phase(Option<String>),
    /// The boot was refused (the login view shows the message).
    Refused(BootRefusal),
    /// Logged in; the store and sync are starting.
    Ready {
        /// Own mxid.
        user_id: String,
        /// This device.
        device_id: String,
    },
    /// Sync state for the connection strip (§4.2).
    Connection {
        /// The strip's state.
        status: ConnStatus,
        /// Connected.
        online: bool,
        /// Detail text, if any.
        detail: Option<String>,
    },
    /// The non-fatal warning under the strip (MATRIX-20, MATRIX-18), or `None` to clear it.
    Warning(Option<String>),
    /// Crypto changed.
    Crypto(CryptoState),
    /// The crypto layer needs the recovery key or phrase (MATRIX-25): jump to the encryption view
    /// with the unlock field focused. `has_passphrase` picks the label.
    SecretRequest {
        /// Whether the key offers a passphrase.
        has_passphrase: bool,
    },
    /// The device list changed.
    Devices,
    /// An incoming verification (toast and persistent line only; never accepted, MATRIX-31).
    VerificationRequest {
        /// From.
        from: String,
    },
    /// The session ended without the user asking (§4.5).
    LoggedOut {
        /// The session expired (as opposed to a manual sign-out).
        expired: bool,
        /// Soft logout: the keys were kept and the next login re-adopts the device.
        soft: bool,
    },
    /// Some encryption data could not be deleted; the banner stays for the rest of the run.
    WipeFailed,
    /// Anything the app should say.
    Error(String),
}

/// Login form input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginRequest {
    /// The homeserver as typed (normalised, well-known discovered).
    pub homeserver: String,
    /// User, untrimmed.
    pub user: String,
    /// Password, untrimmed.
    pub password: String,
}

/// Where the Matrix data lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePaths {
    /// The Matrix directory under the native data directory: sessions, stores, locks, prefs.
    pub dir: PathBuf,
}

/// The OS services the session uses. The scaffold took `&Platform`; a task cannot borrow one, and
/// `Platform` owns its services as boxes, so the app moves the three it hands over into an `Arc`.
#[derive(Clone)]
pub struct SessionServices {
    /// The OS secret store (access token, store keys). Without one nothing persists.
    pub secrets: Arc<dyn SecretStore>,
    /// Desktop notifications.
    pub notifier: Arc<dyn Notifier>,
    /// Requests the user's attention (flash / bounce); `None` where the host has no window yet.
    pub attention: Arc<dyn Fn() + Send + Sync>,
}

impl SessionServices {
    /// Services that do nothing and keep nothing (headless, tests).
    pub fn null() -> SessionServices {
        SessionServices {
            secrets: Arc::new(pa_platform::null::NullSecretStore),
            notifier: Arc::new(pa_platform::null::NullNotifier),
            attention: Arc::new(|| {}),
        }
    }
}

/// What the login view learns from discovery and the flow probe (MATRIX-09, MATRIX-10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    /// The address that will be used.
    pub homeserver: crate::homeserver::HsUrl,
    /// `Signing in to <origin>` when discovery changed the origin.
    pub hint: Option<String>,
}

/// The outcome of an unlock attempt (MATRIX-24).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnlockOutcome {
    /// Unlocked.
    Ok,
    /// The key or phrase did not open the store.
    WrongKey,
    /// The input is not a recovery key and the account has no passphrase.
    NoPassphrase,
    /// No key description, derivation failed, or the check threw.
    Error,
}

impl UnlockOutcome {
    /// The line under the field, if any.
    pub fn text(self) -> Option<&'static str> {
        match self {
            UnlockOutcome::Ok => None,
            UnlockOutcome::WrongKey => Some(texts::WRONG_KEY),
            UnlockOutcome::NoPassphrase => Some(texts::KEY_NOT_A_PHRASE),
            UnlockOutcome::Error => Some(texts::UNLOCK_ERROR),
        }
    }
}

/// The result of set-up recovery (MATRIX-26).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetUpOutcome {
    /// A new recovery key; the view reveals it once.
    Created {
        /// The key, base58 in groups of four.
        key: String,
    },
    /// Secret storage already existed: toast and focus the unlock field.
    AlreadySetUp,
}

/// The key backup as the chip shows it (MATRIX-27).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BackupStatus {
    /// The server's backup version, when this device is connected to one.
    pub version: Option<String>,
    /// Whether the backup is active on this device.
    pub active: bool,
}

impl BackupStatus {
    /// The chip text.
    pub fn chip(&self) -> String {
        match (&self.version, self.active) {
            (Some(v), true) => format!("Backup v{v} — active"),
            (None, true) => "Backup active".to_owned(),
            _ => "Not connected".to_owned(),
        }
    }
}

/// A device in the read-only panel (MATRIX-30).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Device id.
    pub device_id: String,
    /// The display name its owner chose (remote text).
    pub display_name: Option<String>,
    /// The ed25519 fingerprint.
    pub ed25519: String,
    /// Cross-signing verified.
    pub verified: bool,
    /// This device.
    pub is_current: bool,
}

/// The device panel's data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Devices {
    /// This device.
    pub own: DeviceInfo,
    /// Every other device of the account.
    pub others: Vec<DeviceInfo>,
}

/// What the three thread switches of MATRIX-102 came out as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ServerFeatures {
    /// MSC3440 / v1.4: threads.
    pub threads: bool,
    /// MSC3856 / v1.4: the server's thread list.
    pub thread_list: bool,
    /// MSC3715 / v1.4: forward pagination of a thread.
    pub thread_forward_pagination: bool,
}

impl ServerFeatures {
    /// MATRIX-102: `versions` containing `v1.4` or later turns all three on; otherwise each comes
    /// from its own `unstable_features` flag (plain or `.stable`).
    pub fn from_versions(versions: &[String], unstable: &dyn Fn(&str) -> bool) -> ServerFeatures {
        let at_least_1_4 = versions.iter().any(|v| {
            let Some(rest) = v.strip_prefix('v') else {
                return false;
            };
            let mut it = rest.split('.');
            let (Some(maj), Some(min)) = (it.next(), it.next()) else {
                return false;
            };
            match (maj.parse::<u32>(), min.parse::<u32>()) {
                (Ok(a), Ok(b)) => (a, b) >= (1, 4),
                _ => false,
            }
        });
        let flag = |name: &str| unstable(name) || unstable(&format!("{name}.stable"));
        ServerFeatures {
            threads: at_least_1_4 || flag("org.matrix.msc3440"),
            thread_list: at_least_1_4 || flag("org.matrix.msc3856"),
            thread_forward_pagination: at_least_1_4 || flag("org.matrix.msc3715"),
        }
    }
}

/// What the session views ask for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects.
    Kit(pa_kit::KitIntent),
    /// Log in.
    Login(LoginRequest),
    /// Log out (`hard` is the manual sign-out that wipes this device's keys).
    Logout {
        /// Wipe the store.
        hard: bool,
    },
    /// Unlock with a recovery key or phrase.
    Unlock(String),
    /// Cancel a pending secret request.
    CancelUnlock,
    /// Set up recovery.
    SetUpRecovery,
    /// The user saved the revealed key.
    KeySaved,
    /// Connect the key backup.
    ConnectBackup,
    /// Restore keys from the backup.
    RestoreBackup,
    /// Export room keys with this passphrase.
    ExportKeys {
        /// Passphrase.
        passphrase: String,
    },
    /// Choose a key file to import.
    ChooseKeyFile,
    /// Import the chosen file with this passphrase.
    ImportKeys {
        /// Passphrase.
        passphrase: String,
    },
    /// Retry the sync now.
    RetryNow,
    /// Start fresh (pending wipe).
    StartFresh,
    /// Retry the recovery status check.
    RetryRecoveryCheck,
    /// Open the encryption view (🔐).
    OpenEncryption,
    /// Change the profile picture (own avatar in the strip).
    ChangePicture,
    /// The strip's 🔔: open the notification preferences.
    OpenNotifications,
    /// The strip's ⎋ or the encryption view's `Sign out`: ask for the confirmation
    /// ([`crate::views::sign_out_confirm`]); a yes becomes `Logout { hard: true }`.
    AskSignOut,
    /// `◀ Back to chats` of the encryption view.
    Back,
    /// `Clear` beside the chosen key file (the view clears its own fields, the app forgets the
    /// file).
    ClearKeyFile,
    /// The homeserver field settled for 300 ms or lost focus (MATRIX-09): run discovery and show
    /// the hint.
    Discover(String),
    /// `Try a different homeserver` (MATRIX-10): the form comes back.
    TryDifferentServer,
}
