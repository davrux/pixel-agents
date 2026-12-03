//! The voice controller: `MumbleVoice.ts` without its DOM, and `service.ts` without its IPC.
//!
//! One task owns everything: the enable toggle and its persistence, the connection and its
//! reconnect backoff, suspension around meetings, the roster, permission discovery, the mic and
//! deafen coupling, the send path (capture, gate, Opus, terminator) and the receive path (decode,
//! ring, talking). A view sends commands through [`MumbleHandle`] and reads [`MumbleEvent`]s; it
//! never touches the socket. The session is independent of window visibility and of world
//! restarts: nothing here knows about either.
//!
//! Nothing wakes while nothing is happening: the 15 s ping lives in the session task, the mic
//! timers exist only while the mic runs, and the talking indicator sleeps until the next one is due
//! to go out.
//!
//! Ported from `native/crates/pa-mumble/src/service.rs`.

use crate::capture::{LEVEL_INTERVAL_MS, Outgoing, SendPath};
use crate::dial::{Dialer, Target};
use crate::model::{Channel, Roster, User};
use crate::playback::{PeerStats, Playback};
use crate::prefs::{PrefStore, VoicePrefs, clamp_mic_gain, clamp_vol, clamp01, key, save_user_volumes};
use crate::session::{self, PermissionsMsg, SessionEvent, SessionHandle, SessionOptions, Snapshot};
use crate::settings::{Settings, read_cert_file};
use crate::storage::{SecretStore, SettingsStore};
use crate::trust::TrustGate;
use pa_audio::{EngineHandle, MUMBLE_FRAME, MicTap, NoiseFilter};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, Interval};

/// Event stream of the service.
pub type EventRx<T> = UnboundedReceiver<T>;

/// First reconnect delay (`RECONNECT_MIN_MS`).
pub const RECONNECT_MIN: Duration = Duration::from_secs(1);
/// Longest reconnect delay (`RECONNECT_MAX_MS`).
pub const RECONNECT_MAX: Duration = Duration::from_secs(30);
/// How often the capture ring is drained while the mic runs.
const MIC_POLL: Duration = Duration::from_millis(20);
/// The hint that goes with a refused self-registration.
const REGISTER_HINT: &str = "ask a server admin to register your certificate";

/// What the voice controller reports about itself (`MumbleVoiceState`).
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceState {
    /// The enable toggle.
    pub enabled: bool,
    /// At least one suspend reason is active (a meeting): the toggle may still read on.
    pub suspended: bool,
    /// Synced with the server.
    pub connected: bool,
    /// A connection is being made.
    pub connecting: bool,
    /// Mic on.
    pub mic_on: bool,
    /// Deafened.
    pub deafened: bool,
    /// Input gain 0..20.
    pub mic_gain: f32,
    /// VAD threshold 0..1.
    pub mic_threshold: f32,
    /// Master volume 0..2 (the effective one is 0 while deafened).
    pub master: f32,
    /// The channel we are in; 0 before the sync. It is NOT reset by a close, as in the original.
    pub channel: u32,
    /// That channel's name, `""` while the tree has not arrived. This is what goes to the world as
    /// `voiceChannel`: the id alone means nothing outside this client.
    pub channel_name: String,
    /// The server reports a registered account for us.
    pub registered: bool,
    /// Join/leave alerts (a preference the view acts on).
    pub join_alerts: bool,
    /// The neural noise filter is wanted.
    pub noise_filter: bool,
    /// The configured host.
    pub host: String,
    /// The last failure, shown while not connected.
    pub error: Option<String>,
    /// A refusal or advice, shown under the panel until the next ear, register or filter action.
    pub notice: Option<String>,
    /// Advice that goes with the notice.
    pub notice_hint: Option<String>,
    /// A refusal that waiting cannot cure (see [`reject_is_final`]) stopped the automatic
    /// reconnects while the toggle still reads on. Saving the settings, switching voice off and on,
    /// or ending a suspend tries again. The original retried every 30 s forever (DEV-MUMBLE-10).
    pub gave_up: bool,
}

/// Whether a `Reject` of this type is one that reconnecting cannot change. The numbers are Murmur's
/// `RejectType`: 1 wrong version, 2 invalid user name, 3 wrong user password, 4 wrong server
/// password, 7 certificate required. Left out on purpose because waiting does cure them: 5 (the
/// name is in use: often our own ghost session until the server times it out), 6 (server full),
/// 8 (the authenticator failed: it may simply have been unreachable), and 0 and anything unknown,
/// which is where a ban arrives.
pub fn reject_is_final(ty: u32) -> bool {
    matches!(ty, 1..=4 | 7)
}

/// What the service tells a view.
#[derive(Debug, Clone, PartialEq)]
pub enum MumbleEvent {
    /// After every state change (the tray mirrors this).
    State(VoiceState),
    /// The tree: on every roster change and whenever the talking set changes.
    Roster(Roster),
    /// A user changed. Sent BEFORE the roster that includes it, so a view that keeps the previous
    /// roster can name the channels as they were at that moment (the activity log does).
    UserChanged {
        /// What was known, `None` for an arrival.
        before: Option<User>,
        /// What is known now.
        after: User,
    },
    /// A known user left (sent before the roster without them).
    UserRemoved(User),
    /// A text message: decoded and forwarded, never shown (MUMBLE-25).
    Text {
        /// Sender.
        actor: u32,
        /// Text.
        message: String,
    },
    /// Our channel's name changed (`""` when not connected): what to report as `voiceChannel`.
    OwnChannel(String),
    /// The input level 0..1 (only while [`MumbleHandle::watch_level`] is on).
    MicLevel(f32),
    /// Per-speaker jitter statistics (only with `pa-mb-audiodebug`), once a second while anyone is heard.
    PeerStats(Vec<(u32, PeerStats)>),
    /// A refused certificate: voice is switched off and will not retry.
    Fatal(String),
    /// The server password or the certificate passphrase was changed by a settings save. They are
    /// never written to `mumble.json`: whoever owns the platform's secret store must write these
    /// there, or they are gone at the next start. Sent once per save that changed either, before
    /// the reconnect that save causes.
    SecretsChanged(crate::settings::Secrets),
}

/// What the controller needs from its surroundings.
pub struct MumbleEnv {
    /// The runtime the controller and the sessions run on.
    pub rt: tokio::runtime::Handle,
    /// The trust store and the question to the user.
    pub trust: TrustGate,
    /// Where `pa-mb-*` live.
    pub prefs: Arc<dyn PrefStore>,
    /// How sockets are opened ([`crate::dial::TlsDialer`] outside tests).
    pub dialer: Arc<dyn Dialer>,
    /// `Version.os`: `linux`, `darwin` or `win32`.
    pub os: String,
    /// `Version.os_version`: free text, the app's version.
    pub os_version: String,
    /// Where a saved settings file goes (`mumble.json`); `None` keeps them in memory only.
    /// (`native/` took a path here; [`crate::storage::FileSettingsStore`] is that behaviour.)
    pub settings_store: Option<Arc<dyn SettingsStore>>,
    /// Where the server password and passphrase are written on a settings save; `None` leaves
    /// that to whoever handles [`MumbleEvent::SecretsChanged`] (the native client's way).
    pub secret_store: Option<Arc<dyn SecretStore>>,
}

impl MumbleEnv {
    /// An environment with the production defaults: the real TLS dialer, this platform's
    /// `Version.os`, preferences, settings and secrets in memory only. Replace the fields that the
    /// embedding client persists.
    pub fn new(rt: tokio::runtime::Handle, trust: TrustGate, os_version: &str) -> Self {
        Self {
            rt,
            trust,
            prefs: Arc::new(crate::prefs::MemoryPrefs::new()),
            dialer: Arc::new(crate::dial::TlsDialer),
            os: platform_os().to_owned(),
            os_version: os_version.to_owned(),
            settings_store: None,
            secret_store: None,
        }
    }
}

/// The service.
pub struct MumbleService;

impl MumbleService {
    /// Starts the controller. It connects at once if the enable toggle says so (its stored value
    /// once it was ever touched, else "connect on start") and a host is configured.
    pub fn start(settings: Settings, audio: &EngineHandle, env: MumbleEnv) -> (MumbleHandle, EventRx<MumbleEvent>) {
        let (cmd_tx, cmd_rx) = unbounded_channel();
        let (ev_tx, ev_rx) = unbounded_channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(None),
            roster: Mutex::new(Roster::default()),
            settings: Mutex::new(settings.clone()),
        });
        let prefs = VoicePrefs::load(env.prefs.as_ref());
        let mut ctl = Controller::new(settings, prefs, audio.clone(), env, ev_tx, shared.clone());
        let rt = ctl.env.rt.clone();
        rt.spawn(async move {
            ctl.auto_start();
            ctl.run(cmd_rx).await;
        });
        (MumbleHandle { tx: cmd_tx, shared }, ev_rx)
    }
}

struct Shared {
    state: Mutex<Option<VoiceState>>,
    roster: Mutex<Roster>,
    settings: Mutex<Settings>,
}

enum Cmd {
    SetEnabled(bool),
    Suspend(String),
    Resume(String),
    Reconnect(Settings),
    Save(serde_json::Value),
    SetMic(bool),
    SetDeaf(bool),
    ToggleMic,
    ToggleDeaf,
    Join(u32),
    Listen(u32, bool),
    Register,
    SetMaster(f32),
    SetMicGain(f32),
    SetThreshold(f32),
    SetNoiseFilter(bool),
    SetJoinAlerts(bool),
    UserVolume(String, f32),
    UserMuted(String, bool),
    ClearNotice,
    SendText(String),
    MicError(String),
    NoiseFilterError(String),
    WatchLevel(bool),
    Refresh,
    Shutdown(std::sync::mpsc::Sender<()>),
}

/// `Version.os` as Node's `process.platform` names it (`linux`, `darwin`, `win32`).
pub fn platform_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// Control handle. Every method is non-blocking and callable from any thread.
#[derive(Clone)]
pub struct MumbleHandle {
    tx: UnboundedSender<Cmd>,
    shared: Arc<Shared>,
}

impl MumbleHandle {
    fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    /// The enable toggle (`join()` / `leave()`): on connects, off disconnects and stops retrying.
    pub fn set_enabled(&self, on: bool) {
        self.send(Cmd::SetEnabled(on));
    }

    /// Mic on or off. Turning it on while deafened also un-deafens (a deafened session that
    /// transmits is a state the server refuses). The panel's buttons use this.
    pub fn set_mic(&self, on: bool) {
        self.send(Cmd::SetMic(on));
    }

    /// Deafen on or off. Deafening turns the mic off and remembers whether it was on; un-deafening
    /// gives that back.
    pub fn set_deaf(&self, on: bool) {
        self.send(Cmd::SetDeaf(on));
    }

    /// The mic toggle asked for from outside the panel (a hotkey, the tray): ignored unless
    /// connected, like the panel's own buttons.
    pub fn toggle_mic(&self) {
        self.send(Cmd::ToggleMic);
    }

    /// The deafen toggle asked for from outside the panel: ignored unless connected.
    pub fn toggle_deaf(&self) {
        self.send(Cmd::ToggleDeaf);
    }

    /// Moves to a channel.
    pub fn join(&self, channel: u32) {
        self.send(Cmd::Join(channel));
    }

    /// Places (`true`) or takes back an ear. Placing is a no-op where the Listen permission is not
    /// known to be granted, so a stale view cannot ask for what the server would refuse.
    pub fn listen(&self, channel: u32, on: bool) {
        self.send(Cmd::Listen(channel, on));
    }

    /// Asks the server to register us (the notice gets the hint if it refuses).
    pub fn register_self(&self) {
        self.send(Cmd::Register);
    }

    /// Fully disconnects around a meeting (a real leave on the server). Reasons nest: the first
    /// disconnects, the last `resume` reconnects if voice is still enabled.
    pub fn suspend(&self, reason: &str) {
        self.send(Cmd::Suspend(reason.to_owned()));
    }

    /// Ends one suspend reason.
    pub fn resume(&self, reason: &str) {
        self.send(Cmd::Resume(reason.to_owned()));
    }

    /// Applies new settings: while enabled a full disconnect and connect (a leave and rejoin
    /// everyone on the server sees), while off only a refresh.
    pub fn reconnect(&self, settings: Settings) {
        self.send(Cmd::Reconnect(settings));
    }

    /// *Save* in the settings view: merges `patch` over the current settings (`Settings::patched`),
    /// writes `mumble.json`, takes a `password` or `passphrase` string from the patch (`""` clears)
    /// and then ALWAYS reconnects, even when only a hotkey changed.
    pub fn save_settings(&self, patch: serde_json::Value) {
        self.send(Cmd::Save(patch));
    }

    /// Master volume, 0..2.
    pub fn set_master(&self, v: f32) {
        self.send(Cmd::SetMaster(v));
    }

    /// Input gain, 0..20.
    pub fn set_mic_gain(&self, v: f32) {
        self.send(Cmd::SetMicGain(v));
    }

    /// Voice-activity threshold, 0..1 (0 = always transmit).
    pub fn set_mic_threshold(&self, v: f32) {
        self.send(Cmd::SetThreshold(v));
    }

    /// Wants the neural noise filter.
    pub fn set_noise_filter(&self, on: bool) {
        self.send(Cmd::SetNoiseFilter(on));
    }

    /// Join/leave alerts preference (stored; the view acts on it).
    pub fn set_join_alerts(&self, on: bool) {
        self.send(Cmd::SetJoinAlerts(on));
    }

    /// A local volume for everyone called `name` (0..2, persisted; keyed by display name).
    pub fn set_user_volume(&self, name: &str, v: f32) {
        self.send(Cmd::UserVolume(name.to_owned(), v));
    }

    /// A local mute for everyone called `name` (not persisted).
    pub fn set_user_muted(&self, name: &str, muted: bool) {
        self.send(Cmd::UserMuted(name.to_owned(), muted));
    }

    /// Drops the refusal note and its hint.
    pub fn clear_notice(&self) {
        self.send(Cmd::ClearNotice);
    }

    /// A text message to our channel (500 characters, trimmed). No view calls it today.
    pub fn send_text(&self, message: &str) {
        self.send(Cmd::SendText(message.to_owned()));
    }

    /// The audio engine could not open the microphone: shown as `mic unavailable: <reason>`.
    pub fn report_mic_error(&self, reason: &str) {
        self.send(Cmd::MicError(reason.to_owned()));
    }

    /// The neural filter could not run: shown as `Noise filter unavailable: <reason>`; the mic keeps
    /// working without it for this session and the stored wish is left alone.
    pub fn report_noise_filter_error(&self, reason: &str) {
        self.send(Cmd::NoiseFilterError(reason.to_owned()));
    }

    /// Emits [`MumbleEvent::MicLevel`] every 50 ms while the mic runs (a panel is open).
    pub fn watch_level(&self, on: bool) {
        self.send(Cmd::WatchLevel(on));
    }

    /// Publishes the state and the roster again: what a view that is built after the connection
    /// was made (the session does not depend on any view) is replayed, the way the original replayed
    /// a roster to a page that came back.
    pub fn refresh(&self) {
        self.send(Cmd::Refresh);
    }

    /// The last state, `None` until the controller has emitted one.
    pub fn state(&self) -> Option<VoiceState> {
        self.shared.state.lock().ok().and_then(|s| s.clone())
    }

    /// The last roster published.
    pub fn roster(&self) -> Roster {
        self.shared.roster.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// The settings in force, without the secrets.
    pub fn settings(&self) -> Settings {
        let mut s = self.shared.settings.lock().map(|s| s.clone()).unwrap_or_default();
        s.secrets = crate::settings::Secrets::default();
        s
    }

    /// Ends the session cleanly (a real leave on the server) and stops the controller, waiting up to
    /// `wait` for it. Call it on quit; dropping the handle alone also stops the controller, but
    /// without waiting.
    pub fn shutdown(&self, wait: Duration) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.send(Cmd::Shutdown(tx));
        let _ = rx.recv_timeout(wait);
    }
}

/// The commands of [`MumbleHandle`] as data, for a client that routes UI actions as messages (a
/// Bevy `Event`/`Message`) instead of calling methods. [`MumbleHandle::command`] applies one; each
/// variant does exactly what the method of the same name does.
#[derive(Debug, Clone, PartialEq)]
pub enum MumbleCommand {
    /// [`MumbleHandle::set_enabled`].
    SetEnabled(bool),
    /// [`MumbleHandle::set_mic`].
    SetMic(bool),
    /// [`MumbleHandle::set_deaf`].
    SetDeaf(bool),
    /// [`MumbleHandle::toggle_mic`].
    ToggleMic,
    /// [`MumbleHandle::toggle_deaf`].
    ToggleDeaf,
    /// [`MumbleHandle::join`].
    Join(u32),
    /// [`MumbleHandle::listen`].
    Listen(u32, bool),
    /// [`MumbleHandle::register_self`].
    RegisterSelf,
    /// [`MumbleHandle::suspend`].
    Suspend(String),
    /// [`MumbleHandle::resume`].
    Resume(String),
    /// [`MumbleHandle::reconnect`].
    Reconnect(Box<Settings>),
    /// [`MumbleHandle::save_settings`].
    SaveSettings(serde_json::Value),
    /// [`MumbleHandle::set_master`].
    SetMaster(f32),
    /// [`MumbleHandle::set_mic_gain`].
    SetMicGain(f32),
    /// [`MumbleHandle::set_mic_threshold`].
    SetMicThreshold(f32),
    /// [`MumbleHandle::set_noise_filter`].
    SetNoiseFilter(bool),
    /// [`MumbleHandle::set_join_alerts`].
    SetJoinAlerts(bool),
    /// [`MumbleHandle::set_user_volume`].
    SetUserVolume(String, f32),
    /// [`MumbleHandle::set_user_muted`].
    SetUserMuted(String, bool),
    /// [`MumbleHandle::clear_notice`].
    ClearNotice,
    /// [`MumbleHandle::send_text`].
    SendText(String),
    /// [`MumbleHandle::report_mic_error`].
    ReportMicError(String),
    /// [`MumbleHandle::report_noise_filter_error`].
    ReportNoiseFilterError(String),
    /// [`MumbleHandle::watch_level`].
    WatchLevel(bool),
    /// [`MumbleHandle::refresh`].
    Refresh,
}

impl MumbleHandle {
    /// Applies a [`MumbleCommand`]. Non-blocking.
    pub fn command(&self, cmd: MumbleCommand) {
        self.send(match cmd {
            MumbleCommand::SetEnabled(on) => Cmd::SetEnabled(on),
            MumbleCommand::SetMic(on) => Cmd::SetMic(on),
            MumbleCommand::SetDeaf(on) => Cmd::SetDeaf(on),
            MumbleCommand::ToggleMic => Cmd::ToggleMic,
            MumbleCommand::ToggleDeaf => Cmd::ToggleDeaf,
            MumbleCommand::Join(c) => Cmd::Join(c),
            MumbleCommand::Listen(c, on) => Cmd::Listen(c, on),
            MumbleCommand::RegisterSelf => Cmd::Register,
            MumbleCommand::Suspend(r) => Cmd::Suspend(r),
            MumbleCommand::Resume(r) => Cmd::Resume(r),
            MumbleCommand::Reconnect(s) => Cmd::Reconnect(*s),
            MumbleCommand::SaveSettings(p) => Cmd::Save(p),
            MumbleCommand::SetMaster(v) => Cmd::SetMaster(v),
            MumbleCommand::SetMicGain(v) => Cmd::SetMicGain(v),
            MumbleCommand::SetMicThreshold(v) => Cmd::SetThreshold(v),
            MumbleCommand::SetNoiseFilter(on) => Cmd::SetNoiseFilter(on),
            MumbleCommand::SetJoinAlerts(on) => Cmd::SetJoinAlerts(on),
            MumbleCommand::SetUserVolume(n, v) => Cmd::UserVolume(n, v),
            MumbleCommand::SetUserMuted(n, m) => Cmd::UserMuted(n, m),
            MumbleCommand::ClearNotice => Cmd::ClearNotice,
            MumbleCommand::SendText(t) => Cmd::SendText(t),
            MumbleCommand::ReportMicError(r) => Cmd::MicError(r),
            MumbleCommand::ReportNoiseFilterError(r) => Cmd::NoiseFilterError(r),
            MumbleCommand::WatchLevel(on) => Cmd::WatchLevel(on),
            MumbleCommand::Refresh => Cmd::Refresh,
        });
    }
}

struct Mic {
    tap: MicTap,
    path: SendPath,
}

struct Controller {
    env: MumbleEnv,
    audio: EngineHandle,
    ev: UnboundedSender<MumbleEvent>,
    shared: Arc<Shared>,
    t0: Instant,

    settings: Settings,
    prefs: VoicePrefs,
    enabled: bool,
    suspend_reasons: BTreeSet<String>,
    connecting: bool,
    connected: bool,
    error: Option<String>,
    notice: Option<String>,
    notice_hint: Option<String>,
    /// A self-registration was asked for and the server has not answered yet: the next refusal is
    /// its answer and gets the hint, a later unrelated one does not.
    register_pending: bool,
    /// The `Reject` type of the failure being reported (the event precedes its `Error`).
    reject_ty: Option<u32>,
    /// A refusal that cannot heal ended the retries ([`VoiceState::gave_up`]).
    gave_up: bool,
    registered: bool,
    my_session: u32,
    my_channel: u32,
    welcome: Option<String>,
    channels: Vec<Channel>,
    users: Vec<User>,
    channel_perms: BTreeMap<u32, u32>,
    perms_asked: HashSet<u32>,
    user_muted: HashSet<String>,
    reconnect_delay: Duration,
    reconnect_at: Option<Instant>,
    reported_channel: String,

    session: Option<SessionHandle>,
    session_rx: Option<UnboundedReceiver<SessionEvent>>,
    playback: Option<Playback>,
    mic: Option<Mic>,
    /// Drains the capture ring; exists only while the mic runs.
    mic_poll: Option<Interval>,
    /// The 50 ms meter and gate tick; exists only while the mic runs.
    mic_gate: Option<Interval>,
    watch_level: bool,
    last_talking: BTreeSet<u32>,
    talk_deadline: Option<Instant>,
    stats: Option<Interval>,
    quit: Option<std::sync::mpsc::Sender<()>>,
}

async fn recv_session(rx: &mut Option<UnboundedReceiver<SessionEvent>>) -> Option<SessionEvent> {
    match rx {
        Some(r) => r.recv().await,
        None => std::future::pending().await,
    }
}

async fn at(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

async fn tick(i: Option<&mut Interval>) {
    match i {
        Some(i) => {
            i.tick().await;
        }
        None => std::future::pending().await,
    }
}

fn interval(period: Duration) -> Interval {
    let mut i = tokio::time::interval_at(Instant::now() + period, period);
    i.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    i
}

impl Controller {
    fn new(
        settings: Settings,
        prefs: VoicePrefs,
        audio: EngineHandle,
        env: MumbleEnv,
        ev: UnboundedSender<MumbleEvent>,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            env,
            audio,
            ev,
            shared,
            t0: Instant::now(),
            settings,
            prefs,
            enabled: false,
            suspend_reasons: BTreeSet::new(),
            connecting: false,
            connected: false,
            error: None,
            notice: None,
            notice_hint: None,
            register_pending: false,
            reject_ty: None,
            gave_up: false,
            registered: false,
            my_session: 0,
            my_channel: 0,
            welcome: None,
            channels: Vec::new(),
            users: Vec::new(),
            channel_perms: BTreeMap::new(),
            perms_asked: HashSet::new(),
            user_muted: HashSet::new(),
            reconnect_delay: RECONNECT_MIN,
            reconnect_at: None,
            reported_channel: String::new(),
            session: None,
            session_rx: None,
            playback: None,
            mic: None,
            mic_poll: None,
            mic_gate: None,
            watch_level: false,
            last_talking: BTreeSet::new(),
            talk_deadline: None,
            stats: None,
            quit: None,
        }
    }

    fn now_ms(&self) -> f64 {
        self.t0.elapsed().as_secs_f64() * 1000.0
    }

    fn at_ms(&self, ms: f64) -> Instant {
        self.t0 + Duration::from_secs_f64((ms / 1000.0).max(0.0))
    }

    // ---- the loop -----------------------------------------------------------------------------

    async fn run(&mut self, mut cmd_rx: UnboundedReceiver<Cmd>) {
        loop {
            tokio::select! {
                cmd = cmd_rx.recv() => match cmd {
                    Some(Cmd::Shutdown(done)) => {
                        self.quit = Some(done);
                        break;
                    }
                    Some(c) => self.on_cmd(c),
                    None => break,
                },
                ev = recv_session(&mut self.session_rx) => match ev {
                    Some(e) => self.on_session_event(e),
                    // The session task ended without a Close (its handle was dropped): treat as closed.
                    None => {
                        self.session_rx = None;
                        if self.session.take().is_some() {
                            self.on_closed();
                        }
                    }
                },
                () = at(self.reconnect_at) => {
                    self.reconnect_at = None;
                    self.connect();
                }
                () = at(self.talk_deadline) => {
                    self.talk_deadline = None;
                    self.refresh_talking();
                }
                () = tick(self.mic_poll.as_mut()) => self.poll_mic(),
                () = tick(self.mic_gate.as_mut()) => self.gate_tick(),
                () = tick(self.stats.as_mut()) => self.emit_stats(),
            }
        }
        self.shutdown().await;
    }

    async fn shutdown(&mut self) {
        // A clean leave: stop the mic (its terminator goes first), then close the socket and give
        // it its grace second to say goodbye.
        self.stop_mic();
        let closing = self.session.take();
        if let Some(s) = &closing {
            s.close();
        }
        self.session_rx = None;
        self.playback = None;
        if let Some(done) = self.quit.take() {
            // Done means the socket is shut, not that the close was asked for: the session ends
            // its TLS stream (close_notify, then FIN) and only then stops being live, at most
            // `CLOSE_GRACE` after the request. Signalling earlier let a caller that drops the
            // runtime right after `shutdown` cut that off. The bound is the grace plus a margin,
            // so a wedged socket cannot hold a quit.
            if let Some(h) = &closing {
                let limit = Instant::now() + crate::session::CLOSE_GRACE + Duration::from_millis(250);
                while h.live() && Instant::now() < limit {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
            let _ = done.send(());
        }
    }

    // ---- state ----------------------------------------------------------------------------------

    fn suspended(&self) -> bool {
        !self.suspend_reasons.is_empty()
    }

    fn channel_name(&self) -> String {
        self.channels
            .iter()
            .find(|c| c.id == self.my_channel)
            .map(|c| c.name.clone())
            .unwrap_or_default()
    }

    fn state(&self) -> VoiceState {
        VoiceState {
            enabled: self.enabled,
            suspended: self.suspended(),
            connected: self.connected,
            connecting: self.connecting,
            mic_on: self.prefs.mic_on,
            deafened: self.prefs.deafened,
            mic_gain: self.prefs.mic_gain,
            mic_threshold: self.prefs.mic_threshold,
            master: self.prefs.master,
            channel: self.my_channel,
            channel_name: self.channel_name(),
            registered: self.registered,
            join_alerts: self.prefs.join_alerts,
            noise_filter: self.prefs.noise_filter,
            host: self.settings.host.clone(),
            error: self.error.clone(),
            notice: self.notice.clone(),
            notice_hint: self.notice_hint.clone(),
            gave_up: self.gave_up,
        }
    }

    fn emit(&self, e: MumbleEvent) {
        let _ = self.ev.send(e);
    }

    fn emit_state(&mut self) {
        let s = self.state();
        if let Ok(mut g) = self.shared.state.lock() {
            *g = Some(s.clone());
        }
        // `connected ? channelName : ''`, reported when it changes: a rename of our own channel
        // counts too, and so does the empty name on disconnect.
        let reported = if self.connected {
            s.channel_name.clone()
        } else {
            String::new()
        };
        self.emit(MumbleEvent::State(s));
        if reported != self.reported_channel {
            self.reported_channel.clone_from(&reported);
            self.emit(MumbleEvent::OwnChannel(reported));
        }
    }

    fn talking_now(&self) -> BTreeSet<u32> {
        let mut set = self
            .playback
            .as_ref()
            .map(|p| p.talking(self.now_ms()))
            .unwrap_or_default();
        if self.prefs.mic_on && self.mic.as_ref().is_some_and(|m| m.path.gate().is_open()) {
            set.insert(self.my_session);
        }
        set
    }

    fn roster(&self) -> Roster {
        Roster {
            channels: self.channels.clone(),
            users: self.users.clone(),
            talking: self.talking_now(),
            me: self.my_session,
            welcome: self.welcome.clone(),
            permissions: self.channel_perms.clone(),
        }
    }

    /// The tree changed: publish it, and ask about every channel not yet asked about (the tree is
    /// where the questions came from in the original: every channel walked from a root, once per
    /// session and again after a flush).
    fn emit_tree(&mut self) {
        let roster = self.roster();
        self.last_talking.clone_from(&roster.talking);
        if self.connected {
            for (c, _) in roster.walk() {
                if self.perms_asked.insert(c.id)
                    && let Some(s) = &self.session
                {
                    s.query_permissions(c.id);
                }
            }
        }
        if let Ok(mut g) = self.shared.roster.lock() {
            *g = roster.clone();
        }
        self.emit(MumbleEvent::Roster(roster));
        self.schedule_talk_tick();
    }

    /// The talking set may have changed: publish only if it did.
    fn refresh_talking(&mut self) {
        if self.talking_now() != self.last_talking {
            self.emit_tree();
        } else {
            self.schedule_talk_tick();
        }
    }

    fn schedule_talk_tick(&mut self) {
        let now = self.now_ms();
        self.talk_deadline = self
            .playback
            .as_ref()
            .and_then(|p| p.next_expiry(now))
            .map(|t| self.at_ms(t));
    }

    fn clear_permissions(&mut self) {
        self.channel_perms.clear();
        self.perms_asked.clear();
    }

    fn clear_notice(&mut self) {
        self.register_pending = false;
        if self.notice.is_none() && self.notice_hint.is_none() {
            return;
        }
        self.notice = None;
        self.notice_hint = None;
        self.emit_state();
    }

    // ---- connection -----------------------------------------------------------------------------

    /// `autoStart`: the toggle wins once the user has touched it, before that "connect on start"
    /// decides; and nothing connects without a host (the toggle then reads off, the stored `1`
    /// untouched).
    fn auto_start(&mut self) {
        self.apply_audio_prefs();
        let wanted = self.prefs.enabled.unwrap_or(self.settings.auto_connect);
        if wanted && !self.settings.host.is_empty() {
            self.enabled = true;
            self.connect();
        } else {
            self.emit_state();
        }
    }

    fn apply_audio_prefs(&self) {
        let mixer = self.audio.mixer();
        mixer.set_master(self.prefs.master);
        mixer.set_deaf(self.prefs.deafened);
        let chain = self.audio.capture();
        chain.set_gain(self.prefs.mic_gain);
        chain.set_noise_filter(if self.prefs.noise_filter {
            NoiseFilter::DeepFilter
        } else {
            NoiseFilter::Standard
        });
    }

    fn connect(&mut self) {
        if !self.enabled || self.suspended() || self.connecting || self.connected || self.session.is_some() {
            return;
        }
        self.connecting = true;
        self.error = None;
        self.gave_up = false;
        self.reject_ty = None;
        self.emit_state();
        if self.settings.host.is_empty() {
            // Keeps retrying with backoff for as long as it stays enabled.
            self.connecting = false;
            self.error = Some("no server configured".to_owned());
            self.emit_state();
            self.schedule_reconnect();
            return;
        }
        let pfx = read_cert_file(self.settings.cert_path.as_deref());
        if self.settings.cert_path.is_some() && pfx.is_none() {
            // The original posted this as a status error that the very next `connecting` cleared,
            // so nobody ever saw it (DEV-MUMBLE-3): it is a notice here.
            tracing::warn!("[mumble] certificate file could not be read; connecting as a guest");
            self.notice = Some("certificate file could not be read — connecting as a guest".to_owned());
            self.notice_hint = None;
            self.emit_state();
        }
        let has_pfx = pfx.is_some();
        let opts = SessionOptions {
            target: Target {
                host: self.settings.host.clone(),
                port: self.settings.port,
                pfx,
                passphrase: has_pfx
                    .then(|| self.settings.secrets.passphrase.clone())
                    .filter(|p| !p.is_empty()),
            },
            username: self.settings.connect_name().to_owned(),
            password: self.settings.secrets.password.clone(),
            tokens: Vec::new(),
            channel: Some(self.settings.channel.clone()).filter(|c| !c.is_empty()),
            release: "pixel-agents".to_owned(),
            os: self.env.os.clone(),
            os_version: self.env.os_version.clone(),
        };
        let verifier = self.env.trust.verifier(&self.settings.host);
        let (handle, rx) = session::spawn(&self.env.rt, opts, self.env.dialer.clone(), verifier);
        self.session = Some(handle);
        self.session_rx = Some(rx);
        self.on_status_connecting();
    }

    fn on_status_connecting(&mut self) {
        self.connecting = true;
        self.error = None;
        self.emit_state();
    }

    /// `disconnect()`: unsubscribe first (so the resulting close is not seen), end the session,
    /// tear down the audio and forget the server.
    fn disconnect(&mut self) {
        self.session_rx = None;
        if let Some(s) = self.session.take() {
            s.close();
        }
        self.teardown_audio();
        self.connected = false;
        self.connecting = false;
        self.my_session = 0;
        self.my_channel = 0;
        self.registered = false;
        self.register_pending = false;
        self.channels.clear();
        self.users.clear();
        self.clear_permissions();
        self.emit_state();
        self.emit_tree();
    }

    fn teardown_audio(&mut self) {
        self.stop_mic();
        self.playback = None;
        self.talk_deadline = None;
        self.stats = None;
    }

    fn schedule_reconnect(&mut self) {
        if !self.enabled || self.suspended() || self.reconnect_at.is_some() {
            return;
        }
        let delay = self.reconnect_delay;
        self.reconnect_delay = (self.reconnect_delay * 2).min(RECONNECT_MAX);
        self.reconnect_at = Some(Instant::now() + delay);
    }

    fn cancel_reconnect(&mut self) {
        self.reconnect_at = None;
        self.reconnect_delay = RECONNECT_MIN;
    }

    fn set_enabled(&mut self, on: bool) {
        if on {
            if self.enabled {
                return;
            }
            self.enabled = true;
            self.prefs_set(key::ENABLED, "1");
            self.connect();
        } else {
            self.enabled = false;
            self.gave_up = false;
            self.prefs_set(key::ENABLED, "0");
            self.cancel_reconnect();
            self.disconnect();
        }
    }

    fn prefs_set(&self, k: &str, v: &str) {
        self.env.prefs.set(k, v);
    }

    // ---- session events -------------------------------------------------------------------------

    fn on_session_event(&mut self, e: SessionEvent) {
        match e {
            SessionEvent::Sync(snap) => {
                self.on_sync(snap);
                // `status connected` changes no field but ends with a state emit.
                self.emit_state();
            }
            SessionEvent::Channel(c) => {
                match self.channels.iter().position(|x| x.id == c.id) {
                    Some(i) => self.channels[i] = c.clone(),
                    None => self.channels.push(c.clone()),
                }
                // A rename of OUR channel changes the name that is part of the state.
                if c.id == self.my_channel {
                    self.emit_state();
                }
                self.emit_tree();
            }
            SessionEvent::ChannelRemove(id) => {
                self.channels.retain(|c| c.id != id);
                self.emit_tree();
            }
            SessionEvent::User(u) => self.on_user(u),
            SessionEvent::UserRemove(session) => {
                let gone = self
                    .users
                    .iter()
                    .position(|u| u.session == session)
                    .map(|i| self.users.remove(i));
                if let Some(p) = &mut self.playback {
                    p.drop_peer(session);
                }
                if let Some(u) = gone {
                    self.emit(MumbleEvent::UserRemoved(u));
                }
                self.emit_tree();
            }
            SessionEvent::Text { actor, message } => self.emit(MumbleEvent::Text { actor, message }),
            SessionEvent::Permission(reason) => {
                // The hint belongs to the refusal that answers the register request, and to no
                // other: the original left it set until the next ear, so a later unrelated refusal
                // (a channel we may not enter) came with "ask a server admin to register your
                // certificate" attached (DEV-MUMBLE-11).
                self.notice_hint = std::mem::take(&mut self.register_pending).then(|| REGISTER_HINT.to_owned());
                self.notice = Some(reason);
                self.emit_state();
            }
            SessionEvent::Rejected(ty) => self.reject_ty = Some(ty),
            SessionEvent::Permissions(m) => self.on_permissions(&m),
            SessionEvent::Audio(a) => self.on_audio(&a),
            SessionEvent::Error(text) => self.on_error(text),
            SessionEvent::Close => self.on_closed(),
        }
    }

    fn on_sync(&mut self, snap: Snapshot) {
        self.connecting = false;
        self.connected = true;
        self.error = None;
        self.reconnect_delay = RECONNECT_MIN;
        self.my_session = snap.session;
        self.welcome = snap.welcome;
        // ACLs are per server and per account: nothing learned before this sync can be trusted
        // after it.
        self.clear_permissions();
        if let Some((channel, perms)) = snap.landing_permissions {
            // The ServerSync already answered for the channel we landed in; it need not be asked.
            self.channel_perms.insert(channel, perms);
            self.perms_asked.insert(channel);
        }
        self.channels = snap.channels;
        self.users = snap.users;
        let me = self.users.iter().find(|u| u.session == snap.session);
        self.my_channel = me.map_or(0, |u| u.channel);
        self.registered = me.is_some_and(User::registered);
        self.playback = Some(Playback::new(self.audio.mixer()));
        self.apply_audio_prefs();
        if self.prefs.audio_debug {
            self.stats = Some(interval(Duration::from_secs(1)));
        }
        if self.prefs.mic_on {
            self.start_mic();
        }
        self.push_self_state();
        self.emit_state();
        self.emit_tree();
    }

    fn on_user(&mut self, u: User) {
        let before = self.users.iter().find(|x| x.session == u.session).cloned();
        match self.users.iter().position(|x| x.session == u.session) {
            Some(i) => self.users[i] = u.clone(),
            None => self.users.push(u.clone()),
        }
        self.emit(MumbleEvent::UserChanged {
            before: before.clone(),
            after: u.clone(),
        });
        if u.session == self.my_session {
            let moved = self.my_channel != u.channel;
            self.my_channel = u.channel;
            self.registered = u.registered();
            if self.registered {
                self.register_pending = false;
            }
            if moved {
                // An ear in the channel we just walked into is now our own ears. Leaving it would
                // have the server route that channel's audio to us twice, so take it back down.
                if self.is_listening(u.channel)
                    && let Some(s) = &self.session
                {
                    s.set_listening(u.channel, false);
                }
            }
            self.emit_state();
        }
        self.emit_tree();
    }

    fn on_permissions(&mut self, m: &PermissionsMsg) {
        // Order matters: a flush and an answer can arrive together, and clearing after storing
        // would drop the answer we were given.
        if m.flush {
            self.clear_permissions();
        }
        if let (Some(c), Some(p)) = (m.channel, m.permissions) {
            self.channel_perms.insert(c, p);
            self.perms_asked.insert(c);
        }
        if m.flush {
            // The rows re-ask: every channel still in the tree.
            self.emit_tree();
        } else if m.channel.is_some() {
            // The answer decides what a menu may offer.
            let roster = self.roster();
            if let Ok(mut g) = self.shared.roster.lock() {
                *g = roster.clone();
            }
            self.emit(MumbleEvent::Roster(roster));
        }
    }

    fn on_audio(&mut self, a: &crate::protocol::IncomingAudio) {
        // Audio is ignored until the output graph exists.
        if self.playback.is_none() {
            return;
        }
        // Only a session the roster knows is a speaker: the server announces a user before that
        // user can talk, and a packet from any other id would otherwise cost a decoder and a mixer
        // source that nothing releases until the connection ends.
        let Some(name) = self
            .users
            .iter()
            .find(|u| u.session == a.session)
            .map(|u| u.name.as_str())
        else {
            return;
        };
        let gain = self.gain_for(name);
        let now = self.now_ms();
        if let Some(p) = &mut self.playback {
            p.on_audio(now, a, gain);
        }
        self.refresh_talking();
    }

    fn gain_for(&self, name: &str) -> f32 {
        if self.user_muted.contains(name) {
            0.0
        } else {
            self.prefs.user_volumes.get(name).copied().unwrap_or(1.0)
        }
    }

    fn apply_all_peer_gains(&mut self) {
        let gains: Vec<(u32, f32)> = self.users.iter().map(|u| (u.session, self.gain_for(&u.name))).collect();
        if let Some(p) = &mut self.playback {
            for (s, g) in gains {
                p.set_gain(s, g);
            }
        }
    }

    fn on_error(&mut self, text: String) {
        self.error = Some(text.clone());
        // A refused certificate is a decision, not a fault: retrying would re-prompt in a loop, so
        // stop and let the user press the toggle again.
        if text == "certificate-rejected" {
            self.error = Some("certificate not trusted".to_owned());
            self.enabled = false;
            self.prefs_set(key::ENABLED, "0");
            self.cancel_reconnect();
            self.emit(MumbleEvent::Fatal("certificate not trusted".to_owned()));
        } else if self.reject_ty.take().is_some_and(reject_is_final) {
            // Reconnecting every 30 s to a server that said "wrong password" only repeats the
            // refusal (and, for a ban, the log line on the admin's side). The toggle stays on and
            // the error stays up; the user's next move retries (DEV-MUMBLE-10).
            self.gave_up = true;
            self.cancel_reconnect();
        }
        self.emit_state();
    }

    fn on_closed(&mut self) {
        self.session = None;
        self.session_rx = None;
        self.connected = false;
        self.connecting = false;
        self.teardown_audio();
        self.clear_permissions();
        self.my_session = 0;
        self.channels.clear();
        self.users.clear();
        self.emit_tree();
        self.register_pending = false;
        if self.enabled && !self.suspended() && !self.gave_up {
            self.schedule_reconnect();
        }
        // A close does NOT reset the channel id, the registered flag, the error or the notice: the
        // header keeps showing the last error through the backoff wait.
        self.emit_state();
    }

    // ---- commands -------------------------------------------------------------------------------

    fn on_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::SetEnabled(on) => self.set_enabled(on),
            Cmd::Suspend(reason) => {
                let was_empty = self.suspend_reasons.is_empty();
                self.suspend_reasons.insert(reason);
                if was_empty {
                    self.cancel_reconnect();
                    self.disconnect();
                } else {
                    self.emit_state();
                }
            }
            Cmd::Resume(reason) => {
                if self.suspend_reasons.remove(&reason) {
                    if self.suspend_reasons.is_empty() && self.enabled {
                        self.connect();
                    }
                    // `connect` publishes only when it goes ahead; the other outcomes (another
                    // reason still holds, or voice is off) changed `suspended` all the same, and a
                    // view reading the stale flag would keep showing "in a meeting".
                    self.emit_state();
                }
            }
            Cmd::Reconnect(settings) => self.reconnect(settings),
            Cmd::Save(patch) => self.save(&patch),
            Cmd::SetMic(on) => {
                if on != self.prefs.mic_on {
                    self.toggle_mic();
                }
            }
            Cmd::SetDeaf(on) => {
                if on != self.prefs.deafened {
                    self.toggle_deaf();
                }
            }
            Cmd::ToggleMic => {
                if self.connected {
                    self.toggle_mic();
                }
            }
            Cmd::ToggleDeaf => {
                if self.connected {
                    self.toggle_deaf();
                }
            }
            Cmd::Join(id) => {
                self.register_pending = false;
                if let Some(s) = &self.session {
                    s.join_channel(id);
                }
            }
            Cmd::Listen(id, on) => self.toggle_listen(id, on),
            Cmd::Register => {
                self.clear_notice();
                self.register_pending = true;
                if let Some(s) = &self.session {
                    s.self_register();
                }
            }
            Cmd::SetMaster(v) => {
                self.prefs.master = clamp_vol(f64::from(v));
                self.prefs_set(key::MASTER, &crate::prefs::js_format(f64::from(self.prefs.master)));
                self.audio.mixer().set_master(self.prefs.master);
                self.emit_state();
            }
            Cmd::SetMicGain(v) => {
                self.prefs.mic_gain = clamp_mic_gain(f64::from(v));
                self.prefs_set(key::MIC_GAIN, &crate::prefs::js_format(f64::from(self.prefs.mic_gain)));
                self.audio.capture().set_gain(self.prefs.mic_gain);
                self.emit_state();
            }
            Cmd::SetThreshold(v) => {
                self.prefs.mic_threshold = clamp01(f64::from(v));
                self.prefs_set(
                    key::MIC_THRESHOLD,
                    &crate::prefs::js_format(f64::from(self.prefs.mic_threshold)),
                );
                if let Some(m) = &mut self.mic {
                    m.path.set_threshold(self.prefs.mic_threshold);
                }
                self.emit_state();
            }
            Cmd::SetNoiseFilter(on) => {
                if on == self.prefs.noise_filter {
                    return;
                }
                self.prefs.noise_filter = on;
                self.prefs_set(key::DENOISE, if on { "1" } else { "0" });
                self.audio.capture().set_noise_filter(if on {
                    NoiseFilter::DeepFilter
                } else {
                    NoiseFilter::Standard
                });
                self.clear_notice();
                self.emit_state();
            }
            Cmd::SetJoinAlerts(on) => {
                self.prefs.join_alerts = on;
                self.prefs_set(key::JOIN_ALERTS, if on { "1" } else { "0" });
                self.emit_state();
            }
            Cmd::UserVolume(name, v) => {
                self.prefs.user_volumes.insert(name, clamp_vol(f64::from(v)));
                save_user_volumes(self.env.prefs.as_ref(), &self.prefs.user_volumes);
                self.apply_all_peer_gains();
                self.emit_tree();
            }
            Cmd::UserMuted(name, muted) => {
                if muted {
                    self.user_muted.insert(name);
                } else {
                    self.user_muted.remove(&name);
                }
                self.apply_all_peer_gains();
                self.emit_tree();
            }
            Cmd::ClearNotice => self.clear_notice(),
            Cmd::SendText(m) => {
                let trimmed = crate::settings::js_trim(&crate::settings::slice_utf16(&m, 500)).to_owned();
                if !trimmed.is_empty()
                    && let Some(s) = &self.session
                {
                    s.send_text(trimmed);
                }
            }
            Cmd::MicError(reason) => {
                self.error = Some(format!("mic unavailable: {reason}"));
                self.emit_state();
            }
            Cmd::NoiseFilterError(reason) => {
                self.notice = Some(format!("Noise filter unavailable: {reason}"));
                self.notice_hint = None;
                // This session only: a failed filter outputs silence, so the chain goes back to the
                // standard suppression; the stored wish is left alone, a missing model is fixed by a
                // rebuild and not by forgetting.
                self.prefs.noise_filter = false;
                self.audio.capture().set_noise_filter(NoiseFilter::Standard);
                self.emit_state();
            }
            Cmd::WatchLevel(on) => self.watch_level = on,
            Cmd::Refresh => {
                self.emit_state();
                self.emit_tree();
            }
            Cmd::Shutdown(_) => {}
        }
    }

    fn reconnect(&mut self, settings: Settings) {
        *self
            .shared
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = settings.clone();
        self.settings = settings;
        if !self.enabled {
            // Settings saved while voice is off do not connect; they only refresh the host.
            self.emit_state();
            return;
        }
        self.disconnect();
        self.cancel_reconnect();
        self.connect();
    }

    fn save(&mut self, patch: &serde_json::Value) {
        let mut next = self.settings.patched(patch);
        if let Some(o) = patch.as_object() {
            if let Some(serde_json::Value::String(p)) = o.get("password") {
                next.secrets.password.clone_from(p);
            }
            if let Some(serde_json::Value::String(p)) = o.get("passphrase") {
                next.secrets.passphrase.clone_from(p);
            }
        }
        if let Some(store) = &self.env.settings_store
            && let Err(e) = store.save(&next)
        {
            tracing::warn!("[mumble] could not save the settings: {e}");
        }
        if next.secrets != self.settings.secrets {
            if let Some(store) = &self.env.secret_store
                && let Err(e) = crate::storage::store_secrets(store.as_ref(), &next.secrets)
            {
                tracing::warn!("[mumble] could not store the secrets: {e}");
            }
            self.emit(MumbleEvent::SecretsChanged(next.secrets.clone()));
        }
        // Saving ALWAYS reconnects, whatever changed.
        self.reconnect(next);
    }

    fn toggle_mic(&mut self) {
        let on = !self.prefs.mic_on;
        if on {
            self.set_deafened(false);
        }
        self.set_mic_on(on);
        self.push_self_state();
        self.emit_state();
    }

    fn toggle_deaf(&mut self) {
        if self.prefs.deafened {
            self.set_deafened(false);
            self.set_mic_on(self.prefs.mic_on_before_deafen);
        } else {
            self.prefs.mic_on_before_deafen = self.prefs.mic_on;
            self.set_deafened(true);
            self.set_mic_on(false);
        }
        self.push_self_state();
        self.emit_state();
    }

    fn set_mic_on(&mut self, on: bool) {
        if self.prefs.mic_on == on {
            return;
        }
        self.prefs.mic_on = on;
        self.prefs_set(key::MIC_ON, if on { "1" } else { "0" });
        if on {
            self.start_mic();
        } else {
            self.stop_mic();
        }
    }

    fn set_deafened(&mut self, d: bool) {
        if self.prefs.deafened == d {
            return;
        }
        self.prefs.deafened = d;
        self.prefs_set(key::DEAFENED, if d { "1" } else { "0" });
        self.audio.mixer().set_deaf(d);
    }

    fn push_self_state(&self) {
        if !self.connected {
            return;
        }
        if let Some(s) = &self.session {
            s.set_self_state(!self.prefs.mic_on, self.prefs.deafened);
        }
    }

    fn is_listening(&self, id: u32) -> bool {
        self.users
            .iter()
            .find(|u| u.session == self.my_session)
            .is_some_and(|u| u.listening.contains(&id))
    }

    fn toggle_listen(&mut self, id: u32, on: bool) {
        if !self.connected {
            return;
        }
        let listening = self.is_listening(id);
        if on == listening {
            return;
        }
        if on {
            // Never in our own channel, and only where Listen is known to be granted.
            let roster = self.roster();
            if !roster.can_listen(id, self.my_channel) {
                return;
            }
        }
        self.clear_notice();
        if let Some(s) = &self.session {
            s.set_listening(id, on);
        }
    }

    // ---- the microphone ---------------------------------------------------------------------------

    fn start_mic(&mut self) {
        if self.mic.is_some() || !self.connected {
            return;
        }
        let path = match SendPath::new(self.prefs.mic_threshold) {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(format!("mic unavailable: {e}"));
                self.emit_state();
                return;
            }
        };
        self.audio.capture().set_gain(self.prefs.mic_gain);
        let tap = self.audio.mic_tap(MUMBLE_FRAME);
        if self
            .error
            .as_deref()
            .is_some_and(|e| e.starts_with("mic unavailable: "))
        {
            self.error = None; // recovered
        }
        self.mic = Some(Mic { tap, path });
        self.mic_poll = Some(interval(MIC_POLL));
        self.mic_gate = Some(interval(Duration::from_millis(LEVEL_INTERVAL_MS as u64)));
    }

    fn stop_mic(&mut self) {
        self.mic_poll = None;
        self.mic_gate = None;
        let Some(mut m) = self.mic.take() else {
            return;
        };
        // The terminator goes out before the capture is released, after every frame already sent.
        if let (Some(Outgoing::Terminator), Some(s)) = (m.path.end_spurt(), &self.session) {
            s.send_audio(Vec::new(), true);
        }
        drop(m);
        if self.watch_level {
            self.emit(MumbleEvent::MicLevel(0.0));
        }
    }

    fn poll_mic(&mut self) {
        let Some(m) = &mut self.mic else {
            return;
        };
        let mut frame = [0f32; MUMBLE_FRAME];
        while m.tap.pop(&mut frame) {
            if let Some(Outgoing::Frame(opus)) = m.path.frame(self.prefs.mic_on, &frame)
                && let Some(s) = &self.session
            {
                s.send_audio(opus, false);
            }
        }
    }

    fn gate_tick(&mut self) {
        let now = self.now_ms();
        let level = self.audio.capture().level();
        let Some(m) = &mut self.mic else {
            return;
        };
        let (flipped, term) = m.path.tick(now, level);
        if let (Some(Outgoing::Terminator), Some(s)) = (term, &self.session) {
            s.send_audio(Vec::new(), true);
        }
        if self.watch_level {
            self.emit(MumbleEvent::MicLevel(level));
        }
        if flipped.is_some() {
            // Our own dot follows the gate.
            self.refresh_talking();
        }
    }

    fn emit_stats(&mut self) {
        let Some(p) = &self.playback else {
            return;
        };
        if !p.is_empty() {
            let stats = p.stats();
            self.emit(MumbleEvent::PeerStats(stats));
        }
    }
}
