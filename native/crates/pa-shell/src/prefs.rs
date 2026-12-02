//! The prefs file that replaces the renderer's `localStorage` (ui.md section 5, UI-80).
//!
//! One JSON object in the state directory, key to JSON value. Every read and write is
//! failure-tolerant (a missing, corrupt or oversized file is an empty store, and a failed save
//! costs the preference at the next launch and nothing else), the file and every value are
//! bounded, and a key the table of section 5 knows is checked on the way in and on the way out
//! (the file can be edited by hand).

use std::path::PathBuf;

use pa_platform::AppPaths;
use serde_json::{Map, Value};

use crate::fsutil::{atomic_write, read_small};

/// File name inside the state directory.
pub const PREFS_FILE: &str = "prefs.json";
/// The most the file may hold (a real one is under a kilobyte).
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// The most keys kept.
pub const MAX_KEYS: usize = 512;
/// The longest key.
pub const MAX_KEY_LEN: usize = 128;
/// The longest value, serialised.
pub const MAX_VALUE_BYTES: usize = 64 * 1024;

/// Keys of ui.md section 5, with how each is validated.
pub mod keys {
    /// Last visited zone id.
    pub const LAST_ZONE: &str = "pa-last-zone";
    /// Anonymous viewer display name.
    pub const VIEWER_NAME: &str = "pa-viewer-name";
    /// Skin id `char_<n>`.
    pub const VIEWER_CHAR: &str = "pa-viewer-char";
    /// Chat width, CSS length.
    pub const CHAT_W: &str = "pa-chat-w";
    /// Chat log height, CSS length.
    pub const CHAT_H: &str = "pa-chat-h";
    /// Matrix window open.
    pub const MX_WIN_OPEN: &str = "pa-mx-win-open";
    /// Matrix window width.
    pub const MX_WIN_W: &str = "pa-mx-win-w";
    /// Mumble window open.
    pub const MB_WIN_OPEN: &str = "pa-mb-win-open";
    /// Mumble window width.
    pub const MB_WIN_W: &str = "pa-mb-win-w";
}

/// The prefs file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Prefs {
    /// Key to JSON value.
    pub values: Map<String, Value>,
    /// Changed since the last save (the caller debounces and calls [`Prefs::save_if_dirty`]).
    pub dirty: bool,
}

/// Whether `s` is a CSS pixel length such as `384px` (what `pa-chat-w` and friends hold).
fn is_px(s: &str) -> bool {
    let Some(n) = s.strip_suffix("px") else {
        return false;
    };
    !n.is_empty()
        && n.len() <= 9
        && n.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && n.bytes().filter(|b| *b == b'.').count() <= 1
        && n.parse::<f64>().is_ok_and(f64::is_finite)
}

/// What a value of a known key must look like; unknown keys are kept (they are their owners').
fn sanitize(key: &str, v: &Value) -> Option<Value> {
    use keys::*;
    let s = v.as_str();
    match key {
        LAST_ZONE => s
            .filter(|z| pa_shared::names::is_zone_id(z))
            .map(Into::into),
        VIEWER_NAME => s.map(|n| Value::String(pa_shared::names::clean_name(n, 28))),
        // Legacy numeric N migrates to `char_N`; anything else is null (absent).
        VIEWER_CHAR => pa_shared::names::migrate_skin(s).map(Value::String),
        CHAT_W | CHAT_H | MX_WIN_W | MB_WIN_W => s.filter(|x| is_px(x)).map(Into::into),
        MX_WIN_OPEN | MB_WIN_OPEN => s.filter(|x| matches!(*x, "0" | "1")).map(Into::into),
        _ => Some(v.clone()),
    }
}

fn too_big(v: &Value) -> bool {
    serde_json::to_string(v).map_or(true, |s| s.len() > MAX_VALUE_BYTES)
}

impl Prefs {
    /// Path of the file.
    pub fn path(paths: &AppPaths) -> PathBuf {
        paths.data_dir.join(PREFS_FILE)
    }

    /// Parses the file's text; anything that is not an object is empty, an entry that fails its
    /// key's check is dropped, and the bounds are applied.
    pub fn parse(text: &str) -> Prefs {
        let mut out = Prefs::default();
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) else {
            return out;
        };
        for (k, v) in map {
            if out.values.len() >= MAX_KEYS || k.len() > MAX_KEY_LEN || too_big(&v) {
                continue;
            }
            if let Some(v) = sanitize(&k, &v) {
                out.values.insert(k, v);
            }
        }
        out
    }

    /// Loads the file (absent or broken: empty).
    pub fn load(paths: &AppPaths) -> Prefs {
        read_small(&Prefs::path(paths), MAX_FILE_BYTES)
            .map(|t| Prefs::parse(&t))
            .unwrap_or_default()
    }

    /// Reads a key.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    /// A string value.
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.values.get(key).and_then(Value::as_str)
    }

    /// Sets a key (memory only, until [`Prefs::save`]). A value that fails its key's check, is
    /// too big or would grow the store past its bound is refused and `false` is returned.
    pub fn set(&mut self, key: &str, v: Value) -> bool {
        let Some(v) = sanitize(key, &v) else {
            return false;
        };
        if key.len() > MAX_KEY_LEN
            || too_big(&v)
            || (!self.values.contains_key(key) && self.values.len() >= MAX_KEYS)
        {
            return false;
        }
        if self.values.get(key) != Some(&v) {
            self.values.insert(key.to_owned(), v);
            self.dirty = true;
        }
        true
    }

    /// Removes a key.
    pub fn remove(&mut self, key: &str) {
        if self.values.remove(key).is_some() {
            self.dirty = true;
        }
    }

    /// The file's text (compact, keys in sorted order).
    pub fn to_text(&self) -> String {
        serde_json::to_string(&self.values).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Persists.
    pub fn save(&mut self, paths: &AppPaths) -> std::io::Result<()> {
        atomic_write(&Prefs::path(paths), self.to_text().as_bytes())?;
        self.dirty = false;
        Ok(())
    }

    /// Persists only when something changed since the last save; returns whether it wrote.
    pub fn save_if_dirty(&mut self, paths: &AppPaths) -> std::io::Result<bool> {
        if !self.dirty {
            return Ok(false);
        }
        self.save(paths).map(|()| true)
    }
}
