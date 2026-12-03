//! Where the Mumble configuration lives: pluggable, so the embedding client decides.
//!
//! New in the port. In `native/` the controller wrote `mumble.json` to a path it was given
//! (`native/crates/pa-mumble/src/service.rs`, `MumbleEnv::settings_path`) and the app wrote the
//! two secrets to the OS keychain through `pa_platform::SecretStore`
//! (`native/crates/pa-platform/src/lib.rs`, used by `pa-app/src/voice/real.rs`). Here both are
//! traits the controller writes through, so a Bevy client can keep them in a file, its own settings
//! store, or a keychain:
//!
//! * [`SettingsStore`]: `mumble.json` (never holds a secret). [`FileSettingsStore`] is the native
//!   behaviour, [`MemorySettingsStore`] keeps it in memory.
//! * [`SecretStore`]: the server password and the certificate passphrase under [`PASSWORD_KEY`] and
//!   [`PASSPHRASE_KEY`]. [`MemorySecretStore`] is the in-memory one; a keychain implementation is
//!   the application's (the `keyring` crate fits the trait directly).
//!
//! The per-preference store (`pa-mb-*` keys) is [`crate::PrefStore`], unchanged from `native/`.

use crate::settings::{Secrets, Settings};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// The secret store's key for the Mumble server password (the native client's keychain entry).
pub const PASSWORD_KEY: &str = "mumble-password";
/// The secret store's key for the PKCS#12 passphrase.
pub const PASSPHRASE_KEY: &str = "mumble-passphrase";

/// Persists [`Settings`] (without secrets: they are `#[serde(skip)]`).
pub trait SettingsStore: Send + Sync {
    /// The stored settings, `None` when nothing was saved yet.
    fn load(&self) -> Option<Settings>;
    /// Writes the settings.
    fn save(&self, settings: &Settings) -> std::io::Result<()>;
}

/// `mumble.json` at a path (the native client's behaviour: parsed leniently, written atomically).
#[derive(Debug, Clone)]
pub struct FileSettingsStore(pub PathBuf);

impl SettingsStore for FileSettingsStore {
    fn load(&self) -> Option<Settings> {
        std::fs::read_to_string(&self.0).ok().map(|t| Settings::parse(&t))
    }

    fn save(&self, settings: &Settings) -> std::io::Result<()> {
        settings.save(&self.0)
    }
}

/// Settings held in memory (tests, or a client that persists elsewhere by watching saves).
#[derive(Debug, Default)]
pub struct MemorySettingsStore(Mutex<Option<String>>);

impl MemorySettingsStore {
    /// The last saved `mumble.json` text.
    pub fn json(&self) -> Option<String> {
        self.0.lock().ok().and_then(|g| g.clone())
    }
}

impl SettingsStore for MemorySettingsStore {
    fn load(&self) -> Option<Settings> {
        self.json().map(|t| Settings::parse(&t))
    }

    fn save(&self, settings: &Settings) -> std::io::Result<()> {
        if let Ok(mut g) = self.0.lock() {
            *g = Some(settings.to_json());
        }
        Ok(())
    }
}

/// A secret store (the shape of the native client's `pa_platform::SecretStore`).
pub trait SecretStore: Send + Sync {
    /// Whether the store can hold a secret right now.
    fn available(&self) -> bool;
    /// Reads a secret; `Ok(None)` when there is none.
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    /// Writes a secret.
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    /// Deletes a secret (absent is not an error).
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// Secrets in memory.
#[derive(Debug, Default)]
pub struct MemorySecretStore(Mutex<BTreeMap<String, String>>);

impl SecretStore for MemorySecretStore {
    fn available(&self) -> bool {
        true
    }

    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|e| e.to_string())?
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?.remove(key);
        Ok(())
    }
}

/// Reads both secrets (a missing or unreadable one is `""`).
pub fn load_secrets(store: &dyn SecretStore) -> Secrets {
    let get = |k| store.get(k).ok().flatten().unwrap_or_default();
    Secrets {
        password: get(PASSWORD_KEY),
        passphrase: get(PASSPHRASE_KEY),
    }
}

/// Writes both secrets; an empty one is deleted.
pub fn store_secrets(store: &dyn SecretStore, secrets: &Secrets) -> Result<(), String> {
    for (key, value) in [(PASSWORD_KEY, &secrets.password), (PASSPHRASE_KEY, &secrets.passphrase)] {
        if value.is_empty() {
            store.delete(key)?;
        } else {
            store.set(key, value)?;
        }
    }
    Ok(())
}

/// The settings to start with: the stored ones (or the defaults) with the stored secrets.
pub fn load_settings(settings: Option<&dyn SettingsStore>, secrets: Option<&dyn SecretStore>) -> Settings {
    let mut s = settings.and_then(|s| s.load()).unwrap_or_default();
    if let Some(store) = secrets {
        s.secrets = load_secrets(store);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_round_trip_and_empty_deletes() {
        let store = MemorySecretStore::default();
        let s = Secrets {
            password: "pw".into(),
            passphrase: String::new(),
        };
        store_secrets(&store, &s).unwrap();
        assert_eq!(load_secrets(&store), s);
        assert_eq!(store.get(PASSPHRASE_KEY).unwrap(), None);
    }

    #[test]
    fn settings_store_never_holds_secrets() {
        let store = MemorySettingsStore::default();
        let mut s = Settings {
            host: "h".into(),
            ..Settings::default()
        };
        s.secrets.password = "pw".into();
        store.save(&s).unwrap();
        assert!(!store.json().unwrap().contains("pw"));
        let back = load_settings(Some(&store), None);
        assert_eq!(back.host, "h");
        assert!(back.secrets.password.is_empty());
    }
}
