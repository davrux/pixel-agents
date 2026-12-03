//! The desktop's ONE audio engine (`pa-audio`): chimes, race sound, Mumble and calls all play
//! through the same [`pa_audio::EngineHandle`], so there is one mixer, one output device and one
//! volume. Native only — the browser plays sound through WebAudio ([`crate::sound`]) and has no
//! Mumble.
//!
//! Started once at startup. Devices open lazily (the playback stream when something is to be
//! heard, the capture stream with the first microphone tap), so an idle client costs nothing here.
//! A machine where the engine cannot start simply has no [`AudioEngineRes`]; everything that
//! plays sound treats that as silence.

use std::sync::Mutex;
use std::sync::mpsc::Receiver;

use bevy::prelude::*;
pub use pa_audio::{EngineEvent, EngineHandle};

/// The shared engine. The Mumble / call UI takes `handle` for its taps and sources and drains
/// `events` (device lists, levels) — nothing else reads them.
#[derive(Resource)]
pub struct AudioEngineRes {
    pub handle: EngineHandle,
    pub events: Mutex<Receiver<EngineEvent>>,
}

pub(crate) struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        if std::env::var_os("PIXEL_RS_NO_AUDIO").is_some() {
            info!("audio: off (PIXEL_RS_NO_AUDIO)");
            return;
        }
        match pa_audio::AudioEngine::start(pa_audio::EngineConfig::default()) {
            Ok((handle, events)) => {
                app.insert_resource(AudioEngineRes {
                    handle,
                    events: Mutex::new(events),
                });
            }
            Err(e) => warn!("audio: the engine did not start ({e}); this client is silent"),
        }
    }
}
