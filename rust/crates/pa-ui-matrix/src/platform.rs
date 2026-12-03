//! Where the Matrix session keeps things, per target.
//!
//! - **Native**: records, the encrypted sqlite stores and the locks in `<data dir>/matrix`
//!   (`$PIXEL_RS_CONFIG_DIR/matrix` when set, else the OS data directory + `pixel-agents-rs`);
//!   secrets (access token, store key) in the OS keyring through `keyring` (Secret Service over
//!   D-Bus on Linux, Keychain, Credential Manager). No keyring → nothing persists and the keys live
//!   in memory for the run, which is pa-matrix's rule.
//! - **Browser**: records in `localStorage` and matrix-sdk's stores in IndexedDB (pa-matrix's
//!   defaults). A browser has no keyring; the TypeScript client kept its session (token included)
//!   in `localStorage`, and so does this one ([`LocalStorageSecrets`]), under its own prefix.
//!
//! Notifications: the browser's `Notification` API. The desktop build links no notification
//! daemon client yet, so there the notifier reports itself unavailable (the unread count still
//! shows in the panel).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pa_matrix::platform::{KvStore, Notifier, PlatformError, SecretStore};
use pa_matrix::session::{SessionServices, StorePaths};

/// The keyring service name.
#[cfg(not(target_arch = "wasm32"))]
pub const KEYRING_SERVICE: &str = "org.pixelagents.rs.matrix";

/// The Matrix directory (native).
#[cfg(not(target_arch = "wasm32"))]
pub fn matrix_dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    if let Some(d) = std::env::var_os("PIXEL_RS_CONFIG_DIR") {
        return Some(PathBuf::from(d).join("matrix"));
    }
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.map(|b| b.join("pixel-agents-rs").join("matrix"))
}

/// The store paths of this target.
#[cfg(not(target_arch = "wasm32"))]
pub fn store_paths() -> StorePaths {
    let dir = matrix_dir().unwrap_or_else(|| std::env::temp_dir().join("pixel-agents-rs-matrix"));
    let _ = pa_matrix::platform::create_private_dir(&dir);
    StorePaths { dir }
}

/// The store paths of this target.
#[cfg(target_arch = "wasm32")]
pub fn store_paths() -> StorePaths {
    StorePaths::default()
}

/// The small records the panel keeps itself (emoji recents): next to the session's.
#[cfg(not(target_arch = "wasm32"))]
pub fn ui_kv() -> Arc<dyn KvStore> {
    Arc::new(pa_matrix::platform::FsKv::new(store_paths().dir.join("ui")))
}

/// The small records the panel keeps itself (emoji recents).
#[cfg(target_arch = "wasm32")]
pub fn ui_kv() -> Arc<dyn KvStore> {
    Arc::new(pa_matrix::platform::LocalStorageKv::new("pa-mx-ui:"))
}

/// The OS services for the session.
pub fn services() -> SessionServices {
    SessionServices {
        secrets: secrets(),
        notifier: Arc::new(PanelNotifier),
        attention: Arc::new(|| {}),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn secrets() -> Arc<dyn SecretStore> {
    Arc::new(KeyringSecrets)
}

#[cfg(target_arch = "wasm32")]
fn secrets() -> Arc<dyn SecretStore> {
    Arc::new(LocalStorageSecrets)
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The OS keyring. Every call runs on a thread of its own: the Linux backend blocks on a runtime of
/// its own, which panics on a thread already driving one (the session calls from its tokio tasks).
#[cfg(not(target_arch = "wasm32"))]
pub struct KeyringSecrets;

#[cfg(not(target_arch = "wasm32"))]
fn off_thread<T: Send>(f: impl FnOnce() -> T + Send) -> Result<T, PlatformError> {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("pa-mx-keyring".into())
            .spawn_scoped(s, f)
            .map_err(|e| PlatformError::Unavailable(format!("keyring thread: {e}")))?
            .join()
            .map_err(|_| PlatformError::Unavailable("the keyring backend panicked".into()))
    })
}

#[cfg(not(target_arch = "wasm32"))]
impl SecretStore for KeyringSecrets {
    fn available(&self) -> bool {
        matches!(
            off_thread(|| keyring::Entry::new(KEYRING_SERVICE, "availability-probe").map(|e| e.get_password())),
            Ok(Ok(Ok(_) | Err(keyring::Error::NoEntry)))
        )
    }

    fn get(&self, key: &str) -> pa_matrix::platform::Result<Option<String>> {
        if !valid_key(key) {
            return Err(PlatformError::Refused(format!("bad secret key {key:?}")));
        }
        let key = key.to_owned();
        match off_thread(move || keyring::Entry::new(KEYRING_SERVICE, &key).and_then(|e| e.get_password()))? {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(PlatformError::Unavailable(format!("secret store: {e}"))),
        }
    }

    fn set(&self, key: &str, value: &str) -> pa_matrix::platform::Result<()> {
        if !valid_key(key) {
            return Err(PlatformError::Refused(format!("bad secret key {key:?}")));
        }
        let (key, value) = (key.to_owned(), value.to_owned());
        off_thread(move || keyring::Entry::new(KEYRING_SERVICE, &key).and_then(|e| e.set_password(&value)))?
            .map_err(|e| PlatformError::Unavailable(format!("secret store: {e}")))
    }

    fn delete(&self, key: &str) -> pa_matrix::platform::Result<()> {
        if !valid_key(key) {
            return Err(PlatformError::Refused(format!("bad secret key {key:?}")));
        }
        let key = key.to_owned();
        match off_thread(move || keyring::Entry::new(KEYRING_SERVICE, &key).and_then(|e| e.delete_credential()))? {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(PlatformError::Unavailable(format!("secret store: {e}"))),
        }
    }
}

/// The browser's "keyring": `localStorage` under `pa-mx-secret:`, where the TypeScript client kept
/// the same session.
#[cfg(target_arch = "wasm32")]
pub struct LocalStorageSecrets;

#[cfg(target_arch = "wasm32")]
impl LocalStorageSecrets {
    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok().flatten()
    }
}

#[cfg(target_arch = "wasm32")]
impl SecretStore for LocalStorageSecrets {
    fn available(&self) -> bool {
        Self::storage().is_some()
    }

    fn get(&self, key: &str) -> pa_matrix::platform::Result<Option<String>> {
        if !valid_key(key) {
            return Err(PlatformError::Refused(format!("bad secret key {key:?}")));
        }
        let s = Self::storage().ok_or_else(|| PlatformError::Unavailable("no localStorage".into()))?;
        Ok(s.get_item(&format!("pa-mx-secret:{key}")).ok().flatten())
    }

    fn set(&self, key: &str, value: &str) -> pa_matrix::platform::Result<()> {
        if !valid_key(key) {
            return Err(PlatformError::Refused(format!("bad secret key {key:?}")));
        }
        let s = Self::storage().ok_or_else(|| PlatformError::Unavailable("no localStorage".into()))?;
        s.set_item(&format!("pa-mx-secret:{key}"), value)
            .map_err(|_| PlatformError::Unavailable("localStorage refused the write".into()))
    }

    fn delete(&self, key: &str) -> pa_matrix::platform::Result<()> {
        if let Some(s) = Self::storage() {
            let _ = s.remove_item(&format!("pa-mx-secret:{key}"));
        }
        Ok(())
    }
}

/// Desktop notifications: the browser's `Notification` API (when permitted); natively, nothing
/// beyond the attention request the session makes on its own.
pub struct PanelNotifier;

static CLICKED: AtomicBool = AtomicBool::new(false);

impl Notifier for PanelNotifier {
    fn notify_ext(&self, title: &str, body: &str, tag: Option<&str>, silent: bool) -> pa_matrix::platform::Result<()> {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;
            use wasm_bindgen::prelude::Closure;
            if web_sys::Notification::permission() != web_sys::NotificationPermission::Granted {
                return Err(PlatformError::Unavailable("notifications not permitted".into()));
            }
            let opts = web_sys::NotificationOptions::new();
            opts.set_body(body);
            opts.set_silent(Some(silent));
            if let Some(t) = tag {
                opts.set_tag(t);
            }
            let n = web_sys::Notification::new_with_options(title, &opts)
                .map_err(|_| PlatformError::Unavailable("notification refused".into()))?;
            let on_click = Closure::<dyn FnMut()>::new(|| {
                CLICKED.store(true, Ordering::Relaxed);
                if let Some(w) = web_sys::window() {
                    let _ = w.focus();
                }
            });
            n.set_onclick(Some(on_click.as_ref().unchecked_ref()));
            on_click.forget();
            Ok(())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (title, body, tag, silent);
            Err(PlatformError::Unavailable(
                "no notification service in this build".into(),
            ))
        }
    }

    fn take_clicked(&self) -> bool {
        CLICKED.swap(false, Ordering::Relaxed)
    }
}

/// The game account of the one Matrix login stored on this device, if there is exactly one
/// (MATRIX-02: the session starts from it at launch, without waiting for the game server). Reads
/// the keyring on the desktop, so it blocks: call it off the frame there.
pub fn stored_identity() -> Option<String> {
    pa_matrix::session::MatrixSession::stored_identity(&store_paths(), secrets())
}

/// Whether a notification was clicked (the panel opens).
pub fn take_notification_click() -> bool {
    CLICKED.swap(false, Ordering::Relaxed)
}

/// Asks the browser for notification permission (from a click).
pub fn ask_notify_permission() {
    #[cfg(target_arch = "wasm32")]
    {
        if web_sys::Notification::permission() == web_sys::NotificationPermission::Default {
            let _ = web_sys::Notification::request_permission();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_keys() {
        assert!(valid_key("pa-mx.token_1"));
        assert!(!valid_key(""));
        assert!(!valid_key("a/b"));
        assert!(!valid_key(&"x".repeat(65)));
    }
}
