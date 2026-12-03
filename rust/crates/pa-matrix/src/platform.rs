//! The host services the session needs, as traits the Bevy client implements: where secrets
//! live, where the small records live, and how a notification is shown.
//!
//! [`SecretStore`] and [`Notifier`] are copied from `native/crates/pa-platform/src/lib.rs` (and
//! their `Null` implementations from `pa-platform/src/null.rs`) so this crate does not pull in the
//! native shell. [`KvStore`] is new: the native client wrote its small JSON records straight to
//! files under the Matrix directory (`pa-matrix-session/src/storage.rs`); a browser has no files,
//! so the records go through this trait. On native [`FsKv`] keeps the exact file layout of
//! `native/`, so an existing data directory reads unchanged.
//!
//! The rule from pa-platform stands: **secrets never go to the [`KvStore`]**. Without a
//! [`SecretStore`] nothing persists and the crypto store falls back to memory.

use std::collections::HashMap;
use std::sync::Mutex;

/// Platform errors.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// The service is not available on this system (no secret service, no storage).
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// Refused (e.g. plaintext secret storage).
    #[error("refused: {0}")]
    Refused(String),
    /// I/O.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Result alias.
pub type Result<T> = std::result::Result<T, PlatformError>;

/// Secret storage (the OS keyring on desktop). Must refuse plaintext backends: there is no file
/// fallback. Keys are `[A-Za-z0-9._-]`, at most 64 characters.
pub trait SecretStore: Send + Sync {
    /// Whether the store can hold a secret right now.
    fn available(&self) -> bool;
    /// Reads a secret. `Ok(None)` when there is none.
    fn get(&self, key: &str) -> Result<Option<String>>;
    /// Writes a secret.
    fn set(&self, key: &str, value: &str) -> Result<()>;
    /// Deletes a secret (absent is not an error).
    fn delete(&self, key: &str) -> Result<()>;
}

/// Desktop notifications.
pub trait Notifier: Send + Sync {
    /// Shows a notification; `tag` lets a later one replace it.
    fn notify(&self, title: &str, body: &str, tag: Option<&str>) -> Result<()> {
        self.notify_ext(title, body, tag, false)
    }
    /// As [`Notifier::notify`] with the `silent` flag.
    fn notify_ext(&self, title: &str, body: &str, tag: Option<&str>, silent: bool) -> Result<()>;
    /// Whether a notification was clicked since the last call.
    fn take_clicked(&self) -> bool;
}

/// No secret store: nothing persists.
#[derive(Debug, Default)]
pub struct NullSecretStore;

impl SecretStore for NullSecretStore {
    fn available(&self) -> bool {
        false
    }
    fn get(&self, _key: &str) -> Result<Option<String>> {
        Ok(None)
    }
    fn set(&self, _key: &str, _value: &str) -> Result<()> {
        Err(PlatformError::Unavailable("no secret store".into()))
    }
    fn delete(&self, _key: &str) -> Result<()> {
        Ok(())
    }
}

/// Secrets in memory for this run only (headless, tests, a browser that keeps nothing).
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    map: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemorySecretStore {
    fn available(&self) -> bool {
        true
    }
    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(lock(&self.map).get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        lock(&self.map).insert(key.to_owned(), value.to_owned());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        lock(&self.map).remove(key);
        Ok(())
    }
}

/// No notifications.
#[derive(Debug, Default)]
pub struct NullNotifier;

impl Notifier for NullNotifier {
    fn notify_ext(&self, _t: &str, _b: &str, _tag: Option<&str>, _silent: bool) -> Result<()> {
        Ok(())
    }
    fn take_clicked(&self) -> bool {
        false
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Small non-secret records (session metadata, the namespace generation, the wipe list, device
/// preferences). Keys are relative paths with `/` separators, e.g. `sessions/<hash>.json`.
pub trait KvStore: Send + Sync {
    /// Reads a record.
    fn read(&self, key: &str) -> Option<Vec<u8>>;
    /// Writes a record (atomically where the backend can).
    fn write(&self, key: &str, bytes: &[u8]) -> std::io::Result<()>;
    /// Removes a record (absent is not an error).
    fn remove(&self, key: &str);
    /// The keys directly under `dir` (`dir/<name>`), full keys, any order.
    fn list(&self, dir: &str) -> Vec<String>;
}

/// Records in memory for this run only.
#[derive(Debug, Default)]
pub struct MemoryKv {
    map: Mutex<HashMap<String, Vec<u8>>>,
}

impl KvStore for MemoryKv {
    fn read(&self, key: &str) -> Option<Vec<u8>> {
        lock(&self.map).get(key).cloned()
    }
    fn write(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        lock(&self.map).insert(key.to_owned(), bytes.to_vec());
        Ok(())
    }
    fn remove(&self, key: &str) {
        lock(&self.map).remove(key);
    }
    fn list(&self, dir: &str) -> Vec<String> {
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        lock(&self.map)
            .keys()
            .filter(|k| k.strip_prefix(&prefix).is_some_and(|rest| !rest.contains('/')))
            .cloned()
            .collect()
    }
}

#[cfg(not(target_family = "wasm"))]
pub use fs::{FsKv, create_private_dir};

#[cfg(not(target_family = "wasm"))]
mod fs {
    use std::path::{Path, PathBuf};

    /// Records as files under a directory, owner-only on Unix, written atomically (temp + rename):
    /// the layout of `native/crates/pa-matrix-session/src/storage.rs`.
    #[derive(Debug, Clone)]
    pub struct FsKv {
        root: PathBuf,
    }

    impl FsKv {
        /// Records under `root`.
        pub fn new(root: PathBuf) -> FsKv {
            FsKv { root }
        }

        fn path(&self, key: &str) -> PathBuf {
            key.split('/').fold(self.root.clone(), |p, part| p.join(part))
        }
    }

    impl super::KvStore for FsKv {
        fn read(&self, key: &str) -> Option<Vec<u8>> {
            std::fs::read(self.path(key)).ok()
        }
        fn write(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
            write_file(&self.path(key), bytes)
        }
        fn remove(&self, key: &str) {
            let _ = std::fs::remove_file(self.path(key));
        }
        fn list(&self, dir: &str) -> Vec<String> {
            let Ok(rd) = std::fs::read_dir(self.path(dir)) else {
                return Vec::new();
            };
            let dir = dir.trim_end_matches('/');
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .filter_map(|e| e.file_name().to_str().map(|n| format!("{dir}/{n}")))
                .collect()
        }
    }

    /// Writes a small file atomically (temp + rename), owner-only on Unix.
    fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            create_private_dir(dir)?;
        }
        let tmp = path.with_extension("tmp");
        {
            use std::io::Write;
            #[cfg(unix)]
            let mut f = {
                use std::os::unix::fs::OpenOptionsExt;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&tmp)?
            };
            #[cfg(not(unix))]
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)
    }

    /// Creates a directory (and parents), owner-only on Unix.
    pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(dir)
    }
}

#[cfg(target_family = "wasm")]
pub use web::LocalStorageKv;

#[cfg(target_family = "wasm")]
mod web {
    /// Records in the page's `localStorage`, each key prefixed (default `pa-mx:`). Values are
    /// stored as UTF-8 text (every record this crate writes is JSON or a number).
    #[derive(Debug, Clone)]
    pub struct LocalStorageKv {
        prefix: String,
    }

    impl LocalStorageKv {
        /// Records under `prefix` (e.g. `pa-mx:`).
        pub fn new(prefix: impl Into<String>) -> LocalStorageKv {
            LocalStorageKv { prefix: prefix.into() }
        }

        fn storage() -> Option<web_sys::Storage> {
            web_sys::window()?.local_storage().ok().flatten()
        }
    }

    impl Default for LocalStorageKv {
        fn default() -> Self {
            LocalStorageKv::new("pa-mx:")
        }
    }

    impl super::KvStore for LocalStorageKv {
        fn read(&self, key: &str) -> Option<Vec<u8>> {
            let s = Self::storage()?
                .get_item(&format!("{}{key}", self.prefix))
                .ok()
                .flatten()?;
            Some(s.into_bytes())
        }
        fn write(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
            let s = Self::storage().ok_or_else(|| std::io::Error::other("no localStorage"))?;
            s.set_item(&format!("{}{key}", self.prefix), &String::from_utf8_lossy(bytes))
                .map_err(|_| std::io::Error::other("localStorage refused the write"))
        }
        fn remove(&self, key: &str) {
            if let Some(s) = Self::storage() {
                let _ = s.remove_item(&format!("{}{key}", self.prefix));
            }
        }
        fn list(&self, dir: &str) -> Vec<String> {
            let Some(s) = Self::storage() else {
                return Vec::new();
            };
            let want = format!("{}{}/", self.prefix, dir.trim_end_matches('/'));
            let n = s.length().unwrap_or(0);
            (0..n)
                .filter_map(|i| s.key(i).ok().flatten())
                .filter_map(|k| {
                    let rest = k.strip_prefix(&want)?;
                    (!rest.contains('/')).then(|| k[self.prefix.len()..].to_owned())
                })
                .collect()
        }
    }
}
