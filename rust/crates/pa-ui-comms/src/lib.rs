//! Communication: meeting areas and video calls (LiveKit), the Mumble voice UI and the audio
//! panel. (Matrix is `pa-ui-matrix`.)
//!
//! Depends on `pa-client-core` (the contract: [`ServerMsg`] in, [`Outbox`] out, [`Panels`], the
//! kit) and reads one message of `pa-world-render` (`input::ConferenceClick`, a click on a
//! monitor). Panels drawn here: `"audio"` (the audio settings popover) and `"mumble"` (the Mumble
//! window, desktop only). The HUD's mic button and the audio live dot are [`hud`].
//!
//! Platforms:
//! - **Desktop**: Mumble through `pa-mumble`, sound through the one shared `pa-audio` engine
//!   (`pa_client_core::audio::AudioEngineRes`), calls through the LiveKit port in [`lk`]
//!   (feature `calls`; without it a call says it is not available in this build).
//! - **Browser**: calls through livekit-client (JS, which the page must load as
//!   `window.LivekitClient`), devices through `navigator.mediaDevices`. No Mumble: a browser cannot
//!   open the raw TCP socket it speaks, so the Mumble panel only says so (the Phaser client simply
//!   had no Mumble panel in a browser).
//!
//! [`ServerMsg`]: pa_client_core::net::ServerMsg
//! [`Outbox`]: pa_client_core::net::Outbox
//! [`Panels`]: pa_client_core::Panels

pub mod audio_panel;
pub mod audio_settings;
pub mod conference;
pub use conference::probe::ProbeCall;
pub mod devices;
pub mod hud;
pub mod look;

/// The request a probe step `mumble ...` leaves for the Mumble window's fixture (native only reads it).
#[derive(bevy::prelude::Resource, Default)]
pub struct ProbeVoice(pub Option<String>);
#[cfg(not(target_arch = "wasm32"))]
pub mod lk;
pub mod store;
pub mod voice;

use bevy::prelude::*;

/// Panel ids drawn here.
pub mod ids {
    /// 🔊 the audio settings popover.
    pub const AUDIO: &str = "audio";
    /// 🎧 the Mumble window.
    pub const MUMBLE: &str = "mumble";
}

/// A call holds Mumble suspended for `reason` while it runs (MUMBLE-12): `on` at connect, off at
/// teardown. Only the desktop has a Mumble to suspend.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceSuspend {
    pub reason: &'static str,
    pub on: bool,
}

pub struct CommsPlugin;

impl Plugin for CommsPlugin {
    fn build(&self, app: &mut App) {
        let prefs = store::Prefs::open();
        app.insert_resource(audio_settings::SharedAudio::new(prefs))
            .init_resource::<audio_settings::MicLevel>()
            .add_message::<VoiceSuspend>()
            .add_plugins((
                conference::ConferencePlugin,
                voice::VoicePlugin,
                audio_panel::AudioPanelPlugin,
                hud::HudPlugin,
            ));
    }
}
