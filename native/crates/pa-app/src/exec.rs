//! Intent execution: the one place that does what a pure view asked for.
//!
//! Views and the scene return intents; nothing else in the application sends a message, makes an
//! HTTP call, writes a file or opens a link (ARCHITECTURE section 5: "so no view touches the network
//! and 'the client forwards input' stays structural"). This file is that executor for the window:
//! the boot flow (sign-in, token storage, joining, session restart), the in-world chrome (chat,
//! menus, television, race HUD, portal), the three consumers of the updater, and the hooks to the
//! subsystems that other crates own (UI-77).
//!
//! What it does NOT do yet is listed in `native/docs/OPEN.md`: the Matrix, Mumble, call, arcade,
//! admin-overlay and editor windows are reached through [`crate::hooks::Subsystems`], whose
//! implementation here tells the person the feature is not wired in this build instead of failing
//! silently.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use pa_kit::KitIntent;
use pa_net::auth::{self, PollEnd, SignInResult};
use pa_net::{Http, Origin};
use pa_scene::{CallIntent, SceneIntent, SoundCue};
use pa_shell::{Config, pref_keys};
use pa_ui_boot::{Action, Event as BootEvent, Intent as BootIntent, PairEnd, UpdateRequest};
use pa_wire::ClientMsg;

use crate::events::Outbox;
use crate::hooks::{Answer, Subsystems, route};
use crate::session::AppEvent;
use crate::updater::{
    Consumer, DownloadResult, Environment, GithubFeed, TrayAction, UpdateEvent, UpdateOutcome,
    Updater,
};
use crate::window::{App, UiIntents};

/// The updater, over the production feed, pushing SHELL-30 events to the main thread.
pub fn make_updater(out: &Outbox<AppEvent>) -> Arc<Updater> {
    let out = out.clone();
    Arc::new(Updater::new(
        Environment::current(),
        Some(Arc::new(GithubFeed::native())),
        env!("CARGO_PKG_VERSION"),
        Arc::new(move |e| out.post(AppEvent::Update(UpdateOutcome::Event(e)))),
    ))
}

/// The hooks this build implements itself: sound. Everything else says it is not wired.
#[derive(Default)]
pub struct AppSubsystems {
    audio: Option<pa_audio::EngineHandle>,
    /// Status lines to show (a hook that has no implementation here says so).
    pub notes: Vec<String>,
    /// Panels a hook asked the app to open; drained by [`App::flush_notes`].
    pub requests: Vec<PanelRequest>,
    /// Where the audio engine's events go (a hook that was built without it, as the tests do,
    /// simply drops them).
    pub out: Option<Outbox<AppEvent>>,
}

/// The engine's start configuration: devices are opened lazily, and the DeepFilterNet3 archive is
/// the one the bundle carries when it is there (MUMBLE-31: without it the neural filter is
/// unavailable, and the engine says so when it is asked for).
pub fn engine_config(resources: Option<&crate::resources::Resources>) -> pa_audio::EngineConfig {
    pa_audio::EngineConfig {
        deepfilter_model: resources
            .map(crate::resources::Resources::deepfilter_model)
            .filter(|p| p.is_file()),
        ..pa_audio::EngineConfig::default()
    }
}

/// Milliseconds on the application's monotonic clock (the arcade's time parameter).
pub fn monotonic_ms() -> f64 {
    process_start().elapsed().as_secs_f64() * 1000.0
}

/// The instant `ms` of [`monotonic_ms`] corresponds to.
pub fn instant_of_ms(ms: f64) -> std::time::Instant {
    process_start() + std::time::Duration::from_secs_f64(ms.max(0.0) / 1000.0)
}

fn process_start() -> std::time::Instant {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *START.get_or_init(std::time::Instant::now)
}

/// A panel the hooks ask the application to open.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelRequest {
    /// The cabinet at this anchor.
    Arcade {
        /// Anchor column.
        col: i32,
        /// Anchor row.
        row: i32,
    },
    /// An arcade message the scene keeps no state for.
    ArcadeMsg(pa_wire::ServerMsg),
    /// An https page of the world.
    Iframe(String),
    /// The Matrix dock, optionally on a direct chat.
    Matrix(Option<String>),
    /// The time clock.
    TimeClock,
    /// The admin overlay.
    Admin,
}

impl AppSubsystems {
    /// The hooks of a running application: the audio engine's events come back through `out`.
    pub fn with_outbox(out: Outbox<AppEvent>) -> AppSubsystems {
        AppSubsystems {
            out: Some(out),
            ..AppSubsystems::default()
        }
    }

    /// The one audio engine of the process, started on first use (UI-91: no device is opened by
    /// starting it). Chimes, Mumble and calls all share it.
    pub fn engine(&mut self) -> Option<pa_audio::EngineHandle> {
        if self.audio.is_none() {
            let cfg = engine_config(crate::resources::Resources::locate().as_ref());
            match pa_audio::AudioEngine::start(cfg) {
                Ok((h, events)) => {
                    self.forward_engine_events(events);
                    self.audio = Some(h);
                }
                Err(e) => {
                    tracing::warn!("no audio engine: {e}");
                    return None;
                }
            }
        }
        self.audio.clone()
    }

    /// The engine's events (devices, a microphone that would not open, a noise filter that could
    /// not run) reach the main thread, which hands them to the voice service (MUMBLE-27, 31, 39).
    /// The thread ends when the engine drops its sender.
    fn forward_engine_events(&self, events: std::sync::mpsc::Receiver<pa_audio::EngineEvent>) {
        let Some(out) = self.out.clone() else { return };
        let spawned = std::thread::Builder::new()
            .name("pa-audio-events".to_owned())
            .spawn(move || {
                while let Ok(ev) = events.recv() {
                    out.post(AppEvent::Answer(Answer::Audio(ev)));
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("audio events are not forwarded: {e}");
        }
    }

    fn sound(&mut self) -> Option<pa_audio::Sound> {
        self.engine().as_ref().map(pa_audio::EngineHandle::sound)
    }

    /// Applies the viewer's sound settings (`soundEnabled`, `alertVolume`).
    pub fn apply_settings(&mut self, enabled: bool, volume: f64) {
        if let Some(s) = self.sound() {
            s.set_enabled(enabled);
            s.set_volume(volume as f32);
        }
    }
}

impl Subsystems for AppSubsystems {
    fn cue(&mut self, cue: SoundCue) {
        let Some(s) = self.sound() else { return };
        match cue {
            SoundCue::DoneChime => {
                s.play_done();
            }
            SoundCue::PermissionChime => {
                s.play_permission();
            }
            SoundCue::LightsBeep { go } => {
                s.lights_beep(go);
            }
            SoundCue::FinishChime { winner } => {
                s.finish_chime(winner);
            }
            SoundCue::EngineUpdate {
                speed,
                top,
                sliding,
            } => s.race().update(speed as f32, top as f32, sliding),
            SoundCue::EngineStop => s.race().silence(),
        }
    }
    fn open_matrix(&mut self, dm: Option<&str>) {
        self.requests
            .push(PanelRequest::Matrix(dm.map(str::to_owned)));
    }
    fn open_admin(&mut self) {
        self.requests.push(PanelRequest::Admin);
    }
    fn open_time_clock(&mut self) {
        self.requests.push(PanelRequest::TimeClock);
    }
    fn call(&mut self, intent: &CallIntent) {
        if matches!(intent, CallIntent::Connect { .. }) {
            self.notes
                .push("Calls are not wired into this build yet.".to_owned());
        }
    }
    fn open_arcade(&mut self, col: i32, row: i32) {
        self.requests.push(PanelRequest::Arcade { col, row });
    }
    fn arcade_message(&mut self, msg: &pa_wire::ServerMsg) {
        self.requests.push(PanelRequest::ArcadeMsg(msg.clone()));
    }
    fn open_iframe(&mut self, url: &str, _overlay: bool) {
        self.requests.push(PanelRequest::Iframe(url.to_owned()));
    }
}

impl App {
    fn http_for(&self, origin: &str) -> Option<Http> {
        let o = Origin::parse(origin).ok()?;
        Some(Http::new(
            o,
            self.tls.config.clone(),
            Arc::new(self.token.clone()),
        ))
    }

    pub(crate) fn http(&self) -> Option<Http> {
        self.origin.as_deref().and_then(|o| self.http_for(o))
    }

    /// A client for what needs this application's TLS settings and no game server (the Matrix
    /// session takes only those from it). Its origin is never called.
    pub(crate) fn tls_only_http(&self) -> Option<Http> {
        self.http_for("https://localhost")
    }

    fn post_boot(&self, ev: BootEvent) {
        self.out.post(AppEvent::Answer(Answer::Boot(ev)));
    }

    pub(crate) fn say_status(&mut self, text: &str) {
        self.boot_event(BootEvent::Status(text.to_owned()));
    }

    // ---- the boot flow ---------------------------------------------------------------------------

    /// App start and every reload: what was saved is the input (UI-02, HTTP-03, SHELL-53).
    pub(crate) fn boot_start(&mut self) {
        let saved = Config::read(&self.paths).server_url;
        let ev = pa_ui_boot::start_event(saved, &*self.platform.secrets);
        let token = pa_ui_boot::load_token(&*self.platform.secrets);
        self.token.set(token);
        self.boot_event(ev);
    }

    /// Feeds an event to the boot controller and executes what comes out, including the events
    /// that execution answers at once.
    pub(crate) fn boot_event(&mut self, ev: BootEvent) {
        let mut q: VecDeque<BootEvent> = VecDeque::from([ev]);
        while let Some(e) = q.pop_front() {
            let intents = self.boot.step(e);
            if let Some(r) = &mut self.win {
                r.ui_dirty = true;
            }
            for i in intents {
                q.extend(self.run_boot_intent(i));
            }
        }
    }

    /// Tells the boot chrome what the engine saw since the last call.
    pub(crate) fn forward_engine_changes(&mut self) {
        let evs = match &mut self.win {
            Some(r) => r.engine.drain_boot_events(),
            None => return,
        };
        for e in evs {
            self.boot_event(e);
        }
    }

    fn run_boot_intent(&mut self, i: BootIntent) -> Vec<BootEvent> {
        match i {
            BootIntent::Kit(k) => {
                self.run_kit(k);
            }
            BootIntent::SetOrigin(o) => {
                self.origin = o.clone();
                let http = o.as_deref().and_then(|o| self.http_for(o));
                let cache = o
                    .as_deref()
                    .and_then(|o| crate::session::art_cache(&self.paths.data_dir, o, "account"));
                if let (Some(r), Some(h)) = (&mut self.win, http) {
                    r.engine.set_http(h);
                    r.engine.set_cache(cache);
                }
            }
            BootIntent::Probe(origin) => {
                if let Some(http) = self.http_for(&origin) {
                    let out = self.out.clone();
                    self.rt.spawn(async move {
                        let r = auth::health(&http)
                            .await
                            .map_err(|e| net_text(&out, &e, Some(BootIntent::Probe(origin))));
                        out.post(AppEvent::Answer(Answer::Boot(BootEvent::Probe(r))));
                    });
                } else {
                    return vec![BootEvent::Probe(Err("not a valid address".to_owned()))];
                }
            }
            BootIntent::PersistServer(origin) => {
                let r = Config::set_server_url(&self.paths, &origin)
                    .map(|_| ())
                    .map_err(|e| e.to_string());
                return vec![BootEvent::ServerPersisted(r)];
            }
            BootIntent::ProbeProvider => {
                if let Some(http) = self.http() {
                    let out = self.out.clone();
                    self.rt.spawn(async move {
                        let label = auth::oidc_probe(&http).await;
                        out.post(AppEvent::Answer(Answer::Boot(BootEvent::ProviderConfig(
                            label,
                        ))));
                    });
                }
            }
            BootIntent::SignIn { login, password } => self.spawn_first_factor(
                move |h| async move { auth::sign_in(&h, &login, &password).await },
                false,
            ),
            BootIntent::Register {
                login,
                password,
                admin_token,
            } => self.spawn_first_factor(
                move |h| async move { auth::register(&h, &login, &password, &admin_token).await },
                false,
            ),
            BootIntent::Totp { ticket, code } => self.spawn_first_factor(
                move |h| async move { auth::totp(&h, &ticket, &code).await },
                true,
            ),
            BootIntent::PairStart => {
                self.pair_cancel.store(false, Ordering::SeqCst);
                if let Some(http) = self.http() {
                    let out = self.out.clone();
                    self.rt.spawn(async move {
                        let r = auth::oidc_pair_start(&http).await;
                        let ev = match r {
                            Ok(s) => {
                                PAIRING
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .replace(s.clone());
                                Ok(s.auth_url)
                            }
                            Err(e) => Err(net_text(&out, &e, Some(BootIntent::PairStart))),
                        };
                        out.post(AppEvent::Answer(Answer::Boot(BootEvent::PairStarted(ev))));
                    });
                }
            }
            BootIntent::PairRun => {
                let start = PAIRING
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                if let (Some(http), Some(start)) = (self.http(), start) {
                    let (out, cancel) = (self.out.clone(), self.pair_cancel.clone());
                    self.rt.spawn(async move {
                        let end = match auth::oidc_pair_run(&http, &start, &cancel).await {
                            PollEnd::Done(t) => PairEnd::Token(t),
                            PollEnd::Failed(m) => PairEnd::Failed(m),
                            PollEnd::Cancelled => PairEnd::Cancelled,
                            PollEnd::TimedOut => PairEnd::TimedOut,
                        };
                        out.post(AppEvent::Answer(Answer::Boot(BootEvent::PairEnded(end))));
                    });
                }
            }
            BootIntent::PairCancel => self.pair_cancel.store(true, Ordering::SeqCst),
            BootIntent::OpenExternal(url) => {
                let _ = pa_platform::open_external(&url);
            }
            BootIntent::StoreToken(t) => {
                self.token.set(Some(t.clone()));
                return vec![BootEvent::TokenStored(pa_ui_boot::store_token(
                    &*self.platform.secrets,
                    &t,
                ))];
            }
            BootIntent::ClearToken => {
                pa_ui_boot::clear_token(&*self.platform.secrets);
                self.token.set(None);
            }
            BootIntent::Join => self.join_now(),
            BootIntent::SignOut => self.sign_out(false),
            BootIntent::ChangeServer => {
                self.sign_out(true);
                return vec![BootEvent::Start {
                    server: None,
                    has_token: false,
                }];
            }
            BootIntent::FallbackToDefaultZone => {
                self.remember_zone(pa_shared::consts::DEFAULT_ZONE);
            }
            BootIntent::Alert(text) => {
                self.modals_alert(&text);
            }
            BootIntent::Reload => return self.reload(),
            BootIntent::ToggleDevTools => {
                // No web inspector natively (DEV-BOOT-4): the perf overlay is the diagnostic.
                self.hud.toggle_perf();
            }
            BootIntent::Update(req) => self.update_request(req),
        }
        Vec::new()
    }

    fn spawn_first_factor<Fut>(&self, f: impl FnOnce(Http) -> Fut + Send + 'static, second: bool)
    where
        Fut: std::future::Future<Output = Result<SignInResult, pa_net::NetError>> + Send + 'static,
    {
        let Some(http) = self.http() else {
            self.post_boot(if second {
                BootEvent::Totp(Err("no server".to_owned()))
            } else {
                BootEvent::SignIn(Err("no server".to_owned()))
            });
            return;
        };
        let out = self.out.clone();
        self.rt.spawn(async move {
            // No retry: the intent carries a password or a code, which is not kept in a queue. The
            // dialog opens, and the person repeats the step once the certificate is accepted.
            let r = f(http).await.map_err(|e| net_text(&out, &e, None));
            out.post(AppEvent::Answer(Answer::Boot(if second {
                BootEvent::Totp(r)
            } else {
                BootEvent::SignIn(r)
            })));
        });
    }

    fn join_now(&mut self) {
        let zone = self
            .prefs
            .get_str(pref_keys::LAST_ZONE)
            .filter(|z| pa_shared::names::is_zone_id(z))
            .map_or_else(|| pa_shared::consts::DEFAULT_ZONE.to_owned(), str::to_owned);
        let arrive = self.arrive_zone.take().as_deref() == Some(zone.as_str());
        self.arcade_new_visit(&zone);
        self.call_new_visit();
        let intents = match &mut self.win {
            Some(r) => r.engine.begin_visit(&zone, arrive, None),
            None => Vec::new(),
        };
        self.run_scene_intents(intents);
    }

    fn sign_out(&mut self, clear_server: bool) {
        if let Some(r) = &mut self.win {
            r.engine.end_visit();
        }
        if let Some(http) = self.http() {
            self.rt.spawn(async move {
                let _ = auth::sign_out(&http).await;
            });
        }
        pa_ui_boot::clear_token(&*self.platform.secrets);
        self.token.set(None);
        if clear_server {
            let _ = Config::clear_server_url(&self.paths);
            self.origin = None;
        }
    }

    /// A session restart (replaces `reloadApp()`): the visit ends, what was saved is read again and
    /// the boot flow starts over; the window, the device and the text system stay.
    fn reload(&mut self) -> Vec<BootEvent> {
        if let Some(r) = &mut self.win {
            r.engine.end_visit();
        }
        let saved = Config::read(&self.paths).server_url;
        let token = pa_ui_boot::load_token(&*self.platform.secrets);
        self.token.set(token);
        vec![pa_ui_boot::start_event(saved, &*self.platform.secrets)]
    }

    fn remember_zone(&mut self, zone: &str) {
        self.prefs.set(
            pref_keys::LAST_ZONE,
            serde_json::Value::String(zone.to_owned()),
        );
        let _ = self.prefs.save_if_dirty(&self.paths);
    }

    /// Another modal of the application is up (ARCADE-12, ARCADE-51): any dialog of the modal
    /// stack (a television, a board, a confirmation, an alert), the portal picker, a certificate
    /// question, a call's kiosk dialog. The arcade's own picker and lobby are not counted; they
    /// are the thing being asked about.
    #[cfg_attr(not(feature = "webhost"), allow(dead_code))]
    pub(crate) fn other_modal_open(&self) -> bool {
        self.modals.is_open()
            || self
                .win
                .as_ref()
                .is_some_and(|r| r.engine.world.scene.view().portal_picker.is_some())
            || !self.trust_dialogs.is_empty()
            || self.voice_trust_open()
            || self.call_dialog_open()
    }

    pub(crate) fn modals_alert(&mut self, text: &str) {
        let m = pa_kit::dialogs::alert("pixel-agents", text, pa_kit::dialogs::outcome());
        self.modals.push(m);
    }

    // ---- scene intents ---------------------------------------------------------------------------

    /// Executes what the scene raised.
    pub(crate) fn run_scene_intents(&mut self, intents: Vec<SceneIntent>) {
        let mut follow: Vec<BootEvent> = Vec::new();
        // A chat line is stamped when it arrives, and the first ones arrive with the join, before
        // any frame of the world has told the HUD what time it is.
        if !intents.is_empty() {
            self.hud.now.epoch_ms = crate::window::epoch_ms();
        }
        for i in intents {
            if let Some(r) = &mut self.win {
                r.ui_dirty = true;
            }
            // A call owns what the scene raises about meeting rooms (call_host.rs).
            if self.call_filter(&i) {
                continue;
            }
            // The chrome that owns a dialog or a panel takes its intents first.
            if self.hud.on_scene_intent(&i, &mut self.modals) {
                continue;
            }
            if let Some(r) = &mut self.win {
                let handled = self.menus.on_scene_intent(&i, r.engine.world.scene.view());
                if let Some(menu_intents) = handled {
                    self.run_menu_intents(menu_intents);
                    continue;
                }
            }
            if route(&mut self.subsystems, &i) {
                self.flush_notes();
                continue;
            }
            match i {
                SceneIntent::Send(m) => {
                    if let Some(r) = &self.win {
                        r.engine.send(m);
                    }
                }
                SceneIntent::Status(s) => follow.push(BootEvent::Status(s)),
                SceneIntent::RememberZone(z) => self.remember_zone(&z),
                SceneIntent::Restart { zone, arrive } => {
                    self.remember_zone(&zone);
                    self.arrive_zone = arrive.then_some(zone);
                    follow.extend(self.reload());
                }
                SceneIntent::ProtocolMismatch { .. } => {
                    // The chip is raised by the viewer's own `Event::Viewer`, which carries the
                    // numbers; the scene's copy of the verdict is the same information.
                }
                SceneIntent::StateMismatch(what) => follow.push(BootEvent::Undecodable(what)),
                SceneIntent::Kicked => {}
                // The connection dropped: the boot chrome already shows the curtain (it heard
                // `Closed(ServerGone)`) and the session polls `/health` by itself; `ServerBack`
                // then restarts the visit (SCENE-07). Restarting here would overwrite the curtain
                // and re-join at once, in a loop, against a server that is down.
                SceneIntent::Reconnecting => {}
                SceneIntent::ReAuthenticate => {
                    follow.extend(self.reload());
                }
                SceneIntent::Reload => follow.extend(self.reload()),
                SceneIntent::SettingsApplied => {
                    if let Some(r) = &self.win {
                        let s = &r.engine.world.scene.view().settings;
                        self.subsystems
                            .apply_settings(s.sound_enabled, s.alert_volume);
                    }
                }
                SceneIntent::LayoutChanged | SceneIntent::RebuildStatics => {
                    if let Some(r) = &mut self.win {
                        r.engine
                            .world
                            .on_art_event(pa_assets::ArtEvent::TilesetsAdded);
                    }
                }
                SceneIntent::Open(pa_scene::DialogRequest::Alert(t)) => self.modals_alert(&t),
                // Chat and the rest were consumed above, or have nothing to execute here.
                _ => {}
            }
        }
        for e in follow {
            self.boot_event(e);
        }
    }

    fn flush_notes(&mut self) {
        let notes = std::mem::take(&mut self.subsystems.notes);
        for n in notes {
            self.say_status(&n);
        }
        for r in std::mem::take(&mut self.subsystems.requests) {
            match r {
                PanelRequest::TimeClock => self.open_time_clock(),
                PanelRequest::Matrix(dm) => self.matrix_toggle(dm.as_deref()),
                PanelRequest::Admin => self.open_admin_overlay(),
                PanelRequest::Arcade { col, row } => self.arcade_open(col, row),
                PanelRequest::ArcadeMsg(m) => self.arcade_message(&m),
                PanelRequest::Iframe(u) => self.arcade_iframe(&u),
            }
        }
    }

    // ---- what the views returned ------------------------------------------------------------------

    /// Executes what the egui frame collected.
    pub(crate) fn run_ui_intents(&mut self, ui: UiIntents) {
        for a in ui.boot {
            self.boot_event(BootEvent::Action(a.clone()));
            if let Action::Kit(k) = a {
                self.run_kit(k);
            }
        }
        for k in ui.kit {
            self.run_kit(k);
        }
        for i in ui.hud {
            self.run_hud_intent(i);
        }
        self.run_shell_intents(ui.shell);
        self.run_menu_intents(ui.menus);
        self.run_clock_intents(ui.clock);
        if ui.clock_close {
            self.close_time_clock();
        }
        self.run_admin_intents(ui.admin);
        self.run_arcade_intents(ui.arcade);
        self.run_voice_intents(ui.voice);
        self.run_call_intents(ui.call);
        self.run_editor_intents(ui.editor);
        self.run_matrix_intents(ui.matrix);
        self.settle_tray_question();
        self.settle_clock_confirm();
    }

    pub(crate) fn run_kit(&mut self, k: KitIntent) {
        match k {
            KitIntent::Copy(t) => {
                // One clipboard for the whole app: the window's (the one Ctrl+C in a text field
                // writes to), which on Wayland is tied to the window's own connection and works on
                // every compositor. The platform's is the fallback while no window exists.
                if let Some(r) = &mut self.win {
                    r.egui_state.set_clipboard_text(t);
                } else {
                    let _ = self.platform.clipboard.set_text(&t);
                }
            }
            KitIntent::OpenLink(u) => {
                let _ = pa_platform::open_external(&u);
            }
            KitIntent::RepaintAfter(ms) => {
                if let Some(r) = &mut self.win {
                    r.request_ui_repaint_after(std::time::Duration::from_millis(u64::from(ms)));
                }
            }
        }
    }

    fn run_hud_intent(&mut self, i: pa_ui_hud::Intent) {
        use pa_ui_hud::Intent as H;
        match i {
            H::Kit(k) => {
                self.run_kit(k);
            }
            H::Send(m) => self.send(m),
            H::Race(a) => {
                let intents = match &mut self.win {
                    Some(r) => r.engine.world.scene.race_action(a),
                    None => Vec::new(),
                };
                self.run_scene_intents(intents);
            }
            H::PortalGo(z) => {
                let intents = match &mut self.win {
                    Some(r) => r.engine.world.scene.portal_go(&z),
                    None => Vec::new(),
                };
                self.run_scene_intents(intents);
            }
            H::PortalCancel => {
                if let Some(r) = &mut self.win {
                    r.engine.world.scene.portal_cancel();
                }
            }
            H::TvUpload {
                ticket,
                header,
                packed,
            } => self.tv_upload(ticket, header, packed),
            H::TvClear { ticket, header } => self.tv_clear(ticket, header),
            H::PickTvFile => self.pick_tv_file(),
            H::ClosePaDialog => {
                pa_kit::close_pa_dialog(&mut self.modals);
            }
            H::OpenAdminSite => {
                self.subsystems.open_admin();
                self.flush_notes();
            }
            H::Reload => {
                let evs = self.reload();
                for e in evs {
                    self.boot_event(e);
                }
            }
            H::OpenMatrix(dm) => {
                self.subsystems.open_matrix(dm.as_deref());
                self.flush_notes();
            }
        }
    }

    pub(crate) fn send(&self, m: ClientMsg) {
        if let Some(r) = &self.win {
            r.engine.send(m);
        }
    }

    fn tv_upload(&mut self, ticket: String, header: String, packed: pa_media::tv::PackedTv) {
        let Some(http) = self.http() else { return };
        let out = self.out.clone();
        self.rt.spawn(async move {
            let r = pa_net::routes::tv::upload(&http, &ticket, packed.png, &header).await;
            if let Err(e) = &r {
                net_text(&out, e, None);
            }
            out.post(AppEvent::Answer(Answer::TvDone {
                clear: false,
                outcome: tv_outcome(r),
            }));
        });
    }

    fn tv_clear(&mut self, ticket: String, _header: String) {
        let Some(http) = self.http() else { return };
        let out = self.out.clone();
        self.rt.spawn(async move {
            let r = pa_net::routes::tv::clear(&http, &ticket).await;
            if let Err(e) = &r {
                net_text(&out, e, None);
            }
            out.post(AppEvent::Answer(Answer::TvDone {
                clear: true,
                outcome: tv_outcome(r),
            }));
        });
    }

    /// The television dialog asked for a picture file: the native chooser, then the packer on the
    /// blocking pool (a GIF decode must not stall the loop). The path is bounded before it is read
    /// (`pack_picture_file`, DEV-MEDIA-8).
    fn pick_tv_file(&mut self) {
        let Some(path) = self.platform.files.open(
            "Choose a picture",
            &[("Pictures", &["png", "gif", "jpg", "jpeg", "webp", "bmp"])],
        ) else {
            return;
        };
        let Some(tv) = self.hud.tv.as_ref() else {
            return;
        };
        if !tv.begin_pack() {
            return;
        }
        let mime = mime_of(&path);
        let out = self.out.clone();
        self.rt.spawn_blocking(move || {
            let r = pa_media::tv::pack_picture_file(&path, mime).map_err(|e| e.to_string());
            out.post(AppEvent::Answer(Answer::TvPacked(r)));
        });
    }

    pub(crate) fn run_menu_intents(&mut self, intents: Vec<pa_ui_menus::Intent>) {
        use pa_ui_menus::{BarAction, Intent as M};
        for i in intents {
            match i {
                M::Kit(k) => {
                    self.run_kit(k);
                }
                M::Send(m) => self.send(m),
                M::GoToZone(z) => {
                    let intents = match &mut self.win {
                        Some(r) => r.engine.world.scene.go_to_zone(&z),
                        None => Vec::new(),
                    };
                    self.run_scene_intents(intents);
                }
                M::CameraFollow(on) => {
                    let intents = match &mut self.win {
                        Some(r) => r.engine.world.scene.set_camera_follow(on),
                        None => Vec::new(),
                    };
                    self.run_scene_intents(intents);
                }
                M::CheckUpdates => self.spawn_check(Consumer::Settings),
                M::DownloadUpdate => self.spawn_download(Consumer::Settings),
                M::InstallUpdate => self.spawn_install(Consumer::Settings),
                M::LogOut => {
                    let evs = vec![BootEvent::SignOut];
                    for e in evs {
                        self.boot_event(e);
                    }
                }
                M::ChangeServer => self.boot_event(BootEvent::ChangeServerConfirmed),
                M::OpenAdmin => {
                    self.subsystems.open_admin();
                    self.flush_notes();
                }
                M::Bar(BarAction::UpdateChip) => {
                    self.boot_event(BootEvent::Action(Action::ChipClick));
                }
                M::Bar(BarAction::DevTools) => self.hud.toggle_perf(),
                M::Bar(BarAction::Close) => self.request_close(),
                M::Bar(BarAction::Matrix) => self.matrix_toggle(None),
                M::Bar(BarAction::Mic) => self.mic_button(),
                M::Bar(BarAction::Mumble) => self.voice_toggle_panel(),
                M::Account { method, path, body } => {
                    let Some(http) = self.http() else { continue };
                    let out = self.out.clone();
                    self.rt.spawn(async move {
                        let r =
                            pa_net::routes::admin::call(&http, method, &path, body.as_ref()).await;
                        out.post(AppEvent::Answer(Answer::Account {
                            path,
                            result: r.map_err(|e| net_text(&out, &e, None)),
                        }));
                    });
                }
                M::Status(s) => self.say_status(&s),
                M::RememberSkin(s) => {
                    match s {
                        Some(v) => {
                            self.prefs
                                .set(pref_keys::VIEWER_CHAR, serde_json::Value::String(v));
                        }
                        None => self.prefs.remove(pref_keys::VIEWER_CHAR),
                    }
                    let _ = self.prefs.save_if_dirty(&self.paths);
                }
                M::ArmArrivePick => {
                    let intents = match &mut self.win {
                        Some(r) => r.engine.world.scene.arm_arrival_pick(),
                        None => Vec::new(),
                    };
                    self.run_scene_intents(intents);
                }
                M::VolumeLocal(v) => {
                    let on = self
                        .win
                        .as_ref()
                        .is_none_or(|r| r.engine.world.scene.view().settings.sound_enabled);
                    self.subsystems.apply_settings(on, v);
                }
                // Panels whose owners are not wired yet.
                M::Admin(i) => self.run_admin_intents(vec![i]),
                M::SsoPoll {
                    device_code,
                    interval_ms,
                    expires_ms,
                } => {
                    let Some(http) = self.http() else { continue };
                    self.sso_cancel.store(false, Ordering::SeqCst);
                    let (out, cancel) = (self.out.clone(), self.sso_cancel.clone());
                    let start = pa_net::auth::PairingStart {
                        auth_url: String::new(),
                        device_code,
                        interval: std::time::Duration::from_millis(interval_ms.max(1000)),
                        expires_in: std::time::Duration::from_millis(expires_ms),
                        label: None,
                    };
                    self.rt.spawn(async move {
                        let end =
                            match pa_net::routes::account::sso_run(&http, &start, &cancel).await {
                                PollEnd::Done(()) => Some(pa_ui_menus::SsoEnd::Done),
                                PollEnd::Failed(m) => Some(pa_ui_menus::SsoEnd::Refused(m)),
                                PollEnd::TimedOut => Some(pa_ui_menus::SsoEnd::TimedOut),
                                // Cancelled by the person: the block already returned to its state.
                                PollEnd::Cancelled => None,
                            };
                        if let Some(end) = end {
                            out.post(AppEvent::Answer(Answer::Sso(end)));
                        }
                    });
                }
                M::SsoCancel => self.sso_cancel.store(true, Ordering::SeqCst),
                M::OpenAvatarCreator => self.open_avatar_creator(),
                M::OpenAvatarEditor => self.open_avatar_editor(),
                M::LeaveEditor(t) => self.editor_leave_for_menu(t),
            }
        }
    }

    fn request_close(&mut self) {
        match self.shell.on_close_requested() {
            pa_shell::CloseAction::Hide => self.hide_window(),
            pa_shell::CloseAction::Quit => self.quit_app(),
        }
    }

    /// The quit sequence (SHELL-08): the shell's intents (voice, Matrix and call shutdown, time
    /// tracking, tray, then `Quit`) are executed, whichever path asked for the quit.
    pub(crate) fn quit_app(&mut self) {
        let intents = self.shell.quit();
        self.run_shell_intents(intents);
    }

    // ---- the updater's three consumers ---------------------------------------------------------------

    fn update_request(&mut self, req: UpdateRequest) {
        match req {
            UpdateRequest::QuietCheck => self.spawn_check(Consumer::GateQuiet),
            UpdateRequest::Check => self.spawn_check(Consumer::Gate),
            UpdateRequest::Download => self.spawn_download(Consumer::Gate),
            UpdateRequest::Install => self.spawn_install(Consumer::Gate),
        }
    }

    fn spawn_check(&self, c: Consumer) {
        let (u, out) = (self.updater.clone(), self.out.clone());
        self.rt.spawn_blocking(move || {
            let r = u.check();
            out.post(AppEvent::Update(UpdateOutcome::Check(c, r)));
        });
    }

    fn spawn_download(&self, c: Consumer) {
        let (u, out) = (self.updater.clone(), self.out.clone());
        self.rt.spawn_blocking(move || {
            let r = u.download();
            out.post(AppEvent::Update(UpdateOutcome::Download(c, r)));
        });
    }

    fn spawn_install(&self, c: Consumer) {
        let (u, out) = (self.updater.clone(), self.out.clone());
        self.rt.spawn_blocking(move || {
            let r = u.install();
            out.post(AppEvent::Update(UpdateOutcome::Install(c, r)));
        });
    }

    /// The tray item "Check for updates…" (SHELL-31).
    pub(crate) fn tray_check_for_updates(&mut self) {
        let actions = self.tray_flow.start();
        self.run_tray_actions(actions);
    }

    fn run_tray_actions(&mut self, actions: Vec<TrayAction>) {
        for a in actions {
            match a {
                TrayAction::Check => self.spawn_check(Consumer::Tray),
                TrayAction::Download => self.spawn_download(Consumer::Tray),
                TrayAction::Install => self.spawn_install(Consumer::Tray),
                TrayAction::Show(b) => {
                    // A native box would be a second window; the kit's modal is the same words in
                    // the same look.
                    let text = format!("{}\n{}", b.message, b.detail);
                    if b.kind == crate::updater::BoxKind::Question {
                        // Two buttons, in the flow's own words; the answer is read by
                        // `settle_tray_question` and handed to `TrayFlow::on_answer`. Esc and a
                        // click outside are Cancel, which is the box's `cancel_id` ("Later").
                        let o = pa_kit::dialogs::outcome();
                        let opts = pa_kit::dialogs::DialogOpts {
                            ok_label: b.buttons.first().cloned(),
                            cancel_label: b.buttons.get(1).cloned(),
                            ..pa_kit::dialogs::DialogOpts::default()
                        };
                        self.modals.push(pa_kit::dialogs::build(
                            pa_kit::dialogs::DialogKind::Confirm,
                            "Updates",
                            &text,
                            opts,
                            o.clone(),
                        ));
                        self.tray_question = Some(o);
                    } else {
                        let m =
                            pa_kit::dialogs::alert("Updates", &text, pa_kit::dialogs::outcome());
                        self.modals.push(m);
                        self.tray_flow.on_installed();
                    }
                }
            }
        }
    }

    /// Reads the answer of the tray's "Update to <v>?" question once the modal wrote it, and hands
    /// it to the flow (SHELL-31). Without this the flow would stay in its asking stage and its
    /// re-entry guard would swallow every later click.
    pub(crate) fn settle_tray_question(&mut self) {
        let Some(o) = &self.tray_question else {
            return;
        };
        let written = o
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        // A modal that was dropped without answering (the stack was cleared) is "Later": the flow
        // must not wait for a dialog that no longer exists.
        let answer = match written {
            Some(a) => a,
            None if Arc::strong_count(o) == 1 => pa_kit::dialogs::DialogResult::Cancel,
            None => return,
        };
        self.tray_question = None;
        let index = usize::from(matches!(answer, pa_kit::dialogs::DialogResult::Cancel));
        let actions = self.tray_flow.on_answer(index);
        self.run_tray_actions(actions);
        if let Some(r) = &mut self.win {
            r.ui_dirty = true;
        }
    }

    /// An answer of the updater worker.
    pub(crate) fn on_update_outcome(&mut self, o: UpdateOutcome) {
        match o {
            UpdateOutcome::Event(e) => {
                if let UpdateEvent::Progress { percent, .. } = e {
                    let ev = pa_ui_menus::UpdateEvent::Progress(percent);
                    let m = self.menus.on_update_event(ev);
                    self.run_menu_intents(m);
                    self.boot_event(BootEvent::Update(pa_ui_boot::UpdateEvent::Progress(
                        percent,
                    )));
                }
            }
            UpdateOutcome::Check(c, status) => match c {
                Consumer::GateQuiet => {
                    self.boot_event(BootEvent::Update(crate::updater::gate_event(&status, true)))
                }
                Consumer::Gate => self.boot_event(BootEvent::Update(crate::updater::gate_event(
                    &status, false,
                ))),
                Consumer::Settings => {
                    let m = self
                        .menus
                        .on_update_event(crate::updater::settings_event(&status));
                    self.run_menu_intents(m);
                }
                Consumer::Tray => {
                    let a = self.tray_flow.on_check(status);
                    self.run_tray_actions(a);
                }
            },
            UpdateOutcome::Download(c, r) => self.on_download(c, r),
            UpdateOutcome::Install(c, r) => match r {
                Ok(path) => self.relaunch(&path),
                Err(e) => {
                    tracing::warn!("[updater] install failed: {e}");
                    let msg = format!("Update failed: {e}");
                    match c {
                        Consumer::Settings => {
                            let m = self
                                .menus
                                .on_update_event(pa_ui_menus::UpdateEvent::Failed(msg));
                            self.run_menu_intents(m);
                        }
                        Consumer::Gate | Consumer::GateQuiet => {
                            self.boot_event(BootEvent::Update(pa_ui_boot::UpdateEvent::Failed(
                                msg,
                            )));
                        }
                        Consumer::Tray => self.tray_flow.on_failure(),
                    }
                }
            },
        }
    }

    fn on_download(&mut self, c: Consumer, r: DownloadResult) {
        match c {
            Consumer::Settings => {
                let m = self
                    .menus
                    .on_update_event(pa_ui_menus::UpdateEvent::Downloaded {
                        ok: r.ok,
                        error: r.error,
                    });
                self.run_menu_intents(m);
            }
            Consumer::Gate | Consumer::GateQuiet => {
                let ev = if r.ok {
                    pa_ui_boot::UpdateEvent::Downloaded
                } else {
                    pa_ui_boot::UpdateEvent::DownloadFailed(r.error)
                };
                self.boot_event(BootEvent::Update(ev));
            }
            Consumer::Tray => {
                let a = self.tray_flow.on_download(r);
                self.run_tray_actions(a);
            }
        }
    }

    /// Install is done; quit through the shell's sequence (close-to-tray cannot swallow it: U6) and
    /// start the new file.
    fn relaunch(&mut self, path: &PathBuf) {
        self.quit_app();
        if let Err(e) = std::process::Command::new(path).spawn() {
            tracing::warn!("[updater] could not start {}: {e}", path.display());
        }
        self.quit = true;
    }

    /// An answer from a worker.
    pub(crate) fn on_answer(&mut self, a: Answer) {
        if let Some(r) = &mut self.win {
            r.ui_dirty = true;
        }
        match a {
            Answer::Boot(e) => self.boot_event(e),
            Answer::TvPacked(r) => {
                let intents = match (&self.hud.tv, r) {
                    (Some(tv), Ok(p)) => tv.packed(Ok(p)),
                    (Some(tv), Err(e)) => tv.packed(Err(pa_media::MediaError::Decode(e))),
                    _ => Vec::new(),
                };
                for i in intents {
                    self.run_hud_intent(i);
                }
            }
            Answer::TvDone { clear, outcome } => {
                if let Some(tv) = &self.hud.tv {
                    if clear {
                        tv.clear_done(outcome);
                    } else {
                        tv.upload_done(outcome);
                    }
                }
            }
            Answer::Account { path, result } => {
                let r = result.map_err(pa_net::NetError::Transport);
                let m = self.menus.on_account_reply(&path, r);
                self.run_menu_intents(m);
            }
            Answer::Note(t) => self.say_status(&t),
            Answer::Untrusted { prompt, retry } => self.begin_trust(prompt, retry),
            Answer::Clock(a) => self.on_clock_answer(a),
            Answer::Arcade(a) => self.on_arcade_answer(a),
            Answer::Sso(end) => {
                let m = self.menus.on_sso_end(end);
                self.run_menu_intents(m);
            }
            Answer::Admin { id, result } => self.on_admin_answer(id, result),
            Answer::Voice(v) => self.on_voice_answer(v),
            Answer::Audio(e) => self.on_audio_event(e),
            Answer::Call(c) => self.on_call_answer(c),
            Answer::Editor(e) => self.on_editor_answer(e),
            Answer::Matrix(m) => self.on_matrix_answer(m),
        }
    }
}

/// The text of a failed HTTP call, and, when the failure was an untrusted certificate, the request
/// for the TOFU dialog (SHELL-60): every HTTP path goes through here, because the verifier refuses
/// the handshake on all of them and only a decision of the person can let the next one through.
/// `retry` is run again after an accept.
pub(crate) fn net_text(
    out: &Outbox<AppEvent>,
    e: &pa_net::NetError,
    retry: Option<BootIntent>,
) -> String {
    if let Some(p) = e.trust_prompt() {
        out.post(AppEvent::Answer(Answer::Untrusted {
            prompt: p.clone(),
            retry,
        }));
    }
    e.to_string()
}

/// How a television call ended, in the dialog's words (a refusal carries the server's text).
fn tv_outcome(r: Result<(), pa_net::NetError>) -> pa_ui_hud::tv_dialog::Outcome {
    use pa_ui_hud::tv_dialog::Outcome;
    match r {
        Ok(()) => Outcome::Ok,
        Err(pa_net::NetError::Status { status, reason }) => Outcome::Refused {
            error: Some(reason).filter(|r| !r.is_empty()),
            status,
        },
        Err(e) => Outcome::Failed(Some(e.to_string())),
    }
}

/// The pairing the last `PairStart` produced, for `PairRun` (one pairing at a time).
static PAIRING: std::sync::Mutex<Option<pa_net::auth::PairingStart>> = std::sync::Mutex::new(None);

fn mime_of(p: &std::path::Path) -> &'static str {
    match p
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        _ => "application/octet-stream",
    }
}

// ---- the shell: tray, window policy, trust ------------------------------------------------------------

impl App {
    /// The tray exists after the window and never gates it (shell.md 4.1): the menu is built once
    /// here, and the poll starts only if there is a host to poll.
    pub(crate) fn tray_start(&mut self) {
        let menu = self.shell.current_tray_menu();
        self.platform.tray.set_menu(menu);
        // One timer serves the tray's queue, the notifier's click and a second launch's request to
        // reveal this window: none of the three can wake the loop on its own (DEV-APP-7).
        self.tray_poll_at = Some(std::time::Instant::now() + TRAY_POLL);
    }

    /// A macOS Dock click (SHELL-09): reveal like any other activation. Not gated by the tray
    /// poll cadence, because the request itself woke the loop.
    pub(crate) fn poll_dock(&mut self) {
        if pa_platform::dock::take() {
            let i = self.shell.on_activate();
            self.run_shell_intents(i);
        }
    }

    /// Drains what the tray and the notifier queued (the loop cannot be woken by either).
    pub(crate) fn poll_tray(&mut self, now: std::time::Instant) {
        if self.tray_poll_at.is_none_or(|t| now < t) {
            return;
        }
        self.tray_poll_at = Some(now + TRAY_POLL);
        self.poll_voice_hotkeys();
        let events = self.platform.tray.events();
        for e in events {
            let i = self.shell.on_tray_event(&e);
            self.run_shell_intents(i);
        }
        if self
            .instance_guard
            .as_ref()
            .is_some_and(pa_platform::InstanceGuard::take_reveal_request)
        {
            let i = self.shell.second_instance();
            self.run_shell_intents(i);
        }
        if self.platform.notifier.take_clicked() {
            let i = self.shell.notification_clicked();
            self.run_shell_intents(i);
        }
    }

    /// Executes what the shell decided (window policy, tray, badge, notification, quit).
    pub(crate) fn run_shell_intents(&mut self, intents: Vec<pa_shell::Intent>) {
        use pa_shell::Intent as S;
        for i in intents {
            match i {
                S::Kit(k) => self.run_kit(k),
                S::CreateWindow => {}
                S::Restore => {
                    if let Some(r) = &self.win {
                        r.window.set_minimized(false);
                    }
                }
                S::Show => {
                    if let Some(r) = &self.win {
                        r.window.set_visible(true);
                        // The Wayland hide minimised it; undo that where the compositor allows.
                        r.window.set_minimized(false);
                    }
                    self.shell.window_visible(true);
                }
                S::Focus => {
                    if let Some(r) = &self.win {
                        r.window.focus_window();
                    }
                }
                S::Hide => {
                    self.hide_window();
                }
                S::ShutdownTimeTracking => {
                    #[cfg(test)]
                    self.shutdown_log.push("time_tracking");
                    if let Some(c) = &self.clock {
                        c.handle.shutdown();
                    }
                }
                S::ShutdownVoice => {
                    #[cfg(test)]
                    self.shutdown_log.push("voice");
                    self.matrix_shutdown();
                    self.call_shutdown();
                    self.voice_shutdown();
                }
                S::DestroyTray => {
                    // The trait has no destroy; the icon goes with the process. Leave it empty.
                    self.platform.tray.set_menu(Vec::new());
                    self.platform.tray.set_unread(0);
                }
                S::Quit => self.quit = true,
                S::TrustAccepted { host, fingerprint } => {
                    self.tls.trust.accept(&host, &fingerprint);
                }
                S::TrayMenu(items) => self.platform.tray.set_menu(items),
                S::TrayUnread(n) => self.platform.tray.set_unread(n),
                S::Badge(n) => self.platform.badge.set_count(n),
                S::Notify {
                    title,
                    body,
                    silent,
                } => {
                    let _ = self
                        .platform
                        .notifier
                        .notify_ext(&title, &body, None, silent);
                }
                S::OpenExternal(u) => {
                    let _ = pa_platform::open_external(&u);
                }
                S::ToggleMic => self.voice_toggle_mic(),
                S::ToggleDeafen => self.voice_toggle_deafen(),
                S::CheckForUpdates => self.tray_check_for_updates(),
                S::Reload => {
                    for e in self.reload() {
                        self.boot_event(e);
                    }
                }
                S::ToggleDevTools => self.hud.toggle_perf(),
            }
        }
    }

    /// A join that failed on an untrusted certificate becomes the TOFU dialog (SHELL-16); an accept
    /// restarts the visit, a decline leaves the failure on the status line and is not remembered
    /// (SHELL-60).
    pub(crate) fn settle_trust(&mut self) {
        let failure = self
            .win
            .as_ref()
            .and_then(|r| match &r.engine.verdicts.join_failure {
                Some(pa_net::JoinFailure::Untrusted(p)) => Some(p.clone()),
                _ => None,
            });
        if failure.is_none() {
            // A new attempt began: a declined certificate asks again (SHELL-60, no negative cache).
            self.prompted = None;
        }
        if let Some(p) = failure
            && self.prompted.as_ref() != Some(&p)
        {
            self.prompted = Some(p.clone());
            if let pa_shell::Begin::Show(d) = self.trust_prompts.begin(&self.tls.trust, p, "server")
            {
                self.trust_dialogs.push(*d);
                if let Some(r) = &mut self.win {
                    r.ui_dirty = true;
                }
            }
        }
        let mut reload = false;
        let mut again: Vec<BootIntent> = Vec::new();
        let mut i = 0;
        while i < self.trust_dialogs.len() {
            if self.trust_dialogs[i].pending() {
                i += 1;
                continue;
            }
            let d = self.trust_dialogs.remove(i);
            let accepted = self
                .tls
                .trust
                .is_trusted(&d.prompt.host, &d.prompt.fingerprint);
            self.trust_prompts
                .settle(&self.tls.trust, &d.prompt, accepted);
            // A join that failed on this certificate restarts the visit; an HTTP call repeats
            // itself (a restart would throw away what was typed on the connection screen).
            if accepted
                && self
                    .prompted
                    .as_ref()
                    .is_some_and(|p| same_cert(p, &d.prompt))
            {
                reload = true;
            }
            self.trust_retries.retain(|(p, r)| {
                if !same_cert(p, &d.prompt) {
                    return true;
                }
                if accepted && let Some(r) = r {
                    again.push(r.clone());
                }
                false
            });
        }
        if reload {
            self.prompted = None;
            for e in self.reload() {
                self.boot_event(e);
            }
        } else {
            self.run_retries(again);
        }
    }

    /// An HTTP call failed on an untrusted certificate (SHELL-60): open the TOFU dialog unless one
    /// is open for the same certificate, and remember what to repeat on an accept.
    pub(crate) fn begin_trust(&mut self, p: pa_net::tls::TrustPrompt, retry: Option<BootIntent>) {
        match self
            .trust_prompts
            .begin(&self.tls.trust, p.clone(), "server")
        {
            pa_shell::Begin::AlreadyTrusted => self.run_retries(retry.into_iter().collect()),
            pa_shell::Begin::Joined => self.trust_retries.push((p, retry)),
            pa_shell::Begin::Show(d) => {
                self.trust_dialogs.push(*d);
                self.trust_retries.push((p, retry));
                if let Some(r) = &mut self.win {
                    r.ui_dirty = true;
                }
            }
        }
    }

    fn run_retries(&mut self, intents: Vec<BootIntent>) {
        for i in intents {
            for e in self.run_boot_intent(i) {
                self.boot_event(e);
            }
        }
    }
}

fn same_cert(a: &pa_net::tls::TrustPrompt, b: &pa_net::tls::TrustPrompt) -> bool {
    a.host == b.host && a.fingerprint == b.fingerprint
}

/// How often the tray's queue, the notifier and the single-instance socket are looked at.
const TRAY_POLL: std::time::Duration = std::time::Duration::from_secs(1);

#[cfg(test)]
mod parity_round1;
#[cfg(test)]
mod tests;
