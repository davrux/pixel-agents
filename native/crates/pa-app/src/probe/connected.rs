//! The connected half of `--perf-probe`: a Mumble connection and a signed-in Matrix session, each
//! against a fixture server on 127.0.0.1 that runs as its own process
//! (`crates/pa-app/examples/mock_murmur.rs`, `mock_homeserver.rs`), so the servers' memory and CPU
//! are not counted as the client's.
//!
//! What it does is what the application does, through the same crates and in the same order:
//!
//! * Mumble: the one audio engine (null devices: a virtual 10 ms clock stands in for the sound
//!   card, never a real device), `MumbleService::start` with the stored-preference "enabled",
//!   the service's events forwarded to the main thread's mailbox as `Answer::Voice` and the
//!   engine's events as `Answer::Audio`, as `voice/real.rs` and `exec.rs` do.
//! * Matrix: `MatrixSession::start_on`, a password login (the first `SignedOut` signal), and on
//!   `Ready` everything `matrix_host.rs` starts: the media cache, the threads model, the room
//!   list subscription, the own-picture resolve, the encryption page's two reads, and one room
//!   opened with its timeline, typing and read-receipt streams and the first page. The session's
//!   signals and the models' answers are posted to the mailbox as `Answer::Matrix`, which is what
//!   wakes the main loop in the application.
//!
//! What is NOT here: the panels. The headless loop drops those answers instead of applying them
//! to a Matrix panel or a voice dock, so the main thread's share of "a message arrived" (egui
//! layout of the timeline, an uploaded avatar texture) is not measured; the wake-ups are.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use pa_net::Http;
use tokio::runtime::Handle;

use crate::events::Outbox;
use crate::session::AppEvent;

/// What to connect to, read from the environment (the table in `probe.rs`).
#[derive(Debug, Clone, Default)]
pub struct ConnectedCfg {
    /// `host:port` of the fixture Mumble server.
    pub mumble: Option<String>,
    /// Switch the Mumble microphone on once connected (the virtual capture device opens).
    #[cfg_attr(not(feature = "voice"), allow(dead_code))]
    pub mic: bool,
    /// Origin of the fixture homeserver.
    pub matrix: Option<String>,
    /// Scratch data directory (Matrix store, Mumble settings): removed by [`Connected::finish`].
    pub scratch: PathBuf,
}

impl ConnectedCfg {
    /// Whether anything is to be connected.
    pub fn any(&self) -> bool {
        self.mumble.is_some() || self.matrix.is_some()
    }
}

/// What happened, shared between the tasks and the main thread.
#[derive(Default)]
pub struct Stats {
    /// Mumble events posted to the mailbox.
    pub mumble_events: AtomicU64,
    /// Matrix signals and answers posted to the mailbox.
    pub matrix_events: AtomicU64,
    /// Audio-engine events posted to the mailbox.
    pub audio_events: AtomicU64,
    /// The server accepted us and the tree arrived.
    pub mumble_connected: AtomicBool,
    /// Roster events that showed somebody talking: speech reached the mixer.
    pub mumble_talking_events: AtomicU64,
    /// Channels and users in the last roster.
    pub mumble_channels: AtomicU64,
    /// Users in the last roster.
    pub mumble_users: AtomicU64,
    /// `Ready` arrived: logged in.
    pub matrix_signed_in: AtomicBool,
    /// Rows of the last room list.
    pub matrix_rooms: AtomicU64,
    /// The room opened and its model exists.
    pub matrix_room_open: AtomicBool,
    /// Rows in the open room's timeline when it opened.
    pub matrix_timeline_rows: AtomicU64,
    /// Diff batches the open room's timeline delivered.
    pub matrix_timeline_batches: AtomicU64,
    /// What went wrong, in words (the first few).
    pub problems: Mutex<Vec<String>>,
}

impl Stats {
    fn problem(&self, text: String) {
        if let Ok(mut p) = self.problems.lock()
            && p.len() < 8
        {
            p.push(text);
        }
    }
}

/// The running connections. Dropping it does not stop them; [`finish`](Connected::finish) does.
pub struct Connected {
    cfg: ConnectedCfg,
    /// Counters, shared with the tasks.
    pub stats: Arc<Stats>,
    #[cfg_attr(not(feature = "matrix"), allow(dead_code))]
    rt: Handle,
    /// Things that must live as long as the run: handles and models the application keeps in its
    /// hosts.
    keep: Arc<Mutex<Vec<Box<dyn std::any::Any + Send>>>>,
    #[cfg(feature = "voice")]
    voice: Option<pa_mumble::MumbleHandle>,
    #[cfg(feature = "matrix")]
    session: Arc<Mutex<Option<pa_matrix_session::SessionHandle>>>,
}

impl Connected {
    /// Whether everything asked for is up: Mumble synced, Matrix signed in with a room open.
    pub fn ready(&self) -> bool {
        let s = &self.stats;
        (self.cfg.mumble.is_none() || s.mumble_connected.load(Ordering::Relaxed))
            && (self.cfg.matrix.is_none() || s.matrix_room_open.load(Ordering::Relaxed))
    }

    /// Mumble was asked for.
    pub fn cfg_mumble(&self) -> bool {
        self.cfg.mumble.is_some()
    }

    /// Matrix was asked for.
    pub fn cfg_matrix(&self) -> bool {
        self.cfg.matrix.is_some()
    }

    /// The first words of what went wrong, if anything did.
    pub fn problems(&self) -> Vec<String> {
        self.stats
            .problems
            .lock()
            .map(|p| p.clone())
            .unwrap_or_default()
    }

    /// Ends both connections cleanly and removes the scratch directory.
    pub fn finish(self) {
        #[cfg(feature = "voice")]
        if let Some(v) = &self.voice {
            v.shutdown(std::time::Duration::from_millis(1500));
        }
        #[cfg(feature = "matrix")]
        if let Some(s) = self.session.lock().ok().and_then(|mut g| g.take()) {
            self.rt.block_on(async {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(2), s.shutdown()).await;
            });
        }
        if let Ok(mut k) = self.keep.lock() {
            k.clear();
        }
        // Exactly the directory this run made, never a pattern.
        let _ = std::fs::remove_dir_all(&self.cfg.scratch);
    }
}

/// Starts what `cfg` names. Never blocks: the tasks run on the runtime and `ready()` says when
/// they are done.
pub fn start(cfg: ConnectedCfg, rt: &Handle, out: &Outbox<AppEvent>, http: &Http) -> Connected {
    let _ = std::fs::create_dir_all(&cfg.scratch);
    let stats = Arc::new(Stats::default());
    let keep: Arc<Mutex<Vec<Box<dyn std::any::Any + Send>>>> = Arc::default();
    #[cfg_attr(not(any(feature = "voice", feature = "matrix")), allow(unused_mut))]
    let mut c = Connected {
        cfg: cfg.clone(),
        stats: stats.clone(),
        rt: rt.clone(),
        keep: keep.clone(),
        #[cfg(feature = "voice")]
        voice: None,
        #[cfg(feature = "matrix")]
        session: Arc::default(),
    };
    if let Some(addr) = &cfg.mumble {
        #[cfg(feature = "voice")]
        {
            c.voice = start_mumble(&cfg, addr, rt, out, &stats, &keep);
        }
        #[cfg(not(feature = "voice"))]
        {
            let _ = addr;
            stats.problem("this build has no voice feature".into());
        }
    }
    if let Some(origin) = &cfg.matrix {
        #[cfg(feature = "matrix")]
        {
            let holder = c.session.clone();
            start_matrix(&cfg, origin, rt, out, http, &stats, &keep, holder);
        }
        #[cfg(not(feature = "matrix"))]
        {
            let _ = (origin, http, out);
            stats.problem("this build has no matrix feature".into());
        }
    }
    c
}

// ---------------------------------------------------------------------------------------- Mumble

#[cfg(feature = "voice")]
fn start_mumble(
    cfg: &ConnectedCfg,
    addr: &str,
    rt: &Handle,
    out: &Outbox<AppEvent>,
    stats: &Arc<Stats>,
    keep: &Arc<Mutex<Vec<Box<dyn std::any::Any + Send>>>>,
) -> Option<pa_mumble::MumbleHandle> {
    use futures_util::future::BoxFuture;
    use pa_mumble::prefs::{MemoryPrefs, PrefStore, key};
    use pa_mumble::{MumbleEnv, MumbleEvent, MumbleService, Settings, TlsDialer, TrustGate};

    /// The trust question of a self-signed server, answered "yes" as the dialog would be.
    struct Accept;
    impl pa_mumble::TrustDecider for Accept {
        fn decide(&self, _: pa_net::tls::TrustPrompt) -> BoxFuture<'static, bool> {
            Box::pin(async { true })
        }
    }

    let (host, port) = addr.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    // The engine the application starts: its own configuration, but on virtual devices.
    let mut ecfg = crate::exec::engine_config(crate::resources::Resources::locate().as_ref());
    ecfg.null_devices = true;
    let (audio, events) = match pa_audio::AudioEngine::start(ecfg) {
        Ok(a) => a,
        Err(e) => {
            stats.problem(format!("audio engine: {e}"));
            return None;
        }
    };
    {
        // `pa-audio-events`, as `exec.rs` forwards them.
        let (o, s) = (out.clone(), stats.clone());
        let _ = std::thread::Builder::new()
            .name("pa-audio-events".to_owned())
            .spawn(move || {
                while let Ok(ev) = events.recv() {
                    s.audio_events.fetch_add(1, Ordering::Relaxed);
                    o.post(AppEvent::Answer(crate::hooks::Answer::Audio(ev)));
                }
            });
    }
    let settings = Settings {
        host: host.to_owned(),
        port,
        username: "probe".to_owned(),
        ..Settings::default()
    };
    let trust = pa_net::tls::TrustHandle::default();
    let env = MumbleEnv {
        rt: rt.clone(),
        trust: TrustGate::new(trust, Arc::new(Accept)),
        prefs: Arc::new(MemoryPrefs::with(&[(key::ENABLED, "1")])) as Arc<dyn PrefStore>,
        dialer: Arc::new(TlsDialer),
        os: pa_mumble::platform_os().to_owned(),
        os_version: env!("CARGO_PKG_VERSION").to_owned(),
        settings_path: Some(cfg.scratch.join(pa_mumble::settings::SETTINGS_FILE)),
    };
    let (handle, mut rx) = {
        let _g = rt.enter();
        MumbleService::start(settings, &audio, env)
    };
    let (o, s, h, mic) = (out.clone(), stats.clone(), handle.clone(), cfg.mic);
    rt.spawn(async move {
        let mut mic_done = false;
        while let Some(ev) = rx.recv().await {
            s.mumble_events.fetch_add(1, Ordering::Relaxed);
            match &ev {
                MumbleEvent::State(st) => {
                    if st.connected {
                        s.mumble_connected.store(true, Ordering::Relaxed);
                        if mic && !mic_done {
                            mic_done = true;
                            h.set_mic(true);
                        }
                    }
                    if let Some(e) = &st.error {
                        s.problem(format!("mumble: {e}"));
                    }
                }
                MumbleEvent::Roster(r) => {
                    s.mumble_channels
                        .store(r.channels.len() as u64, Ordering::Relaxed);
                    s.mumble_users
                        .store(r.users.len() as u64, Ordering::Relaxed);
                    if !r.talking.is_empty() {
                        s.mumble_talking_events.fetch_add(1, Ordering::Relaxed);
                    }
                }
                MumbleEvent::Fatal(m) => s.problem(format!("mumble fatal: {m}")),
                _ => {}
            }
            o.post(AppEvent::Answer(crate::hooks::Answer::Voice(
                crate::voice::VoiceAnswer::Event(ev),
            )));
        }
    });
    if let Ok(mut k) = keep.lock() {
        k.push(Box::new(audio));
    }
    Some(handle)
}

// ---------------------------------------------------------------------------------------- Matrix

/// In-memory secrets: the real store is the OS keychain, which a probe must not touch. The crypto
/// store is still an encrypted sqlite file on disk, as in the application.
#[cfg(feature = "matrix")]
#[derive(Default)]
struct MemorySecrets(Mutex<std::collections::HashMap<String, String>>);

#[cfg(feature = "matrix")]
impl pa_platform::SecretStore for MemorySecrets {
    fn available(&self) -> bool {
        true
    }
    fn get(&self, key: &str) -> pa_platform::Result<Option<String>> {
        Ok(self.0.lock().ok().and_then(|m| m.get(key).cloned()))
    }
    fn set(&self, key: &str, value: &str) -> pa_platform::Result<()> {
        if let Ok(mut m) = self.0.lock() {
            m.insert(key.to_owned(), value.to_owned());
        }
        Ok(())
    }
    fn delete(&self, key: &str) -> pa_platform::Result<()> {
        if let Ok(mut m) = self.0.lock() {
            m.remove(key);
        }
        Ok(())
    }
}

#[cfg(feature = "matrix")]
#[allow(clippy::too_many_arguments)]
fn start_matrix(
    cfg: &ConnectedCfg,
    origin: &str,
    rt: &Handle,
    out: &Outbox<AppEvent>,
    http: &Http,
    stats: &Arc<Stats>,
    keep: &Arc<Mutex<Vec<Box<dyn std::any::Any + Send>>>>,
    holder: Arc<Mutex<Option<pa_matrix_session::SessionHandle>>>,
) {
    use crate::hooks::Answer;
    use crate::matrix_host::MatrixAnswer;
    use pa_matrix_session::{LoginRequest, MatrixSession, SessionServices, SessionSignal};

    let services = SessionServices {
        secrets: Arc::new(MemorySecrets::default()),
        notifier: Arc::new(pa_platform::null::NullNotifier),
        attention: {
            let o = out.clone();
            Arc::new(move || o.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Attention))))
        },
    };
    let paths = pa_matrix_session::StorePaths {
        dir: cfg.scratch.join("matrix"),
    };
    let (handle, mut rx) = MatrixSession::start_on(rt.clone(), "oracle", paths, http, services);
    if let Ok(mut h) = holder.lock() {
        *h = Some(handle.clone());
    }
    let (o, s, k, http, origin) = (
        out.clone(),
        stats.clone(),
        keep.clone(),
        http.clone(),
        origin.to_owned(),
    );
    let rt2 = rt.clone();
    rt.spawn(async move {
        let mut login_started = false;
        while let Some(sig) = rx.recv().await {
            s.matrix_events.fetch_add(1, Ordering::Relaxed);
            match &sig {
                SessionSignal::SignedOut if !login_started => {
                    login_started = true;
                    let (h, s2) = (handle.clone(), s.clone());
                    let req = LoginRequest {
                        homeserver: origin.clone(),
                        user: "alice".to_owned(),
                        password: "pw".to_owned(),
                    };
                    tokio::spawn(async move {
                        if let Err(e) = h.login(req).await {
                            s2.problem(format!("matrix login: {e:?}"));
                        }
                    });
                }
                SessionSignal::Ready { .. } => {
                    s.matrix_signed_in.store(true, Ordering::Relaxed);
                    after_sign_in(&handle, &http, &o, &s, &k, &rt2);
                }
                SessionSignal::Crypto(_) => {
                    // `matrix_refresh_encryption`: the device list and the backup chip.
                    let h = handle.clone();
                    tokio::spawn(async move {
                        let _ = h.devices().await;
                        let _ = h.backup_status().await;
                    });
                }
                SessionSignal::Error(t) => s.problem(format!("matrix: {t}")),
                _ => {}
            }
            o.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Signal(sig))));
        }
    });
}

/// What `on_matrix_signal(Ready)` and the first `Rooms` answer start in the application.
#[cfg(feature = "matrix")]
fn after_sign_in(
    handle: &pa_matrix_session::SessionHandle,
    http: &Http,
    out: &Outbox<AppEvent>,
    stats: &Arc<Stats>,
    keep: &Arc<Mutex<Vec<Box<dyn std::any::Any + Send>>>>,
    rt: &Handle,
) {
    use crate::hooks::Answer;
    use crate::matrix_host::MatrixAnswer;
    use pa_matrix_model::{CountsHub, MediaCache, OwnAvatar, RoomList, RoomVm, ThreadsVm};

    let Some(c) = handle.client() else {
        stats.problem("Ready without a client".into());
        return;
    };
    let Ok(rc) = pa_net::reqwest_client(&http.tls()) else {
        stats.problem("no reqwest client".into());
        return;
    };
    let cache = Arc::new(MediaCache::for_client(
        &c,
        rc.clone(),
        pa_matrix_model::media_cache::DEFAULT_CAP_BYTES,
    ));
    let features = handle.server_features();
    let hub = CountsHub::new(features);
    let threads = ThreadsVm::new(&c, rc, features).with_counts(hub.clone());
    let mut rows_rx = RoomList::subscribe_with(&c, hub);
    let prefs = handle.prefs();
    if let Ok(mut k) = keep.lock() {
        k.push(Box::new(threads));
        k.push(Box::new(cache.clone()));
    }
    let (o, s, k, c2, rt2) = (
        out.clone(),
        stats.clone(),
        keep.clone(),
        c.clone(),
        rt.clone(),
    );
    rt.spawn(async move {
        let mut opened = false;
        while let Some(rows) = rows_rx.recv().await {
            s.matrix_events.fetch_add(1, Ordering::Relaxed);
            s.matrix_rooms.store(rows.len() as u64, Ordering::Relaxed);
            let first = rows
                .iter()
                .find(|r| !r.is_invite)
                .map(|r| r.room_id.clone());
            o.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Rooms(rows))));
            if opened {
                continue;
            }
            let Some(room_id) = first else { continue };
            opened = true;
            // `resolve_own_avatar` runs on the first room list.
            let (own, c3, o3) = (OwnAvatar::new(), c2.clone(), o.clone());
            tokio::spawn(async move {
                let m = own.resolve(&c3).await;
                o3.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::OwnMxc(m))));
            });
            // `matrix_open_room`, then `matrix_attach_vm` on the answer.
            let vm = match RoomVm::open(&c2, &room_id).await {
                Ok(vm) => Arc::new(vm),
                Err(e) => {
                    s.problem(format!("open room: {e}"));
                    continue;
                }
            };
            vm.set_media_cache(cache.clone());
            s.matrix_timeline_rows
                .store(vm.rows().len() as u64, Ordering::Relaxed);
            crate::matrix_threads::apply_typing_pref(Some(&vm), &prefs);
            let (v, mut diffs, o4, s4) = (vm.clone(), vm.timeline(), o.clone(), s.clone());
            rt2.spawn(async move {
                v.load_first_page_if_short().await;
                while let Some(d) = diffs.recv().await {
                    s4.matrix_timeline_batches.fetch_add(1, Ordering::Relaxed);
                    s4.matrix_events.fetch_add(1, Ordering::Relaxed);
                    o4.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Diffs(1, d))));
                    let (l, st, e) = v.pagination();
                    o4.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Pagination(
                        1, l, st, e,
                    ))));
                }
            });
            let (mut typing, o5) = (vm.typing(), o.clone());
            rt2.spawn(async move {
                while let Some(names) = typing.recv().await {
                    let text = pa_matrix_model::content::typing_line(&names);
                    o5.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Typing(
                        1, text,
                    ))));
                }
            });
            let (mut readers, o6) = (vm.readers_stream(), o.clone());
            rt2.spawn(async move {
                while let Some(map) = readers.recv().await {
                    o6.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Readers(
                        1, map,
                    ))));
                }
            });
            if let Ok(mut keep) = k.lock() {
                keep.push(Box::new(vm));
            }
            s.matrix_room_open.store(true, Ordering::Relaxed);
        }
    });
}
