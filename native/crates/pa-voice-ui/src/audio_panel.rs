//! The shared audio settings panel (CONFERENCE-72, CONFERENCE-76): the one place the persistent
//! device and sink choice is made. Rows `Mic` and `Speaker` (first option `System default`),
//! `Mic sens.` 0..2000, `Volume` 0..200, `Threshold` 0..100, the `Level` meter and `Test`. Every
//! input writes the whole record at once ([`Intent::Audio`]); the running call follows.

use pa_audio::Devices;
use pa_kit::tokens::*;

use crate::Intent;
use crate::widgets::{device_picker, level_meter, slider_row};

/// The legacy `pa-zv-*` keys.
pub mod key {
    /// Input device id.
    pub const MIC: &str = "pa-zv-mic";
    /// Output device id.
    pub const SPEAKER: &str = "pa-zv-speaker";
    /// Master volume.
    pub const MASTER: &str = "pa-zv-master";
    /// Mic gain.
    pub const MIC_GAIN: &str = "pa-zv-micgain";
    /// Voice-activity threshold.
    pub const MIC_THRESHOLD: &str = "pa-zv-micthresh";
}

/// The audio settings record (`audioSettings.ts`).
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSettings {
    /// Input device id, `""` = system default.
    pub mic_id: String,
    /// Output device id, `""` = system default.
    pub speaker_id: String,
    /// Master volume 0..2.
    pub master: f32,
    /// Mic gain 0..20.
    pub mic_gain: f32,
    /// Threshold 0..1.
    pub mic_threshold: f32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            mic_id: String::new(),
            speaker_id: String::new(),
            master: 1.0,
            mic_gain: 1.0,
            mic_threshold: 0.0,
        }
    }
}

/// A slider value as the original stored it: a multiple of 0.01 written as a plain decimal.
fn store_num(x: f32) -> String {
    pa_mumble::prefs::js_format((f64::from(x) * 100.0).round() / 100.0)
}

fn num(s: Option<String>, default: f32, lo: f64, hi: f64) -> f32 {
    let Some(s) = s else { return default };
    let v = pa_mumble::settings::js_number(&serde_json::Value::String(s));
    if v.is_finite() {
        v.clamp(lo, hi) as f32
    } else {
        default
    }
}

impl AudioSettings {
    /// Reads the stored record; a non-finite number falls back to that field's default.
    pub fn load(store: &dyn pa_mumble::PrefStore) -> Self {
        let d = Self::default();
        Self {
            mic_id: store.get(key::MIC).unwrap_or_default(),
            speaker_id: store.get(key::SPEAKER).unwrap_or_default(),
            master: num(store.get(key::MASTER), d.master, 0.0, 2.0),
            mic_gain: num(store.get(key::MIC_GAIN), d.mic_gain, 0.0, 20.0),
            mic_threshold: num(store.get(key::MIC_THRESHOLD), d.mic_threshold, 0.0, 1.0),
        }
    }

    /// Writes only the keys that differ from `old` (`setAudioSettings`: a no-change patch writes
    /// nothing and notifies nobody). Returns whether anything changed.
    pub fn save_changes(&self, old: &AudioSettings, store: &dyn pa_mumble::PrefStore) -> bool {
        let mut changed = false;
        let mut put = |k: &str, v: String, differs: bool| {
            if differs {
                store.set(k, &v);
                changed = true;
            }
        };
        put(key::MIC, self.mic_id.clone(), self.mic_id != old.mic_id);
        put(
            key::SPEAKER,
            self.speaker_id.clone(),
            self.speaker_id != old.speaker_id,
        );
        put(
            key::MASTER,
            store_num(self.master),
            self.master != old.master,
        );
        put(
            key::MIC_GAIN,
            store_num(self.mic_gain),
            self.mic_gain != old.mic_gain,
        );
        put(
            key::MIC_THRESHOLD,
            store_num(self.mic_threshold),
            self.mic_threshold != old.mic_threshold,
        );
        changed
    }
}

/// Data the audio settings panel draws.
#[derive(Debug, Clone, Default)]
pub struct AudioView {
    /// The stored settings.
    pub settings: AudioSettings,
    /// Devices.
    pub devices: Devices,
    /// Input level 0..1 (from a call, a Mumble session or a test).
    pub level: f32,
    /// A call feeds the meter: `Test` is disabled with an explanation.
    pub call_live: bool,
    /// A mic test is running (the button reads `Stop`).
    pub testing: bool,
    /// The last test failed: `No mic` is shown (the app clears it after 2000 ms).
    pub test_failed: bool,
}

/// The audio settings panel.
pub struct AudioSettingsPanel;

/// The tooltip of the disabled `Test` button.
pub const TEST_BLOCKED: &str = "A call is using the mic — this is its live level";

impl AudioSettingsPanel {
    /// Draws the rows; returns the intents. The layout is `#pa-as` (`AudioSettingsUI.ts`): rows
    /// 0.45 rem apart, a 4.5 rem label column, no number beside a slider, the meter sharing its
    /// row with `Test`, and the explanation under it.
    pub fn show(ui: &mut egui::Ui, view: &AudioView) -> Vec<Intent> {
        use crate::widgets::{RowMetrics, form_row};
        let mut out = Vec::new();
        let mut s = view.settings.clone();
        let devs = &view.devices;
        let m = RowMetrics::AUDIO;
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        ui.add_space(9.0);
        if let Some(id) = device_picker(ui, "Mic", &devs.inputs, &s.mic_id, true, m) {
            s.mic_id = id;
        }
        ui.add_space(9.0);
        if let Some(id) = device_picker(ui, "Speaker", &devs.outputs, &s.speaker_id, true, m) {
            s.speaker_id = id;
        }
        ui.add_space(9.0);
        if let Some(v) = slider_row(
            ui,
            "Mic sens.",
            s.mic_gain * 100.0,
            0.0..=2000.0,
            1.0,
            None,
            None,
            m,
        ) {
            s.mic_gain = (v / 100.0).clamp(0.0, 20.0);
        }
        ui.add_space(9.0);
        if let Some(v) = slider_row(
            ui,
            "Volume",
            s.master * 100.0,
            0.0..=200.0,
            1.0,
            None,
            None,
            m,
        ) {
            s.master = (v / 100.0).clamp(0.0, 2.0);
        }
        ui.add_space(9.0);
        if let Some(v) = slider_row(
            ui,
            "Threshold",
            s.mic_threshold * 100.0,
            0.0..=100.0,
            1.0,
            None,
            None,
            m,
        ) {
            s.mic_threshold = (v / 100.0).clamp(0.0, 1.0);
        }
        ui.add_space(9.0);
        let label = if view.test_failed {
            "No mic"
        } else if view.testing {
            "Stop"
        } else {
            "Test"
        };
        form_row(ui, "Level", 30.0, m, |ui, at| {
            // `#pa-as-test`: 0.8 rem, padding 0.25 by 0.6 rem, at the row's right edge.
            let mut right = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("pa-voice-ui/audio-test")
                    .max_rect(at)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            let mut test_w = 0.0;
            right.add_enabled_ui(!view.call_live, |ui| {
                let r = pa_kit::compact_btn(
                    ui,
                    label,
                    label,
                    0.8 * REM,
                    egui::vec2(0.6 * REM, 5.0),
                    false,
                );
                test_w = r.rect.width();
                let r = if view.call_live {
                    r.on_disabled_hover_text(TEST_BLOCKED)
                } else {
                    r
                };
                if r.clicked() && !view.call_live {
                    out.push(Intent::AudioTest(!view.testing));
                }
            });
            let w = (at.width() - test_w - m.gap).max(40.0);
            ui.allocate_ui(egui::vec2(w, 16.0), |ui| {
                level_meter(ui, view.level, s.mic_threshold);
            });
        });
        ui.add_space(12.0);
        let mut sink = Vec::new();
        pa_kit::user_text_ext(
            ui,
            &pa_kit::RichText::plain(
                "Used by every call you join. Below the threshold nothing is transmitted, so raise it until the meter stops twitching at silence.",
            ),
            &pa_kit::UserTextOpts {
                size: 0.78 * REM,
                line_height: (0.78 * REM * 1.5).round(),
                color: DIM,
                wrap: true,
                selectable: false,
                ..pa_kit::UserTextOpts::default()
            },
            &mut sink,
        );
        if s != view.settings {
            out.push(Intent::Audio(s));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_mumble::MemoryPrefs;

    #[test]
    fn conference_72_load_clamps_and_falls_back() {
        let p = MemoryPrefs::with(&[
            (key::MASTER, "9"),
            (key::MIC_GAIN, "nope"),
            (key::MIC_THRESHOLD, "0.25"),
            (key::MIC, "dev-a"),
        ]);
        let s = AudioSettings::load(&p);
        assert_eq!(s.master, 2.0);
        assert_eq!(s.mic_gain, 1.0);
        assert_eq!(s.mic_threshold, 0.25);
        assert_eq!(s.mic_id, "dev-a");
        assert_eq!(s.speaker_id, "");
    }

    #[test]
    fn conference_72_writes_only_changed_keys() {
        let p = MemoryPrefs::new();
        let old = AudioSettings::default();
        assert!(!old.save_changes(&old, &p), "no change writes nothing");
        assert!(p.snapshot().is_empty());
        let new = AudioSettings {
            master: 1.5,
            mic_id: "x".into(),
            ..old.clone()
        };
        assert!(new.save_changes(&old, &p));
        let snap = p.snapshot();
        assert_eq!(snap.len(), 2);
        assert_eq!(snap[key::MASTER], "1.5");
        assert_eq!(snap[key::MIC], "x");
    }
}
