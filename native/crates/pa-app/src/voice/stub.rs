//! The voice entry points of a build without the `voice` feature: nothing starts, nothing draws.

use crate::window::App;

/// What the voice views ask for (nothing: this build has no voice).
pub type Intents = Vec<()>;

/// What the voice workers say (nothing).
#[derive(Debug)]
pub enum VoiceAnswer {}

/// No voice in this build.
pub struct VoiceHost;

impl VoiceHost {
    /// Nothing to read.
    pub fn new(_: Option<&std::path::Path>) -> VoiceHost {
        VoiceHost
    }

    /// No hotkeys in this build.
    pub fn fallback_hit(&self, _accelerator: &str) -> Option<super::HotkeyAction> {
        None
    }
}

impl App {
    pub(crate) fn voice_configured(&self) -> bool {
        false
    }
    pub(crate) fn voice_start(&mut self) -> bool {
        false
    }
    pub(crate) fn voice_toggle_panel(&mut self) {
        self.say_status("This build has no voice (Mumble).");
    }
    pub(crate) fn mic_button(&mut self) {
        if !self.call_toggle_mic() {
            self.say_status("This build has no voice (Mumble).");
        }
    }
    pub(crate) fn voice_toggle_mic(&mut self) {}
    pub(crate) fn voice_toggle_deafen(&mut self) {}
    pub(crate) fn voice_shutdown(&mut self) {}
    pub(crate) fn poll_voice_hotkeys(&mut self) {}
    pub(crate) fn run_hotkey_action(&mut self, _: super::HotkeyAction) {}
    pub(crate) fn on_audio_event(&mut self, _: pa_audio::EngineEvent) {}
    pub(crate) fn on_voice_answer(&mut self, a: VoiceAnswer) {
        match a {}
    }
    pub(crate) fn poll_voice_alerts(&mut self) {}
    pub(crate) fn voice_deadline(&self) -> Option<std::time::Instant> {
        None
    }
    pub(crate) fn settle_voice_trust(&mut self) {}
    #[allow(dead_code)]
    pub(crate) fn voice_trust_open(&self) -> bool {
        false
    }
    pub(crate) fn show_voice_trust(&mut self, _: &egui::Context) {}
    pub(crate) fn show_voice_dock(&mut self, _: &egui::Context, _: &mut pa_kit::Dock) -> Intents {
        Vec::new()
    }
    pub(crate) fn show_audio_popover(&mut self, _: &egui::Context) -> Intents {
        Vec::new()
    }
    pub(crate) fn run_voice_intents(&mut self, _: Intents) {}
    /// The audio settings a call starts with (the defaults: no voice, no stored record).
    #[cfg(feature = "conference")]
    pub(crate) fn voice_audio_for_call(&self) -> pa_conference::AudioSettings {
        pa_conference::AudioSettings::default()
    }
    /// Mumble is suspended around a call: nothing to suspend.
    #[cfg(feature = "conference")]
    pub(crate) fn voice_suspend(&mut self, _on: bool) {}
}
