//! The voice preferences the TypeScript kept in `localStorage` (`pa-mb-*`, spec 5.4), behind a
//! key/value trait so the app supplies whatever store it has (and a test supplies a map).
//!
//! A write that fails must never fail a toggle: [`PrefStore::set`] returns nothing.

use std::collections::BTreeMap;
use std::sync::Mutex;

/// A string key/value store (the shape of `localStorage`).
pub trait PrefStore: Send + Sync {
    /// The stored value, if any.
    fn get(&self, key: &str) -> Option<String>;
    /// Stores a value. Best effort: a failure is swallowed.
    fn set(&self, key: &str, value: &str);
}

/// A store in memory (tests, and a profile whose storage is unavailable).
#[derive(Debug, Default)]
pub struct MemoryPrefs {
    map: Mutex<BTreeMap<String, String>>,
}

impl MemoryPrefs {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// A store holding `pairs`.
    pub fn with(pairs: &[(&str, &str)]) -> Self {
        let s = Self::new();
        for (k, v) in pairs {
            s.set(k, v);
        }
        s
    }

    /// A copy of everything stored.
    pub fn snapshot(&self) -> BTreeMap<String, String> {
        self.map.lock().map(|m| m.clone()).unwrap_or_default()
    }
}

impl PrefStore for MemoryPrefs {
    fn get(&self, key: &str) -> Option<String> {
        self.map.lock().ok()?.get(key).cloned()
    }
    fn set(&self, key: &str, value: &str) {
        if let Ok(mut m) = self.map.lock() {
            m.insert(key.to_owned(), value.to_owned());
        }
    }
}

/// Preference keys.
pub mod key {
    /// `'1'`/`'0'`; absent = never touched.
    pub const ENABLED: &str = "pa-mb-enabled";
    /// Mic on.
    pub const MIC_ON: &str = "pa-mb-micon";
    /// Deafened.
    pub const DEAFENED: &str = "pa-mb-deaf";
    /// Master volume 0..2.
    pub const MASTER: &str = "pa-mb-master";
    /// Mic gain 0..20.
    pub const MIC_GAIN: &str = "pa-mb-micgain";
    /// `'1'` once the old-ceiling gain has been lifted.
    pub const GAIN_V2: &str = "pa-mb-gain-v2";
    /// VAD threshold 0..1.
    pub const MIC_THRESHOLD: &str = "pa-mb-micthresh";
    /// `'0'` disables join/leave alerts.
    pub const JOIN_ALERTS: &str = "pa-mb-joinalerts";
    /// `'1'` enables the neural noise filter.
    pub const DENOISE: &str = "pa-mb-denoise";
    /// JSON `{"<display name>": number}`.
    pub const USER_VOLUMES: &str = "pa-mb-uservol";
    /// `'1'` enables per-peer jitter statistics in the log.
    pub const AUDIO_DEBUG: &str = "pa-mb-audiodebug";
}

/// Default input gain (`DEFAULT_MIC_GAIN`): unity is far too quiet next to the official client.
pub const DEFAULT_MIC_GAIN: f32 = 4.0;

/// `Number(string)` for the stored numbers: the same coercion the settings use.
fn js_number(s: &str) -> f64 {
    crate::settings::js_number(&serde_json::Value::String(s.to_owned()))
}

/// `clampVol`: 0..=2, a non-finite value is 1.
pub fn clamp_vol(v: f64) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 2.0) as f32
    } else {
        1.0
    }
}

/// `clamp01`: a non-finite value is 0.
pub fn clamp01(v: f64) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// `clampMicGain`: 0..=20, a non-finite value is 1.
pub fn clamp_mic_gain(v: f64) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 20.0) as f32
    } else {
        1.0
    }
}

/// The stored input gain, with the one-time lift for a setting saved under the old 2x ceiling:
/// everyone on that ceiling was inaudibly quiet next to the official client, so a stored gain
/// without the `pa-mb-gain-v2` flag is raised to the new default once (never lowered, so a
/// deliberately high setting is kept) and the flag stops it being touched again.
///
/// Deliberate difference (DEV-MUMBLE-2): a profile with NO stored gain also sets the flag. The
/// original left it unset there, so a user who first lowered the boost below 4 had it lifted back
/// to 4 on the next launch, once. There is nothing to lift on a fresh profile.
pub fn read_mic_gain(store: &dyn PrefStore) -> f64 {
    let Some(stored) = store.get(key::MIC_GAIN) else {
        store.set(key::GAIN_V2, "1");
        return f64::from(DEFAULT_MIC_GAIN);
    };
    let value = js_number(&stored);
    if store.get(key::GAIN_V2).as_deref() == Some("1") {
        return value;
    }
    let lifted = if value.is_finite() {
        value.max(f64::from(DEFAULT_MIC_GAIN))
    } else {
        f64::from(DEFAULT_MIC_GAIN)
    };
    store.set(key::GAIN_V2, "1");
    store.set(key::MIC_GAIN, &js_format(lifted));
    lifted
}

/// `String(number)` for the values stored here.
pub fn js_format(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e21 {
        format!("{v:.0}")
    } else {
        format!("{v}")
    }
}

/// The preferences as the voice controller starts with them.
#[derive(Debug, Clone, PartialEq)]
pub struct VoicePrefs {
    /// The enable toggle, `None` while it was never touched (then "connect on start" decides).
    pub enabled: Option<bool>,
    /// Mic on (forced off while deafened).
    pub mic_on: bool,
    /// What the mic was before deafening, handed back on un-deafen.
    pub mic_on_before_deafen: bool,
    /// Deafened.
    pub deafened: bool,
    /// Master volume 0..2.
    pub master: f32,
    /// Input gain 0..20.
    pub mic_gain: f32,
    /// VAD threshold 0..1.
    pub mic_threshold: f32,
    /// Join/leave alerts (on unless stored `'0'`).
    pub join_alerts: bool,
    /// The neural noise filter was asked for.
    pub noise_filter: bool,
    /// Per-display-name volumes.
    pub user_volumes: BTreeMap<String, f32>,
    /// Per-peer jitter statistics in the log.
    pub audio_debug: bool,
}

impl VoicePrefs {
    /// Reads every key the way the constructor of `MumbleVoice` does (including the gain lift).
    pub fn load(store: &dyn PrefStore) -> VoicePrefs {
        let num = |k: &str, default: f64| store.get(k).map_or(default, |s| js_number(&s));
        let mic_on_stored = store.get(key::MIC_ON).as_deref() == Some("1");
        let deafened = store.get(key::DEAFENED).as_deref() == Some("1");
        VoicePrefs {
            enabled: store.get(key::ENABLED).map(|v| v == "1"),
            // Restoring a live mic into a deafened session would recreate the state the server
            // refuses: remember it instead and hand it back on un-deafen.
            mic_on: mic_on_stored && !deafened,
            mic_on_before_deafen: mic_on_stored,
            deafened,
            master: clamp_vol(num(key::MASTER, 1.0)),
            mic_gain: clamp_mic_gain(read_mic_gain(store)),
            mic_threshold: clamp01(num(key::MIC_THRESHOLD, 0.0)),
            join_alerts: store.get(key::JOIN_ALERTS).as_deref() != Some("0"),
            noise_filter: store.get(key::DENOISE).as_deref() == Some("1"),
            user_volumes: load_user_volumes(store),
            audio_debug: store.get(key::AUDIO_DEBUG).as_deref() == Some("1"),
        }
    }
}

/// `loadUserVolumes`: an object of numbers; anything else is skipped, a corrupt value starts fresh.
pub fn load_user_volumes(store: &dyn PrefStore) -> BTreeMap<String, f32> {
    let mut out = BTreeMap::new();
    let Some(raw) = store.get(key::USER_VOLUMES).filter(|r| !r.is_empty()) else {
        return out;
    };
    let Ok(serde_json::Value::Object(o)) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return out;
    };
    for (k, v) in o {
        if let serde_json::Value::Number(n) = v {
            out.insert(k, clamp_vol(n.as_f64().unwrap_or(f64::NAN)));
        }
    }
    out
}

/// `persistUserVolumes`.
pub fn save_user_volumes(store: &dyn PrefStore, volumes: &BTreeMap<String, f32>) {
    let obj: serde_json::Map<String, serde_json::Value> = volumes
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::Value::from(f64::from(*v))))
        .collect();
    store.set(
        key::USER_VOLUMES,
        &serde_json::Value::Object(obj).to_string(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_52_a_stored_gain_without_the_flag_is_lifted_once() {
        let s = MemoryPrefs::with(&[(key::MIC_GAIN, "2")]);
        assert_eq!(read_mic_gain(&s), 4.0);
        assert_eq!(s.get(key::MIC_GAIN).as_deref(), Some("4"));
        assert_eq!(s.get(key::GAIN_V2).as_deref(), Some("1"));
        s.set(key::MIC_GAIN, "1.5");
        assert_eq!(read_mic_gain(&s), 1.5, "flagged: never lifted again");
        let s = MemoryPrefs::with(&[(key::MIC_GAIN, "12")]);
        assert_eq!(read_mic_gain(&s), 12.0, "never lowered");
        let s = MemoryPrefs::with(&[(key::MIC_GAIN, "abc")]);
        assert_eq!(read_mic_gain(&s), 4.0);
    }

    #[test]
    fn dev_mumble_2_a_fresh_profile_is_already_lifted() {
        let s = MemoryPrefs::new();
        assert_eq!(read_mic_gain(&s), 4.0);
        assert_eq!(s.get(key::GAIN_V2).as_deref(), Some("1"));
        s.set(key::MIC_GAIN, "1");
        assert_eq!(read_mic_gain(&s), 1.0, "a later lowering sticks");
    }

    #[test]
    fn deafened_at_start_keeps_the_mic_off_and_remembers_it() {
        let s = MemoryPrefs::with(&[(key::MIC_ON, "1"), (key::DEAFENED, "1")]);
        let p = VoicePrefs::load(&s);
        assert!(p.deafened && !p.mic_on && p.mic_on_before_deafen);
        assert_eq!(p.enabled, None);
        assert!(p.join_alerts);
    }

    #[test]
    fn user_volumes_skip_non_numbers_and_clamp() {
        let s = MemoryPrefs::with(&[(key::USER_VOLUMES, r#"{"a":3,"b":"x","c":0.5}"#)]);
        let v = load_user_volumes(&s);
        assert_eq!(v.len(), 2);
        assert_eq!(v["a"], 2.0);
        assert_eq!(v["c"], 0.5);
        assert!(load_user_volumes(&MemoryPrefs::with(&[(key::USER_VOLUMES, "{")])).is_empty());
    }
}
