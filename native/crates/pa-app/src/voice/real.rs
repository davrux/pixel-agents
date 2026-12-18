//! Mumble voice (UI-77, MUMBLE-*): the service, its panel in the right dock, the stored
//! preferences, the trust question of a voice server's certificate, the global hotkeys and the
//! `voiceChannel` report.
//!
//! `pa-mumble` owns the connection and `pa-voice-ui` the panel and the model; neither touches the
//! other and neither touches the application. This file is the one place that does what the panel
//! asked (`pa_voice_ui::Intent`), feeds the service's events to the model, and hands the model's
//! answers (a channel report, an OS notification) to the room and the platform.
//!
//! The service is started lazily: when a stored host exists (the person set voice up before) or
//! when the Mumble button is first pressed. A client that never uses voice never opens an audio
//! device and never starts the engine for it (devices are opened lazily by the engine anyway,
//! UI-91).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use pa_audio::Devices;
use pa_kit::Dock;
use pa_mumble::service::VoiceState;
use pa_mumble::{
    MumbleEnv, MumbleEvent, MumbleHandle, MumbleService, PrefStore, Roster, Settings, TlsDialer,
    TrustDecider, TrustGate,
};
use pa_net::tls::TrustPrompt;
use pa_voice_ui::{
    AudioSettings, DockPrefs, Intent, MumblePanel, MumblePanelState, MumbleView, Suggestion,
    VoiceModel,
};

use super::HotkeyAction;
use crate::events::Outbox;
use crate::hooks::Answer;
use crate::session::AppEvent;
use crate::window::App;

/// The keychain keys of the two Mumble secrets.
pub const PASSWORD_KEY: &str = "mumble-password";
/// The keychain key of the identity passphrase.
pub const PASSPHRASE_KEY: &str = "mumble-passphrase";
/// The preference file of the voice keys (`pa-mb-*`, `pa-zv-*`).
pub const PREFS_FILE: &str = "voice-prefs.json";

/// A string key/value store on a JSON file in the data directory: the shape of the `localStorage`
/// the TypeScript kept `pa-mb-*` and `pa-zv-*` in. Every write is best effort (the trait says so):
/// a failed save costs the value at the next launch and nothing else.
pub struct FilePrefs {
    path: Option<PathBuf>,
    map: Mutex<BTreeMap<String, String>>,
}

impl FilePrefs {
    /// Opens (or starts empty) the store at `path`; `None` keeps it in memory.
    pub fn open(path: Option<PathBuf>) -> FilePrefs {
        let map = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .filter(|b| b.len() <= 256 * 1024)
            .and_then(|b| serde_json::from_slice::<BTreeMap<String, String>>(&b).ok())
            .unwrap_or_default();
        FilePrefs {
            path,
            map: Mutex::new(map),
        }
    }
}

impl PrefStore for FilePrefs {
    fn get(&self, key: &str) -> Option<String> {
        self.map.lock().ok()?.get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) {
        let Ok(mut m) = self.map.lock() else { return };
        if m.get(key).map(String::as_str) == Some(value) {
            return;
        }
        if m.len() >= 256 && !m.contains_key(key) {
            return;
        }
        m.insert(key.to_owned(), value.chars().take(8192).collect());
        if let (Some(p), Ok(text)) = (&self.path, serde_json::to_vec(&*m)) {
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, p);
            }
        }
    }
}

/// What the voice views ask for.
pub type Intents = Vec<Intent>;

/// What an audio-engine event means to the voice service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EngineReport {
    /// The microphone would not open: `mic unavailable: <reason>`.
    Mic(String),
    /// The neural filter could not run: `Noise filter unavailable: <reason>`.
    NoiseFilter(String),
}

/// Which engine events the voice header shows (the engine words a microphone failure
/// `microphone: <reason>`).
pub(crate) fn engine_report(ev: &pa_audio::EngineEvent) -> Option<EngineReport> {
    match ev {
        pa_audio::EngineEvent::NoiseFilterUnavailable(r) => {
            Some(EngineReport::NoiseFilter(r.clone()))
        }
        pa_audio::EngineEvent::Error(m) => m
            .strip_prefix("microphone: ")
            .map(|r| EngineReport::Mic(r.to_owned())),
        _ => None,
    }
}

/// What the voice workers say to the main thread.
#[derive(Debug)]
pub enum VoiceAnswer {
    /// An event of the service.
    Event(MumbleEvent),
    /// The service wants a certificate put to the person; the answer goes back through `reply`.
    Trust {
        /// The certificate.
        prompt: TrustPrompt,
        /// `true` only for an explicit accept.
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    /// `GET /mumble/config` answered (`None`: no suggestion).
    Suggestion(Option<Suggestion>),
}

/// Puts the service's trust question on the mailbox: the main thread opens the dialog.
struct MailboxDecider {
    out: Outbox<AppEvent>,
}

impl TrustDecider for MailboxDecider {
    fn decide(&self, prompt: TrustPrompt) -> BoxFuture<'static, bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.out
            .post(AppEvent::Answer(Answer::Voice(VoiceAnswer::Trust {
                prompt,
                reply: tx,
            })));
        Box::pin(async move { rx.await.unwrap_or(false) })
    }
}

/// A trust question that is on screen.
struct OpenTrust {
    dialog: pa_shell::TrustDialog,
    reply: Option<tokio::sync::oneshot::Sender<bool>>,
}

/// The voice state of the application.
pub struct VoiceHost {
    handle: Option<MumbleHandle>,
    /// The model: log, alerts, the channel reporter, local volumes.
    pub model: VoiceModel,
    /// The panel's own state.
    pub panel: MumblePanelState,
    /// The dock it lives in.
    pub dock_prefs: DockPrefs,
    /// The panel is on screen.
    pub open: bool,
    prefs: Arc<FilePrefs>,
    /// The audio settings record (`pa-zv-*`).
    pub audio: AudioSettings,
    devices: Devices,
    /// The engine is polling the device list because a picker is on screen.
    watching_devices: bool,
    level: f32,
    suggestion: Option<Suggestion>,
    password_stored: bool,
    passphrase_stored: bool,
    trust: Vec<OpenTrust>,
    hotkeys: Vec<(u32, HotkeyAction)>,
    /// The accelerators (canonical form) whose OS registration did not take: they are matched
    /// against the keys the focused window receives instead (MUMBLE-47).
    fallback: Vec<(String, HotkeyAction)>,
    /// A mic test of the Audio popover is running.
    pub testing: bool,
    synthetic: VoiceState,
}

impl VoiceHost {
    /// A host with nothing running; the stored preferences are read.
    pub fn new(data_dir: Option<&std::path::Path>) -> VoiceHost {
        let prefs = Arc::new(FilePrefs::open(data_dir.map(|d| d.join(PREFS_FILE))));
        let dock_prefs = DockPrefs::load(prefs.as_ref());
        let audio = AudioSettings::load(prefs.as_ref());
        let volumes = prefs
            .get(pa_mumble::prefs::key::USER_VOLUMES)
            .and_then(|t| serde_json::from_str::<BTreeMap<String, f32>>(&t).ok())
            .unwrap_or_default();
        VoiceHost {
            handle: None,
            model: VoiceModel::new(volumes),
            panel: MumblePanelState::default(),
            open: dock_prefs.right().is_some(),
            dock_prefs,
            prefs,
            audio,
            devices: Devices::default(),
            watching_devices: false,
            level: 0.0,
            suggestion: None,
            password_stored: false,
            passphrase_stored: false,
            trust: Vec::new(),
            hotkeys: Vec::new(),
            fallback: Vec::new(),
            testing: false,
            synthetic: idle_state(),
        }
    }

    /// The action a key the focused window received stands for, when it is one of the two stored
    /// accelerators that have no OS registration. `accelerator` is the canonical form of the
    /// pressed combination (`Ctrl+Shift+M`): a string compare, as in the TypeScript.
    pub fn fallback_hit(&self, accelerator: &str) -> Option<HotkeyAction> {
        self.fallback
            .iter()
            .find(|(a, _)| a == accelerator)
            .map(|(_, k)| *k)
    }

    /// The service handle, when it runs.
    pub fn handle(&self) -> Option<&MumbleHandle> {
        self.handle.as_ref()
    }

    /// The microphone is muted (what the top bar's mic button shows): only meaningful in a session.
    pub fn mic_muted(&self) -> bool {
        self.model.state.as_ref().is_some_and(|s| !s.mic_on)
    }

    /// The input level 0..1 for the equaliser.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// When the alert queue next needs a look, in epoch-free monotonic milliseconds.
    pub fn next_alert_deadline_ms(&self) -> Option<u64> {
        self.model.next_alert_deadline_ms()
    }
}

/// What the panel shows before there is a service: off, nothing configured.
fn idle_state() -> VoiceState {
    VoiceState {
        enabled: false,
        suspended: false,
        connected: false,
        connecting: false,
        mic_on: false,
        deafened: false,
        mic_gain: 1.0,
        mic_threshold: 0.0,
        master: 1.0,
        channel: 0,
        channel_name: String::new(),
        registered: false,
        join_alerts: true,
        noise_filter: false,
        host: String::new(),
        error: None,
        notice: None,
        notice_hint: None,
        gave_up: false,
    }
}

fn now_ms() -> u64 {
    crate::exec::monotonic_ms() as u64
}

/// Both clocks the voice model reads: monotonic for the alerts, wall for the activity log's
/// timestamps (see [`pa_voice_ui::Now`]).
fn now() -> pa_voice_ui::Now {
    let wall_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    pa_voice_ui::Now {
        mono_ms: now_ms(),
        wall_ms,
    }
}

impl App {
    fn voice_settings_path(&self) -> PathBuf {
        self.paths.data_dir.join(pa_mumble::settings::SETTINGS_FILE)
    }

    fn load_voice_settings(&self) -> Settings {
        let mut s = Settings::load(&self.voice_settings_path());
        let get = |k: &str| {
            self.platform
                .secrets
                .get(k)
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        s.secrets.password = get(PASSWORD_KEY);
        s.secrets.passphrase = get(PASSPHRASE_KEY);
        s
    }

    /// Whether voice has ever been configured here: a stored host.
    pub(crate) fn voice_configured(&self) -> bool {
        !Settings::load(&self.voice_settings_path()).host.is_empty()
    }

    /// Starts the service if it is not running. Returns whether one runs now.
    pub(crate) fn voice_start(&mut self) -> bool {
        if self.voice.handle.is_some() {
            return true;
        }
        let Some(engine) = self.subsystems.engine() else {
            self.say_status("Voice is unavailable: the audio engine did not start.");
            return false;
        };
        let settings = self.load_voice_settings();
        self.voice.password_stored = !settings.secrets.password.is_empty();
        self.voice.passphrase_stored = !settings.secrets.passphrase.is_empty();
        let env = MumbleEnv {
            rt: self.rt.handle().clone(),
            trust: TrustGate::new(
                self.tls.trust.clone(),
                Arc::new(MailboxDecider {
                    out: self.out.clone(),
                }),
            ),
            prefs: self.voice.prefs.clone(),
            dialer: Arc::new(TlsDialer),
            os: pa_mumble::platform_os().to_owned(),
            os_version: env!("CARGO_PKG_VERSION").to_owned(),
            settings_path: Some(self.voice_settings_path()),
        };
        let (handle, mut rx) = {
            let _g = self.rt.enter();
            MumbleService::start(settings.clone(), &engine, env)
        };
        let out = self.out.clone();
        self.rt.spawn(async move {
            while let Some(ev) = rx.recv().await {
                out.post(AppEvent::Answer(Answer::Voice(VoiceAnswer::Event(ev))));
            }
        });
        self.voice.devices = engine.devices();
        self.voice.handle = Some(handle);
        self.apply_voice_hotkeys(&settings);
        self.fetch_voice_suggestion();
        true
    }

    fn fetch_voice_suggestion(&self) {
        let Some(http) = self.http() else { return };
        let out = self.out.clone();
        self.rt.spawn(async move {
            let s = pa_net::routes::mumble_config(&http)
                .await
                .ok()
                .and_then(|v| pa_net::routes::mumble_suggestion(&v))
                .map(|m| Suggestion {
                    host: m.host,
                    port: m.port,
                    channel: m.channel,
                });
            out.post(AppEvent::Answer(Answer::Voice(VoiceAnswer::Suggestion(s))));
        });
    }

    /// The top bar's `Mumble` button: shows or hides the dock, starting the service the first time.
    pub(crate) fn voice_toggle_panel(&mut self) {
        if self.voice.open {
            self.voice.open = false;
            let i = self.voice.panel.hidden();
            self.run_voice_intents(i);
        } else {
            self.voice_start();
            self.voice.open = true;
            if self.voice.dock_prefs.right().is_none() {
                self.voice.dock_prefs.open = true;
            }
        }
        self.voice.dock_prefs.open = self.voice.open;
        self.voice.dock_prefs.save(self.voice.prefs.as_ref());
        if let Some(r) = &mut self.win {
            r.ui_dirty = true;
        }
    }

    /// The top bar's mic button and the `M` key outside a call (the tray's item does the same).
    pub(crate) fn voice_toggle_mic(&mut self) {
        match &self.voice.handle {
            Some(h) => h.toggle_mic(),
            None => self.say_status("Voice is not connected."),
        }
    }

    /// The top bar's mic button: in a call the call's microphone, else the Mumble one.
    pub(crate) fn mic_button(&mut self) {
        if !self.call_toggle_mic() {
            self.voice_toggle_mic();
        }
    }

    /// The tray's deafen item.
    pub(crate) fn voice_toggle_deafen(&mut self) {
        match &self.voice.handle {
            Some(h) => h.toggle_deaf(),
            None => self.say_status("Voice is not connected."),
        }
    }

    /// Quit step 1: a clean leave for the voice server (SHELL-48).
    pub(crate) fn voice_shutdown(&mut self) {
        if let Some(h) = self.voice.handle.take() {
            h.shutdown(std::time::Duration::from_millis(1500));
        }
    }

    /// Registers the two accelerators; a failure is best effort (a Wayland session without the
    /// portal has none, DEV-15) and leaves that accelerator to the in-window fallback, which
    /// matches it against the keys the focused window receives (MUMBLE-47).
    pub(crate) fn apply_voice_hotkeys(&mut self, s: &Settings) {
        for (id, _) in std::mem::take(&mut self.voice.hotkeys) {
            self.platform.hotkeys.unregister(id);
        }
        self.voice.fallback.clear();
        for (text, kind) in [
            (&s.hotkey_mute_mic, HotkeyAction::Mic),
            (&s.hotkey_deafen, HotkeyAction::Deafen),
        ] {
            let Some(acc) = pa_platform::accelerator::parse(text) else {
                continue;
            };
            match self.platform.hotkeys.register(&acc) {
                Ok(id) => self.voice.hotkeys.push((id, kind)),
                // Only an accelerator the OS did not take is matched here: one it did take would
                // fire twice (once from the OS, once from the focused window).
                Err(_) => self
                    .voice
                    .fallback
                    .push((pa_platform::accelerator::format(&acc), kind)),
            }
        }
        // The hotkeys are read by the one-second timer that also drains the tray; with no tray
        // host that timer is not armed, so a registered hotkey arms it (DEV-APP-7).
        if !self.voice.hotkeys.is_empty() && self.tray_poll_at.is_none() {
            self.tray_poll_at = Some(std::time::Instant::now());
        }
    }

    /// Does what a hotkey asked, whichever way it arrived.
    pub(crate) fn run_hotkey_action(&mut self, a: HotkeyAction) {
        match a {
            HotkeyAction::Mic => self.voice_toggle_mic(),
            HotkeyAction::Deafen => self.voice_toggle_deafen(),
        }
    }

    /// Drains the global hotkeys (called on the one-second timer that also drains the tray).
    pub(crate) fn poll_voice_hotkeys(&mut self) {
        if self.voice.hotkeys.is_empty() {
            return;
        }
        for (id, pressed) in self.platform.hotkeys.events() {
            if !pressed {
                continue;
            }
            if let Some(&(_, a)) = self.voice.hotkeys.iter().find(|(i, _)| *i == id) {
                self.run_hotkey_action(a);
            }
        }
    }

    /// The audio engine reported something. A microphone that would not open and a noise filter
    /// that could not run are what the voice panel shows in its header (MUMBLE-27, 31, 39); the
    /// device list is what its pickers offer.
    pub(crate) fn on_audio_event(&mut self, ev: pa_audio::EngineEvent) {
        match &ev {
            pa_audio::EngineEvent::DevicesChanged(d) => self.voice.devices = d.clone(),
            pa_audio::EngineEvent::Error(m) => tracing::warn!("audio: {m}"),
            _ => {}
        }
        match (engine_report(&ev), self.voice.handle.as_ref()) {
            (Some(EngineReport::Mic(why)), Some(h)) => h.report_mic_error(&why),
            (Some(EngineReport::NoiseFilter(why)), Some(h)) => h.report_noise_filter_error(&why),
            _ => {}
        }
        if let Some(r) = &mut self.win {
            r.ui_dirty = true;
        }
    }

    /// Whether the neural noise filter can run at all here: this build has it and the bundle
    /// carries its model (MUMBLE-31).
    fn noise_filter_available(&mut self) -> bool {
        self.subsystems
            .engine()
            .is_some_and(|e| e.capture().deepfilter_available())
    }

    /// An answer of the voice workers.
    pub(crate) fn on_voice_answer(&mut self, a: VoiceAnswer) {
        match a {
            VoiceAnswer::Event(ev) => self.on_mumble_event(ev),
            VoiceAnswer::Trust { prompt, reply } => {
                let dialog = pa_shell::TrustDialog::for_what(prompt, "voice server");
                self.voice.trust.push(OpenTrust {
                    dialog,
                    reply: Some(reply),
                });
            }
            VoiceAnswer::Suggestion(s) => self.voice.suggestion = s,
        }
    }

    fn on_mumble_event(&mut self, ev: MumbleEvent) {
        match &ev {
            MumbleEvent::MicLevel(l) => {
                self.voice.level = *l;
                self.menus.bar.mic_level = *l;
            }
            MumbleEvent::SecretsChanged(s) => {
                // Written to the keychain, never to mumble.json; a failure is swallowed and shows
                // as `keychainAvailable: false` in the form (mumble.md 5.2).
                let _ = self.store_voice_secret(PASSWORD_KEY, &s.password);
                let _ = self.store_voice_secret(PASSPHRASE_KEY, &s.passphrase);
                self.voice.password_stored = !s.password.is_empty();
                self.voice.passphrase_stored = !s.passphrase.is_empty();
            }
            MumbleEvent::Fatal(m) => self.say_status(&format!("Voice: {m}")),
            MumbleEvent::State(s) => {
                self.menus.bar.mic_muted = !s.mic_on;
                let tray = pa_platform::tray::VoiceState {
                    connected: s.connected,
                    mic_on: s.mic_on,
                    deafened: s.deafened,
                };
                let i = self.shell.set_voice_state(tray);
                self.run_shell_intents(i);
            }
            _ => {}
        }
        let intents = self.voice.model.on_event(ev, now());
        self.run_voice_intents(intents);
        if let Some(r) = &mut self.win {
            r.ui_dirty = true;
        }
    }

    fn store_voice_secret(&self, key: &str, value: &str) -> bool {
        if value.is_empty() {
            self.platform.secrets.delete(key).is_ok()
        } else {
            self.platform.secrets.set(key, value).is_ok()
        }
    }

    /// The raised alerts become OS notifications (MUMBLE-30): called from the wake cycle.
    pub(crate) fn poll_voice_alerts(&mut self) {
        if self.voice.handle.is_none() {
            return;
        }
        if let Some(n) = self.voice.model.poll_alerts(now_ms()) {
            let _ = self
                .platform
                .notifier
                .notify_ext(&n.title, &n.body, Some("mumble"), true);
        }
    }

    /// When the voice side next needs the loop, as an instant.
    pub(crate) fn voice_deadline(&self) -> Option<std::time::Instant> {
        let ms = self.voice.next_alert_deadline_ms()?;
        let now = now_ms();
        Some(std::time::Instant::now() + std::time::Duration::from_millis(ms.saturating_sub(now)))
    }

    /// A voice server's certificate question is on screen.
    #[cfg_attr(not(feature = "webhost"), allow(dead_code))]
    pub(crate) fn voice_trust_open(&self) -> bool {
        !self.voice.trust.is_empty()
    }

    /// Opens the TOFU dialogs of voice servers and settles the ones that were answered.
    pub(crate) fn settle_voice_trust(&mut self) {
        let mut i = 0;
        while i < self.voice.trust.len() {
            if self.voice.trust[i].dialog.pending() {
                i += 1;
                continue;
            }
            let mut t = self.voice.trust.remove(i);
            let accepted = self
                .tls
                .trust
                .is_trusted(&t.dialog.prompt.host, &t.dialog.prompt.fingerprint);
            if let Some(r) = t.reply.take() {
                let _ = r.send(accepted);
            }
        }
    }

    /// Draws the voice server's TOFU dialogs.
    pub(crate) fn show_voice_trust(&mut self, ctx: &egui::Context) {
        for t in &mut self.voice.trust {
            if let Some(i) = t.dialog.show(ctx) {
                // The accept is written by the shell's own intent (`TrustAccepted`).
                for x in i {
                    if let pa_shell::Intent::TrustAccepted { host, fingerprint } = x {
                        self.tls.trust.accept(&host, &fingerprint);
                    }
                }
            }
        }
    }

    /// Keeps the device lists of the pickers current while one is on screen (the Mumble panel or
    /// the Audio popover). The engine only polls the list while a stream is open, so a picker
    /// asks it to watch, and takes the list from the engine every time it is drawn: the copy
    /// made when the voice service started was taken before the engine had listed anything, and
    /// left both selects of the Mumble panel showing an empty `—`.
    fn sync_device_pickers(&mut self) {
        let shown = self.voice.open || self.menus.open == pa_ui_menus::Popover::Audio;
        if !shown && !self.voice.watching_devices {
            return;
        }
        let Some(engine) = self.subsystems.engine() else {
            return;
        };
        if shown != self.voice.watching_devices {
            engine.watch_devices(shown);
            self.voice.watching_devices = shown;
        }
        if shown {
            self.voice.devices = engine.devices();
        }
    }

    /// The right dock: the Mumble panel. Returns what it asked for.
    pub(crate) fn show_voice_dock(&mut self, ctx: &egui::Context, dock: &mut Dock) -> Vec<Intent> {
        self.sync_device_pickers();
        if !self.voice.open {
            dock.right = None;
            return Vec::new();
        }
        dock.right = Some(
            self.voice
                .dock_prefs
                .width
                .unwrap_or(pa_kit::MUMBLE_DOCK.default_rem * pa_kit::tokens::REM),
        );
        let handle = self.voice.handle.clone();
        let settings = handle
            .as_ref()
            .map(MumbleHandle::settings)
            .unwrap_or_default();
        let live = handle.as_ref().and_then(MumbleHandle::state);
        let roster: Roster = handle
            .as_ref()
            .map(MumbleHandle::roster)
            .unwrap_or_default();
        let state = live.unwrap_or_else(|| self.voice.synthetic.clone());
        let devices = self.voice.devices.clone();
        let (inp, outp) = (
            self.voice.audio.mic_id.clone(),
            self.voice.audio.speaker_id.clone(),
        );
        let view = MumbleView {
            state: &state,
            roster: &roster,
            log: &self.voice.model.log,
            settings: &settings,
            user_volumes: &self.voice.model.user_volumes,
            muted: &self.voice.model.muted,
            devices: &devices,
            chosen_input: &inp,
            chosen_output: &outp,
            level: self.voice.level,
            keychain_available: self.platform.secrets.available(),
            password_stored: self.voice.password_stored,
            passphrase_stored: self.voice.passphrase_stored,
            suggestion: self.voice.suggestion.as_ref(),
            // The activity log's HH:MM is local, like the original's `toLocaleTimeString`.
            utc_offset_min: jiff::tz::TimeZone::system()
                .to_offset(jiff::Timestamp::now())
                .seconds()
                / 60,
        };
        let mut out = Vec::new();
        let panel = &mut self.voice.panel;
        // The window's own chrome (title, close chip, body padding) is the dock's, as it is
        // `mkPanel('Mumble', 'right')` and not the Mumble panel's in the original.
        let compact = dock.right_compact(ctx.content_rect().width());
        panel.compact = compact;
        let mut closed = false;
        // Its own side only: the left window is the Matrix host's, and drawing it from here (with
        // nothing in it) covered the Matrix window whenever both were open.
        dock.show_right(ctx, |ui| {
            closed = pa_kit::dock_panel(ui, "Mumble", compact, |ui| {
                out = MumblePanel::show(ui, &view, panel);
            });
        });
        if self.voice.dock_prefs.update_from(dock) {
            self.voice.dock_prefs.save(self.voice.prefs.as_ref());
        }
        if closed {
            self.voice_toggle_panel();
        }
        out
    }

    /// Executes what the panel (or the model) asked.
    pub(crate) fn run_voice_intents(&mut self, intents: Vec<Intent>) {
        for i in intents {
            self.voice.model.on_intent(&i, now());
            let h = self.voice.handle.clone();
            match i {
                Intent::Kit(k) => self.run_kit(k),
                Intent::Enable(on) => {
                    if on {
                        self.voice_start();
                    }
                    if let Some(h) = self.voice.handle.clone() {
                        h.set_enabled(on);
                    }
                }
                Intent::Mic(on) => {
                    if let Some(h) = h {
                        h.set_mic(on);
                    }
                }
                Intent::Deaf(on) => {
                    if let Some(h) = h {
                        h.set_deaf(on);
                    }
                }
                Intent::Join(ch) => {
                    if let Some(h) = h {
                        h.join(ch);
                    }
                }
                Intent::Listen(ch, on) => {
                    if let Some(h) = h {
                        h.listen(ch, on);
                    }
                }
                Intent::Register => {
                    if let Some(h) = h {
                        h.register_self();
                    }
                }
                Intent::UserVolume(n, v) => {
                    if let Some(h) = h {
                        h.set_user_volume(&n, v);
                    }
                }
                Intent::UserMute(n, m) => {
                    if let Some(h) = h {
                        h.set_user_muted(&n, m);
                    }
                }
                Intent::Master(v) => {
                    if let Some(h) = h {
                        h.set_master(v);
                    }
                }
                Intent::MicGain(v) => {
                    if let Some(h) = h {
                        h.set_mic_gain(v);
                    }
                }
                Intent::Threshold(v) => {
                    if let Some(h) = h {
                        h.set_mic_threshold(v);
                    }
                }
                Intent::NoiseFilter(on) => {
                    // The checkbox cannot be disabled from here (the panel draws it), so asking
                    // for a filter that cannot exist is answered the way the engine would answer
                    // it later: the note, and the box stays unticked (MUMBLE-31).
                    let available = !on || self.noise_filter_available();
                    if let Some(h) = h {
                        if available {
                            h.set_noise_filter(on);
                        } else {
                            h.report_noise_filter_error("the model is not in this build");
                        }
                    }
                }
                Intent::JoinAlerts(on) => {
                    if let Some(h) = h {
                        h.set_join_alerts(on);
                    }
                }
                Intent::Devices { input, output } => self.voice_devices(input, output),
                Intent::Save(patch) => {
                    // A save always reconnects (MUMBLE-57); the service sanitises, writes the
                    // file and reports a changed secret through `SecretsChanged`.
                    if self.voice_start() {
                        if let Some(h) = self.voice.handle.clone() {
                            h.save_settings(patch);
                            let s = h.settings();
                            self.apply_voice_hotkeys(&s);
                        }
                        self.voice.panel.settings_open = false;
                    }
                }
                Intent::PickIdentity => {
                    let p = self.platform.files.open(
                        "Choose a client certificate",
                        &[("PKCS#12", &["p12", "pfx"])],
                    );
                    self.voice
                        .panel
                        .set_identity_path(p.map(|p| p.display().to_string()));
                }
                Intent::Alert { title, message } => {
                    let m = pa_kit::dialogs::alert(&title, &message, pa_kit::dialogs::outcome());
                    self.modals.push(m);
                }
                Intent::WatchLevel(on) => {
                    if let Some(h) = h {
                        h.watch_level(on);
                    }
                    if !on {
                        self.voice.level = 0.0;
                    }
                }
                Intent::Audio(a) => self.voice_audio_changed(a),
                Intent::AudioTest(on) => {
                    self.voice.testing = on;
                    if on {
                        self.voice_start();
                    }
                    if let Some(h) = self.voice.handle.clone() {
                        h.watch_level(on);
                    }
                    if !on {
                        self.voice.level = 0.0;
                    }
                }
                Intent::ReportChannel(name) => self.report_voice_channel(&name),
            }
        }
    }

    /// The audio settings record changed: stored and applied (CONFERENCE-72).
    pub(crate) fn voice_audio_changed(&mut self, a: AudioSettings) {
        let old = std::mem::replace(&mut self.voice.audio, a.clone());
        a.save_changes(&old, self.voice.prefs.as_ref());
        if a.mic_id != old.mic_id || a.speaker_id != old.speaker_id {
            self.voice_devices(
                (a.mic_id != old.mic_id).then(|| a.mic_id.clone()),
                (a.speaker_id != old.speaker_id).then(|| a.speaker_id.clone()),
            );
        }
        if let Some(h) = self.voice.handle.clone() {
            h.set_master(a.master);
            h.set_mic_gain(a.mic_gain);
            h.set_mic_threshold(a.mic_threshold);
        }
    }

    fn voice_devices(&mut self, input: Option<String>, output: Option<String>) {
        let Some(engine) = self.subsystems.engine() else {
            return;
        };
        let id = |s: String| (!s.is_empty()).then_some(s);
        use pa_voice_ui::audio_key;
        if let Some(i) = input {
            self.voice.audio.mic_id.clone_from(&i);
            self.voice.prefs.set(audio_key::MIC, &i);
            if let Err(e) = engine.set_input(id(i)) {
                self.say_status(&format!("Microphone: {e}"));
            }
        }
        if let Some(o) = output {
            self.voice.audio.speaker_id.clone_from(&o);
            self.voice.prefs.set(audio_key::SPEAKER, &o);
            if let Err(e) = engine.set_output(id(o)) {
                self.say_status(&format!("Speaker: {e}"));
            }
        }
    }

    /// The `voiceChannel` the room is told (`''` = in none): sent now and after every join.
    fn report_voice_channel(&mut self, name: &str) {
        let intents = match &mut self.win {
            Some(r) => r
                .engine
                .presence
                .voice_channel(&mut r.engine.world.scene, name),
            None => return,
        };
        self.run_scene_intents(intents);
    }

    /// The audio settings a call starts with (`pa-zv-*`).
    #[cfg(feature = "conference")]
    pub(crate) fn voice_audio_for_call(&self) -> pa_conference::AudioSettings {
        let a = &self.voice.audio;
        pa_conference::AudioSettings {
            mic_id: a.mic_id.clone(),
            speaker_id: a.speaker_id.clone(),
            master: a.master,
            mic_gain: a.mic_gain,
            mic_threshold: a.mic_threshold,
        }
    }

    /// Mumble is suspended while a call runs and resumed after (CONFERENCE-09).
    #[cfg(feature = "conference")]
    pub(crate) fn voice_suspend(&mut self, on: bool) {
        if let Some(v) = self.voice.handle() {
            if on {
                v.suspend("call");
            } else {
                v.resume("call");
            }
        }
    }

    /// The Audio popover (`audio`): the shared device and level settings, under the top bar.
    pub(crate) fn show_audio_popover(&mut self, ctx: &egui::Context) -> Vec<Intent> {
        use pa_kit::tokens::REM;
        if self.menus.open != pa_ui_menus::Popover::Audio {
            return Vec::new();
        }
        let view = pa_voice_ui::AudioView {
            settings: self.voice.audio.clone(),
            devices: self.voice.devices.clone(),
            level: self.voice.level,
            call_live: self.call_live(),
            testing: self.voice.testing,
            test_failed: false,
        };
        let mut out = Vec::new();
        let mut closed = false;
        let width = 24.0 * REM;
        let area = egui::Area::new(egui::Id::unique("pa-pop-audio"))
            .order(egui::Order::Foreground)
            .constrain(true)
            .fixed_pos(egui::pos2(0.75 * REM + self.menus.bar.dock_l, 3.7 * REM))
            .show(ctx, |ui| {
                ui.set_width(width);
                closed = pa_kit::panel(ui, "Audio", true, |ui| {
                    out = pa_voice_ui::AudioSettingsPanel::show(ui, &view);
                });
            });
        self.menus.exempt.push(area.response.rect);
        if closed {
            self.menus.open = pa_ui_menus::Popover::None;
        }
        out
    }
}
