//! Local TimeTracking configuration (SHELL-33, SHELL-34, SHELL-35), ported from
//! `desktop/src/timetracking/settings.ts`.
//!
//! Nothing here ever reaches the pixel-agents server: the address and user name live in
//! `timetracking.json`, the password in the OS secret store (never a file, never plaintext: with
//! no store it is refused). The password must be replayable, because the API's access tokens live
//! 300 seconds, so it is kept where the user's own machine can protect it.

use std::path::PathBuf;
use std::sync::Arc;

use pa_platform::{AppPaths, SecretStore};
use pa_shared::js::{trim, truncate_utf16};
use serde_json::Value;

use crate::fsutil::{atomic_write, read_small};

/// The settings file.
pub const SETTINGS_FILE: &str = "timetracking.json";
/// Key of the password in the secret store.
pub const PASSWORD_KEY: &str = "timetracking-password";
/// Longest accepted raw server address (UTF-16 units).
pub const MAX_BASE_URL: usize = 300;
/// Longest user name.
pub const MAX_USERNAME: usize = 200;
const MAX_FILE: u64 = 64 * 1024;

/// `normalizeBaseUrl`: an http(s) URL as an origin plus path, trailing slashes then a trailing
/// `/api` removed, query and fragment dropped; `''` for anything else.
pub fn normalize_base_url(raw: &str) -> String {
    pa_platform::import::normalize_base_url(raw).unwrap_or_default()
}

/// `{baseUrl, username}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TtSettings {
    /// Normalised server address, `''` when unset.
    pub base_url: String,
    /// User name, at most 200 UTF-16 units.
    pub username: String,
}

/// What a caller changes: `None` keeps the stored value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingsPatch {
    /// New address (normalised on save).
    pub base_url: Option<String>,
    /// New user name (trimmed on save).
    pub username: Option<String>,
    /// New password; `Some("")` clears it.
    pub password: Option<String>,
}

/// `TimeTrackingSettingsView`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingsView {
    /// Address.
    pub base_url: String,
    /// User name.
    pub username: String,
    /// A password is stored (it is never read back, only replaced).
    pub has_password: bool,
    /// The secret store can hold one right now.
    pub keychain_available: bool,
    /// Address, user name and password are all present.
    pub configured: bool,
}

/// Full credentials: present only when all three parts are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    /// Address.
    pub base_url: String,
    /// User name.
    pub username: String,
    /// Password.
    pub password: String,
}

fn cap_username(s: &str) -> String {
    truncate_utf16(s, MAX_USERNAME).to_owned()
}

/// The store of one account's settings and password.
#[derive(Clone)]
pub struct SettingsStore {
    paths: AppPaths,
    secrets: Arc<dyn SecretStore>,
}

impl SettingsStore {
    /// A store over the state directory and the OS secret store.
    pub fn new(paths: AppPaths, secrets: Arc<dyn SecretStore>) -> SettingsStore {
        SettingsStore { paths, secrets }
    }

    fn file(&self) -> PathBuf {
        self.paths.data_dir.join(SETTINGS_FILE)
    }

    /// Parses the file's text: invalid JSON gives defaults; the address is normalised, the user
    /// name taken as is (NOT trimmed on load) and cut to 200 units.
    pub fn parse(text: &str) -> TtSettings {
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            return TtSettings::default();
        };
        TtSettings {
            base_url: v
                .get("baseUrl")
                .and_then(Value::as_str)
                .map(normalize_base_url)
                .unwrap_or_default(),
            username: v
                .get("username")
                .and_then(Value::as_str)
                .map(cap_username)
                .unwrap_or_default(),
        }
    }

    /// `loadTimeTrackingSettings`: a missing or unreadable file is the defaults.
    pub fn load(&self) -> TtSettings {
        read_small(&self.file(), MAX_FILE)
            .map(|t| SettingsStore::parse(&t))
            .unwrap_or_default()
    }

    /// `saveTimeTrackingSettings`: merged over the current values, the address normalised, the
    /// user name trimmed and cut, written as compact JSON. A failed write is an error.
    pub fn save(&self, patch: &SettingsPatch) -> std::io::Result<TtSettings> {
        let current = self.load();
        let next = TtSettings {
            base_url: patch
                .base_url
                .as_deref()
                .map_or(current.base_url.clone(), normalize_base_url),
            username: patch
                .username
                .as_deref()
                .map_or(current.username.clone(), |u| cap_username(trim(u))),
        };
        let text = format!(
            "{{\"baseUrl\":{},\"username\":{}}}",
            serde_json::to_string(&next.base_url).unwrap_or_else(|_| "\"\"".to_owned()),
            serde_json::to_string(&next.username).unwrap_or_else(|_| "\"\"".to_owned()),
        );
        atomic_write(&self.file(), text.as_bytes())?;
        Ok(next)
    }

    /// Whether the secret store can encrypt right now (SHELL-14).
    pub fn keychain_available(&self) -> bool {
        self.secrets.available()
    }

    /// The stored password, or `''` when there is none, the store is unavailable, or it cannot be
    /// read: the user is asked to re-enter it rather than locked out.
    pub fn load_password(&self) -> String {
        if !self.keychain_available() {
            return String::new();
        }
        self.secrets
            .get(PASSWORD_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Persists (or, with `''`, clears) the password. With no secret store it is refused rather
    /// than written to a file.
    pub fn save_password(&self, password: &str) -> Result<(), String> {
        if password.is_empty() {
            return self.secrets.delete(PASSWORD_KEY).map_err(|e| e.to_string());
        }
        if !self.keychain_available() {
            return Err(
                "no system keychain available; refusing to store the password in plaintext"
                    .to_owned(),
            );
        }
        self.secrets
            .set(PASSWORD_KEY, password)
            .map_err(|e| e.to_string())
    }

    /// "Disconnect": forgets everything.
    pub fn clear(&self) {
        let _ = self.secrets.delete(PASSWORD_KEY);
        let _ = std::fs::remove_file(self.file());
    }

    /// Full credentials, or `None` when any part is missing.
    pub fn credentials(&self) -> Option<Credentials> {
        let s = self.load();
        if s.base_url.is_empty() || s.username.is_empty() {
            return None;
        }
        let password = self.load_password();
        (!password.is_empty()).then_some(Credentials {
            base_url: s.base_url,
            username: s.username,
            password,
        })
    }

    /// `settingsView`.
    pub fn view(&self) -> SettingsView {
        let s = self.load();
        let has_password = !self.load_password().is_empty();
        SettingsView {
            configured: !s.base_url.is_empty() && !s.username.is_empty() && has_password,
            base_url: s.base_url,
            username: s.username,
            has_password,
            keychain_available: self.keychain_available(),
        }
    }
}
