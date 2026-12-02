//! `pixel-config.json` (SHELL-12, HTTP-32): `{serverUrl?, closeToTray?}`, each field validated on
//! its own, read-modify-write serialised through one lock, a `null` in a patch removes the key
//! (the TypeScript's `undefined`).

use std::path::PathBuf;
use std::sync::Mutex;

use pa_platform::AppPaths;
use serde_json::Value;

use crate::fsutil::{atomic_write, read_small};

/// The file name inside the state directory.
pub const CONFIG_FILE: &str = "pixel-config.json";
/// A real file is under a hundred bytes; anything bigger is not ours.
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// All writers go through this one lock, so two overlapping read-modify-writes cannot both read
/// the old file and the second drop the first's field (`writeConfig`'s promise chain). A failed
/// write releases it like any other, so it does not poison later ones.
static WRITES: Mutex<()> = Mutex::new(());

/// `pixel-config.json`, validated. A field that is absent means "not configured yet".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    /// Saved server origin.
    pub server_url: Option<String>,
    /// Close-to-tray preference as stored (the run's effective value is the shell's).
    pub close_to_tray: Option<bool>,
}

impl Config {
    /// Path of the file.
    pub fn path(paths: &AppPaths) -> PathBuf {
        paths.data_dir.join(CONFIG_FILE)
    }

    /// `readConfig` over the file's text: not JSON or not an object gives `{}`; `serverUrl` only
    /// if a string, `closeToTray` only if a boolean, each independently; unknown keys are dropped.
    pub fn parse(text: &str) -> Config {
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) else {
            return Config::default();
        };
        Config {
            server_url: map
                .get("serverUrl")
                .and_then(Value::as_str)
                .map(str::to_owned),
            close_to_tray: map.get("closeToTray").and_then(Value::as_bool),
        }
    }

    /// Reads the file (missing, unreadable, oversized or corrupt: defaults).
    pub fn read(paths: &AppPaths) -> Config {
        read_small(&Config::path(paths), MAX_CONFIG_BYTES)
            .map(|t| Config::parse(&t))
            .unwrap_or_default()
    }

    /// The bytes `mergeConfig` writes: the validated current config, then the patch laid over it
    /// (an existing key keeps its place, a new one is appended in patch order, a `None` removes),
    /// compact `JSON.stringify`, no trailing newline. Pure, so the fixtures can drive it.
    pub fn merged_text(current: Option<&str>, patch: &[(&str, Option<Value>)]) -> String {
        let cur = current.map(Config::parse).unwrap_or_default();
        let mut pairs: Vec<(String, Value)> = Vec::new();
        if let Some(u) = cur.server_url {
            pairs.push(("serverUrl".to_owned(), Value::String(u)));
        }
        if let Some(c) = cur.close_to_tray {
            pairs.push(("closeToTray".to_owned(), Value::Bool(c)));
        }
        for (k, v) in patch {
            let at = pairs.iter().position(|(pk, _)| pk == k);
            match (v, at) {
                (Some(v), Some(i)) => pairs[i].1 = v.clone(),
                (Some(v), None) => pairs.push(((*k).to_owned(), v.clone())),
                (None, Some(i)) => {
                    pairs.remove(i);
                }
                (None, None) => {}
            }
        }
        let mut out = String::from("{");
        for (i, (k, v)) in pairs.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_owned()));
            out.push(':');
            out.push_str(&serde_json::to_string(v).unwrap_or_else(|_| "null".to_owned()));
        }
        out.push('}');
        out
    }

    /// Read-modify-write of `patch` (key, value; `None` removes the key), serialised against
    /// every other writer in the process. Returns the config as written.
    pub fn write_pairs(
        paths: &AppPaths,
        patch: &[(&str, Option<Value>)],
    ) -> std::io::Result<Config> {
        let _guard = WRITES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = Config::path(paths);
        let current = read_small(&path, MAX_CONFIG_BYTES);
        let text = Config::merged_text(current.as_deref(), patch);
        atomic_write(&path, text.as_bytes())?;
        Ok(Config::parse(&text))
    }

    /// [`Config::write_pairs`] for a JSON object patch; a `null` value removes the key.
    pub fn write(paths: &AppPaths, patch: Value) -> std::io::Result<Config> {
        let Value::Object(map) = patch else {
            return Config::write_pairs(paths, &[]);
        };
        let pairs: Vec<(&str, Option<Value>)> = map
            .iter()
            .map(|(k, v)| (k.as_str(), (!v.is_null()).then(|| v.clone())))
            .collect();
        Config::write_pairs(paths, &pairs)
    }

    /// `setServerUrl`: stored exactly as given.
    pub fn set_server_url(paths: &AppPaths, url: &str) -> std::io::Result<Config> {
        Config::write_pairs(paths, &[("serverUrl", Some(Value::String(url.to_owned())))])
    }

    /// `clearServerUrl`: removes only that key ("change server" is not "reset my preferences").
    pub fn clear_server_url(paths: &AppPaths) -> std::io::Result<Config> {
        Config::write_pairs(paths, &[("serverUrl", None)])
    }

    /// `setCloseToTray`'s persistence half.
    pub fn set_close_to_tray(paths: &AppPaths, on: bool) -> std::io::Result<Config> {
        Config::write_pairs(paths, &[("closeToTray", Some(Value::Bool(on)))])
    }
}
