//! The viewer's own preferences this crate keeps (`localStorage` in the Phaser client): the shared
//! audio settings (`pa-zv-*`), the meeting popup's position (`pa-meet-pos`), per-member call
//! volumes (`pa-conf-peervol`) and, on the desktop, the Mumble preferences (`pa-mb-*`).
//!
//! Desktop: one JSON object in `comms-prefs.json` next to the session file (the config directory
//! of `pa_client_core::app::saved`), written atomically, 0600. Browser: `localStorage`, exactly the
//! keys the Phaser client used, so a viewer's device choice carries over. A store that cannot be
//! read or written is an empty one: preferences are conveniences and never fail an action.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A string key/value store, shared by everything in this crate (cheap to clone).
#[derive(Clone, Default)]
pub struct Prefs {
    inner: Arc<Mutex<BTreeMap<String, String>>>,
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<std::path::PathBuf>,
}

impl Prefs {
    /// The viewer's store (the config file on the desktop, `localStorage` in the browser).
    pub fn open() -> Prefs {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = pa_client_core::app::saved::dir().map(|d| d.join("comms-prefs.json"));
            let map = path
                .as_ref()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| serde_json::from_slice::<BTreeMap<String, String>>(&b).ok())
                .unwrap_or_default();
            Prefs {
                inner: Arc::new(Mutex::new(map)),
                path,
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Prefs::default()
        }
    }

    /// A store in memory only (tests).
    pub fn memory() -> Prefs {
        Prefs::default()
    }

    pub fn get(&self, key: &str) -> Option<String> {
        #[cfg(target_arch = "wasm32")]
        if let Some(v) = local_storage().and_then(|s| s.get_item(key).ok().flatten()) {
            return Some(v);
        }
        self.inner.lock().ok()?.get(key).cloned()
    }

    pub fn set(&self, key: &str, value: &str) {
        if let Ok(mut m) = self.inner.lock() {
            if m.get(key).map(String::as_str) == Some(value) {
                return;
            }
            m.insert(key.to_owned(), value.to_owned());
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(s) = local_storage() {
            let _ = s.set_item(key, value);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.flush();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn flush(&self) {
        let Some(path) = &self.path else { return };
        let Ok(map) = self.inner.lock().map(|m| m.clone()) else {
            return;
        };
        write_private(path, &serde_json::to_vec_pretty(&map).unwrap_or_default());
    }
}

/// Atomic write of a file only its owner can read (0600 created before any byte is written).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let ok = o.open(&tmp).and_then(|mut fh| {
        use std::io::Write;
        fh.write_all(bytes)
    });
    if let Err(e) = ok.and_then(|_| std::fs::rename(&tmp, path)) {
        bevy::log::warn!("could not write {}: {e}", path.display());
    }
}

#[cfg(target_arch = "wasm32")]
fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

#[cfg(not(target_arch = "wasm32"))]
impl pa_mumble::PrefStore for Prefs {
    fn get(&self, key: &str) -> Option<String> {
        Prefs::get(self, key)
    }
    fn set(&self, key: &str, value: &str) {
        Prefs::set(self, key, value)
    }
}

/// The server password and the identity passphrase (never in `mumble.json`): a 0600 file in the
/// config directory, like the bearer of the session file. A system keyring would be better and
/// needs D-Bus development headers this build does not assume.
#[cfg(not(target_arch = "wasm32"))]
pub struct FileSecrets(pub std::path::PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl FileSecrets {
    fn read(&self) -> BTreeMap<String, String> {
        std::fs::read(&self.0)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn write(&self, m: &BTreeMap<String, String>) {
        write_private(&self.0, &serde_json::to_vec(m).unwrap_or_default());
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl pa_mumble::storage::SecretStore for FileSecrets {
    fn available(&self) -> bool {
        true
    }
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.read().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let mut m = self.read();
        m.insert(key.to_owned(), value.to_owned());
        self.write(&m);
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        let mut m = self.read();
        if m.remove(key).is_some() {
            self.write(&m);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trips() {
        let p = Prefs::memory();
        assert_eq!(p.get("a"), None);
        p.set("a", "1");
        assert_eq!(p.get("a").as_deref(), Some("1"));
        let q = p.clone();
        q.set("a", "2");
        assert_eq!(p.get("a").as_deref(), Some("2"), "clones share one store");
    }
}
