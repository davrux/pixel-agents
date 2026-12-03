//! The viewer's audio preferences (`voice/audioSettings.ts`, CONFERENCE-72): input and output
//! device, playback volume, mic sensitivity and the voice threshold. Not a property of any one
//! call: the audio panel writes them, every call reads them, and a change reaches a running call.
//! Stored under the legacy `pa-zv-*` keys so an existing choice carries over.

use bevy::prelude::*;

use crate::store::Prefs;

/// Input gain ceiling (`MAX_MIC_GAIN`).
pub const MAX_GAIN: f32 = 20.0;

/// The `pa-zv-*` keys.
pub mod key {
    pub const MIC: &str = "pa-zv-mic";
    pub const SPEAKER: &str = "pa-zv-speaker";
    pub const MASTER: &str = "pa-zv-master";
    pub const MIC_GAIN: &str = "pa-zv-micgain";
    pub const MIC_THRESHOLD: &str = "pa-zv-micthresh";
}

/// The record.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSettings {
    /// Input device id, `""` = system default.
    pub mic_id: String,
    /// Output device id, `""` = system default.
    pub speaker_id: String,
    /// Playback volume on top of any per-member volume, 0..2.
    pub master: f32,
    /// Mic input gain, 0..20 (1 = unity).
    pub mic_gain: f32,
    /// Voice-activity threshold, 0..1 (0 = always transmit).
    pub mic_threshold: f32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        AudioSettings {
            mic_id: String::new(),
            speaker_id: String::new(),
            master: 1.0,
            mic_gain: 1.0,
            mic_threshold: 0.0,
        }
    }
}

/// `clamp(Number(raw), lo, hi, fallback)`: a missing or non-finite value is the fallback.
fn num(raw: Option<String>, lo: f32, hi: f32, fallback: f32) -> f32 {
    match raw.and_then(|r| r.trim().parse::<f32>().ok()) {
        Some(v) if v.is_finite() => v.clamp(lo, hi),
        _ => fallback,
    }
}

/// A slider value as `String(n)` writes it: a multiple of 0.01 without trailing zeros.
fn fmt_num(v: f32) -> String {
    let r = (f64::from(v) * 100.0).round() / 100.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

impl AudioSettings {
    pub fn load(p: &Prefs) -> AudioSettings {
        AudioSettings {
            mic_id: p.get(key::MIC).unwrap_or_default(),
            speaker_id: p.get(key::SPEAKER).unwrap_or_default(),
            master: num(p.get(key::MASTER), 0.0, 2.0, 1.0),
            mic_gain: num(p.get(key::MIC_GAIN), 0.0, MAX_GAIN, 1.0),
            mic_threshold: num(p.get(key::MIC_THRESHOLD), 0.0, 1.0, 0.0),
        }
    }

    /// `setAudioSettings`: clamp (a non-finite value keeps the current one), write only the keys
    /// that changed. Returns whether anything did.
    pub fn apply(&mut self, mut next: AudioSettings, p: &Prefs) -> bool {
        let keep = |v: f32, lo: f32, hi: f32, cur: f32| if v.is_finite() { v.clamp(lo, hi) } else { cur };
        next.master = keep(next.master, 0.0, 2.0, self.master);
        next.mic_gain = keep(next.mic_gain, 0.0, MAX_GAIN, self.mic_gain);
        next.mic_threshold = keep(next.mic_threshold, 0.0, 1.0, self.mic_threshold);
        if next == *self {
            return false;
        }
        if next.mic_id != self.mic_id {
            p.set(key::MIC, &next.mic_id);
        }
        if next.speaker_id != self.speaker_id {
            p.set(key::SPEAKER, &next.speaker_id);
        }
        if next.master != self.master {
            p.set(key::MASTER, &fmt_num(next.master));
        }
        if next.mic_gain != self.mic_gain {
            p.set(key::MIC_GAIN, &fmt_num(next.mic_gain));
        }
        if next.mic_threshold != self.mic_threshold {
            p.set(key::MIC_THRESHOLD, &fmt_num(next.mic_threshold));
        }
        *self = next;
        true
    }
}

/// The one copy of the settings, plus the store. Change it through [`SharedAudio::set`] so the
/// write is persisted; readers watch `is_changed()`.
#[derive(Resource, Clone)]
pub struct SharedAudio {
    pub settings: AudioSettings,
    pub prefs: Prefs,
}

impl SharedAudio {
    pub fn new(prefs: Prefs) -> SharedAudio {
        SharedAudio {
            settings: AudioSettings::load(&prefs),
            prefs,
        }
    }

    /// Persist and publish a change; false when nothing changed.
    pub fn set(&mut self, next: AudioSettings) -> bool {
        let p = self.prefs.clone();
        self.settings.apply(next, &p)
    }
}

/// The live microphone level 0..1, from whatever owns the mic right now (a call, Mumble, a test),
/// and whether a call is the one feeding it (the audio panel's `Test` then steps aside).
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct MicLevel {
    pub level: f32,
    pub from_call: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_72_load_clamps_and_falls_back() {
        let p = Prefs::memory();
        p.set(key::MASTER, "9");
        p.set(key::MIC_GAIN, "nope");
        p.set(key::MIC_THRESHOLD, "0.25");
        p.set(key::MIC, "dev-a");
        let s = AudioSettings::load(&p);
        assert_eq!((s.master, s.mic_gain, s.mic_threshold), (2.0, 1.0, 0.25));
        assert_eq!((s.mic_id.as_str(), s.speaker_id.as_str()), ("dev-a", ""));
    }

    #[test]
    fn conference_72_writes_only_changed_keys_and_clamps() {
        let p = Prefs::memory();
        let mut s = AudioSettings::default();
        assert!(!s.apply(s.clone(), &p), "no change writes nothing");
        assert_eq!(p.get(key::MASTER), None);
        let next = AudioSettings {
            master: 1.5,
            mic_gain: 99.0,
            ..s.clone()
        };
        assert!(s.apply(next, &p));
        assert_eq!(p.get(key::MASTER).as_deref(), Some("1.5"));
        assert_eq!(p.get(key::MIC_GAIN).as_deref(), Some("20"));
        assert_eq!(p.get(key::MIC), None);
        let bad = AudioSettings {
            master: f32::NAN,
            ..s.clone()
        };
        assert!(!s.apply(bad, &p), "a non-finite value keeps the current one");
        assert_eq!(s.master, 1.5);
    }
}
