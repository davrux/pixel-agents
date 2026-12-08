//! The Mumble connection on the desktop: `pa_mumble::MumbleService` on the one shared audio
//! engine, its events folded into `VoiceModel` once a frame, its commands sent from the panel.
//!
//! What leaves the machine to the world server is the channel name only (`voiceChannel {name}`,
//! MUMBLE-50), re-sent after a room reconnect. Calls suspend voice while they run (MUMBLE-12,
//! [`crate::VoiceSuspend`]). Files, next to the session file: `mumble.json` (settings),
//! `trusted-certs.json` (accepted server fingerprints), `mumble-secrets.json` (0600: password and
//! passphrase), the `pa-mb-*` preferences in the shared store.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use pa_client_core::net::{Outbox, ServerMsg};
use pa_mumble::view::{Intent, Notification, VoiceModel};
use pa_mumble::{MumbleEvent, MumbleHandle, Settings, TrustPrompt};
use serde_json::json;

use crate::VoiceSuspend;
use crate::audio_settings::{MicLevel, SharedAudio};

/// A certificate question waiting for the viewer, with the answer channel the controller awaits.
pub type TrustQueue = Arc<Mutex<VecDeque<(TrustPrompt, tokio::sync::oneshot::Sender<bool>)>>>;

/// The decider the controller asks (MUMBLE-04): the question is queued for the panel's dialog; a
/// dropped answer is "no".
struct UiTrust(TrustQueue);

impl pa_mumble::TrustDecider for UiTrust {
    fn decide(&self, prompt: TrustPrompt) -> futures_util::future::BoxFuture<'static, bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if let Ok(mut q) = self.0.lock() {
            q.push_back((prompt, tx));
        }
        Box::pin(async move { rx.await.unwrap_or(false) })
    }
}

/// The running service and the view model.
#[derive(Resource)]
pub struct Mumble {
    pub handle: MumbleHandle,
    events: Mutex<pa_mumble::EventRx<MumbleEvent>>,
    pub model: VoiceModel,
    /// The input level 0..1 while the panel watches it.
    pub level: f32,
    pub settings: Settings,
    pub trust: TrustQueue,
    /// A join/leave alert, shown in the panel for a few seconds (the OS notification of Electron).
    pub alert: Option<(Notification, f64)>,
    /// A refused certificate or another fatal error, until the next enable.
    pub fatal: Option<String>,
    pub secrets_stored: (bool, bool),
    /// Probe only: the window is held in a state the comparison tool staged, so what the service
    /// reports (nothing: it has no host) does not overwrite it.
    pub probe: bool,
    _rt: tokio::runtime::Runtime,
    _own_engine: Option<pa_audio::EngineHandle>,
}

pub struct MumblePlugin;

impl Plugin for MumblePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<super::panel::PanelState>()
            .add_systems(PostStartup, start)
            .init_resource::<super::probe::ProbeVoice>()
            .add_systems(Update, super::probe::apply)
            .add_systems(Update, (pump, suspend).run_if(resource_exists::<Mumble>))
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                (hotkeys, super::view::draw, super::panel::trust_dialog)
                    .chain()
                    .run_if(resource_exists::<Mumble>),
            )
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                super::panel::unavailable.run_if(not(resource_exists::<Mumble>)),
            );
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Start the controller once the shared engine exists. No engine (`PIXEL_RS_NO_AUDIO`, no device
/// backend) means no voice, as MUMBLE-01 has it.
fn start(mut commands: Commands, engine: Option<Res<pa_client_core::audio::AudioEngineRes>>, audio: Res<SharedAudio>) {
    let probe = std::env::var_os("PIXEL_RS_PROBE").is_some();
    let (engine_handle, own_engine) = match engine {
        Some(e) => (e.handle.clone(), None),
        // The comparison tool runs without sound; the window still has to be drawn, so the probe
        // starts a private engine (no device is opened until something is to be heard).
        None if probe => match pa_audio::AudioEngine::start(pa_audio::EngineConfig::default()) {
            Ok((h, _events)) => (h.clone(), Some(h)),
            Err(e) => {
                info!("mumble: off (no audio engine: {e})");
                return;
            }
        },
        None => {
            info!("mumble: off (no audio engine)");
            return;
        }
    };
    let rt = match pa_mumble::runtime() {
        Ok(rt) => rt,
        Err(e) => {
            warn!("mumble: no runtime ({e})");
            return;
        }
    };
    // Under the probe nothing is read from or written to the files of a real configuration.
    let dir = if probe { None } else { pa_client_core::app::saved::dir() };
    let trust_store = match &dir {
        Some(d) => pa_mumble::TrustHandle::open(&d.join("trusted-certs.json")),
        None => pa_mumble::TrustHandle::new(pa_mumble::TrustStore::default(), None),
    };
    let queue: TrustQueue = Arc::default();
    let gate = pa_mumble::TrustGate::new(trust_store, Arc::new(UiTrust(queue.clone())));
    let mut env = pa_mumble::MumbleEnv::new(rt.handle().clone(), gate, env!("CARGO_PKG_VERSION"));
    env.prefs = Arc::new(audio.prefs.clone());
    let secrets = dir
        .as_ref()
        .map(|d| Arc::new(crate::store::FileSecrets(d.join("mumble-secrets.json"))));
    let settings_store = dir.as_ref().map(|d| {
        Arc::new(pa_mumble::storage::FileSettingsStore(
            d.join(pa_mumble::settings::SETTINGS_FILE),
        ))
    });
    if let Some(s) = &settings_store {
        env.settings_store = Some(s.clone());
    }
    if let Some(s) = &secrets {
        env.secret_store = Some(s.clone());
    }
    let settings = pa_mumble::storage::load_settings(
        settings_store
            .as_deref()
            .map(|s| s as &dyn pa_mumble::storage::SettingsStore),
        secrets.as_deref().map(|s| s as &dyn pa_mumble::storage::SecretStore),
    );
    let stored = (
        !settings.secrets.password.is_empty(),
        !settings.secrets.passphrase.is_empty(),
    );
    let volumes = pa_mumble::prefs::load_user_volumes(&audio.prefs);
    let (handle, events) = pa_mumble::MumbleService::start(settings.clone(), &engine_handle, env);
    commands.insert_resource(Mumble {
        handle,
        events: Mutex::new(events),
        model: VoiceModel::new(volumes),
        level: 0.0,
        settings,
        trust: queue,
        alert: None,
        fatal: None,
        secrets_stored: stored,
        probe,
        _rt: rt,
        _own_engine: own_engine,
    });
}

#[allow(clippy::too_many_arguments)]
fn pump(
    mut mumble: ResMut<Mumble>,
    mut out: ResMut<Outbox>,
    mut rx: MessageReader<ServerMsg>,
    mut level: ResMut<MicLevel>,
    time: Res<Time<Real>>,
) {
    let now = now_ms();
    let m = &mut *mumble;
    let events: Vec<MumbleEvent> = match m.events.lock() {
        Ok(mut e) => std::iter::from_fn(|| e.try_recv().ok()).collect(),
        Err(_) => Vec::new(),
    };
    if m.probe {
        return;
    }
    for ev in events {
        match &ev {
            MumbleEvent::MicLevel(l) => {
                m.level = *l;
                if !level.from_call {
                    level.level = *l;
                }
            }
            MumbleEvent::Fatal(e) => m.fatal = Some(e.clone()),
            MumbleEvent::SecretsChanged(s) => {
                m.secrets_stored = (!s.password.is_empty(), !s.passphrase.is_empty());
            }
            MumbleEvent::State(s) if s.enabled => m.fatal = None,
            _ => {}
        }
        for intent in m.model.on_event(ev, now) {
            if let Intent::ReportChannel(name) = intent {
                out.send("voiceChannel", json!({ "name": name }));
            }
        }
    }
    m.settings = m.handle.settings();
    // MUMBLE-50: after a room (re)connect the last channel again, if there is one.
    for msg in rx.read() {
        if msg.ty == "viewerIdentity"
            && let Some(name) = m.model.reporter.on_room_connected()
        {
            out.send("voiceChannel", json!({ "name": name }));
        }
    }
    // MUMBLE-44: join/leave alerts (an in-app banner: there is no OS notification here).
    if let Some(n) = m.model.poll_alerts(now) {
        m.alert = Some((n, time.elapsed_secs_f64()));
    }
    if m.alert.as_ref().is_some_and(|(_, t)| time.elapsed_secs_f64() - t > 6.0) {
        m.alert = None;
    }
}

/// MUMBLE-12: a call holds voice suspended while it runs.
fn suspend(mut rx: MessageReader<VoiceSuspend>, mumble: Res<Mumble>) {
    for s in rx.read() {
        if s.on {
            mumble.handle.suspend(s.reason);
        } else {
            mumble.handle.resume(s.reason);
        }
    }
}

/// MUMBLE-47: the two accelerators, while the window has the focus and nothing is being typed.
fn hotkeys(
    mut contexts: bevy_egui::EguiContexts,
    mumble: Res<Mumble>,
    panel: Res<super::panel::PanelState>,
    focus: Res<pa_client_core::UiFocus>,
) {
    if panel.recording.is_some() || focus.keyboard {
        return;
    }
    let (mic, deaf) = (
        mumble.settings.hotkey_mute_mic.clone(),
        mumble.settings.hotkey_deafen.clone(),
    );
    if mic.is_empty() && deaf.is_empty() {
        return;
    }
    let Ok(ctx) = contexts.ctx_mut() else { return };
    let pressed: Vec<String> = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                pa_client_core::egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } => super::hotkey::accelerator(*key, *modifiers),
                _ => None,
            })
            .collect()
    });
    for a in pressed {
        if !mic.is_empty() && a == mic {
            mumble.handle.toggle_mic();
        } else if !deaf.is_empty() && a == deaf {
            mumble.handle.toggle_deaf();
        }
    }
}
