//! The winit application (D1): the window, the surface, and the loop that sleeps.
//!
//! `ControlFlow::WaitUntil(next_deadline)` is the whole scheduler: nothing here polls. A wake comes
//! from one of four places and does only what it must:
//!
//! * a **user event** (the mailbox's waker): drain it, apply it, maybe draw;
//! * a **window event**: input goes to egui first and to the world only if egui did not take it;
//! * the **deadline** the scheduler computed (a pose frame, a furniture frame, an interpolation
//!   step while something still visibly moves, egui's own repaint request, the backpressure check);
//! * a **redraw request**, which is what presents: blit the world, replay or run egui, present.
//!
//! A hidden window arms nothing (D10): the platform's occlusion where it reports one, and redraw
//! backpressure where it does not (Wayland, Windows). While hidden, patches are applied at 4 Hz.
//!
//! This file is the part of the client that cannot be run without a display, which is why the
//! decisions it makes live elsewhere and are tested there: `sched` (backpressure, coalescing),
//! `egui_layer` (run versus replay), `world` (what draws, when to wake), `exec` (what an intent
//! does). What is left here is plumbing between winit and those, and it is reported as
//! **unverified until a windowed run** (OPEN.md).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use pa_kit::ModalStack;
use pa_motion::idle::WakeSource;
use pa_net::SharedToken;
use pa_platform::{AppPaths, Platform};
use pa_scene::{FocusState, InputEvent, Mods, SceneIntent};
use pa_shell::{Prefs, Shell};
use pa_ui_boot::BootController;
use pa_ui_hud::HudState;
use pa_ui_menus::MenuState;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::PhysicalKey;
use winit::window::{Window, WindowId};

use crate::egui_layer::{EguiLayer, run_needed};
use crate::engine::Engine;
use crate::events::{Mailbox, Outbox};
use crate::exit;
use crate::gpuworld::GpuWorld;
use crate::sched::{Backpressure, Coalescer, Gate, earliest, gate};
use crate::session::AppEvent;
use crate::tlsconf::Tls;
use crate::updater::{TrayFlow, Updater};
use crate::world::World;

/// The only user event: "the mailbox has something".
#[derive(Debug, Clone, Copy)]
pub struct Wake;

/// The window title (D27).
pub const TITLE: &str = "pixel-agents \u{b7} MetroCity";

/// The application id (SHELL-59): Wayland `app_id`, X11 `WM_CLASS`, and what the AppImage
/// desktop file's `StartupWMClass` must equal.
pub const APP_ID: &str = pa_platform::identity::APP_ID;

/// The window icon's source art (the Electron build's own icon).
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// Decode [`ICON_PNG`] to the RGBA winit wants. `None` only if the committed art is broken.
fn icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some((rgba, info.width, info.height))
}

/// Everything that identifies the window to the desktop: title, app id, icon.
fn window_attributes() -> winit::window::WindowAttributes {
    let mut attrs = Window::default_attributes()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(1400.0, 813.0))
        .with_min_inner_size(LogicalSize::new(480.0, 320.0));
    if let Some((rgba, w, h)) = icon_rgba()
        && let Ok(icon) = winit::window::Icon::from_rgba(rgba, w, h)
    {
        attrs = attrs.with_window_icon(Some(icon));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};
        attrs = WindowAttributesExtWayland::with_name(attrs, APP_ID, APP_ID);
        attrs = WindowAttributesExtX11::with_name(attrs, APP_ID, APP_ID);
    }
    attrs
}

/// Swapchain format: the two formats every backend guarantees; the blit compensates for sRGB.
const SURFACE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// Everything that exists once there is a window.
pub struct Running {
    pub(crate) window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub(crate) engine: Engine,
    pub(crate) layer: EguiLayer,
    pub(crate) egui_state: egui_winit::State,
    pub(crate) bp: Backpressure,
    coalescer: Coalescer,
    ui_input: bool,
    pub(crate) ui_dirty: bool,
    egui_due: Option<Instant>,
    was_hidden: bool,
    redraw_wanted: bool,
    cursor: Option<(f64, f64)>,
    mods: Mods,
    guard: crate::guard::FrameGuard,
    pub(crate) perf: crate::perf::PerfMeter,
    /// The widths (CSS px) of the left and right dock the world was last sized for: the world is
    /// what remains between them (the dock layout contract of pa-kit).
    pub(crate) world_dock: (f32, f32),
}

impl Running {
    /// egui asked (a kit widget) for a repaint after `d`: it becomes the next egui deadline.
    pub(crate) fn request_ui_repaint_after(&mut self, d: Duration) {
        let at = Instant::now() + d;
        self.egui_due = Some(self.egui_due.map_or(at, |t| t.min(at)));
    }
}

/// The application.
pub struct App {
    pub(crate) rt: tokio::runtime::Runtime,
    pub(crate) out: Outbox<AppEvent>,
    pub(crate) mailbox: Mailbox<AppEvent>,
    pub(crate) paths: AppPaths,
    pub(crate) platform: Platform,
    pub(crate) shell: Shell,
    pub(crate) tls: Tls,
    pub(crate) token: SharedToken,
    pub(crate) origin: Option<String>,
    pub(crate) boot: BootController,
    pub(crate) hud: HudState,
    pub(crate) menus: MenuState,
    pub(crate) modals: ModalStack,
    pub(crate) prefs: Prefs,
    pub(crate) updater: Arc<Updater>,
    pub(crate) tray_flow: TrayFlow,
    /// The open "Update to <v>?" question of the tray flow, and where its answer lands (SHELL-31).
    pub(crate) tray_question: Option<pa_kit::dialogs::Outcome>,
    /// The time clock: service, panel, open flag (UI-87).
    pub(crate) clock: Option<crate::timeclock::TimeClock>,
    /// The "Disconnect?" confirmation of the clock panel, and where its answer lands.
    pub(crate) clock_confirm: Option<pa_kit::dialogs::Outcome>,
    /// The last status the clock reported to the room; sent by the engine's presence now and after
    /// every join (WIRE-31).
    pub(crate) reported_work_status: Option<String>,
    /// The arcade and in-world web pages (the `webhost` feature).
    pub(crate) arcade_host: crate::arcade_host::Host,
    /// The admin overlay, while it is open.
    pub(crate) admin: Option<pa_admin::AdminState>,
    /// Mumble voice: service, panel, preferences.
    #[cfg_attr(not(feature = "voice"), allow(dead_code))]
    pub(crate) voice: crate::voice::VoiceHost,
    /// Calls: the controller, the windows and the media engine.
    #[cfg_attr(not(feature = "conference"), allow(dead_code))]
    pub(crate) call: crate::call_host::CallHost,
    /// The Matrix client: session, models, panel.
    #[cfg_attr(not(feature = "matrix"), allow(dead_code))]
    pub(crate) matrix: crate::matrix_host::MatrixHost,
    /// The character, pet and avatar editors and the Assets popover.
    pub(crate) editors: crate::editor_host::EditorHost,
    /// The two side docks (left Matrix, right Mumble).
    pub(crate) dock: pa_kit::Dock,
    pub(crate) pair_cancel: Arc<AtomicBool>,
    /// Stops the Settings panel's SSO link poll (its own flag: it must not cancel a sign-in pairing).
    pub(crate) sso_cancel: Arc<AtomicBool>,
    pub(crate) win: Option<Running>,
    pub(crate) code: u8,
    pub(crate) quit: bool,
    /// [`App::on_exit`] has run: it installs a downloaded update, so it must not run twice.
    exited: bool,
    /// Test-only record of the quit steps that ran.
    #[cfg(test)]
    pub(crate) shutdown_log: Vec<&'static str>,
    pub(crate) subsystems: crate::exec::AppSubsystems,
    pub(crate) arrive_zone: Option<String>,
    pub(crate) trust_prompts: pa_shell::TrustPrompts,
    pub(crate) trust_dialogs: Vec<pa_shell::TrustDialog>,
    /// What to run again when the certificate of a failed HTTP call is accepted (SHELL-60). One
    /// entry per call that failed on trust; dropped when its dialog settles.
    pub(crate) trust_retries: Vec<(pa_net::tls::TrustPrompt, Option<pa_ui_boot::Intent>)>,
    pub(crate) prompted: Option<pa_net::tls::TrustPrompt>,
    pub(crate) tray_poll_at: Option<Instant>,
    gl: bool,
    pub(crate) instance_guard: Option<pa_platform::InstanceGuard>,
}

/// Opens the window and runs until it closes. Returns the process exit code.
pub fn run(gl: bool, perf: bool) -> u8 {
    let Ok(paths) = AppPaths::resolve() else {
        crate::say("no per-user data directory");
        return exit::USAGE;
    };
    // SHELL-03: one instance per data directory; a second launch reveals the first and exits.
    let guard = match pa_platform::SingleInstance::acquire(&paths) {
        Ok(pa_platform::SingleInstance::Primary(g)) => Some(g),
        Ok(pa_platform::SingleInstance::Secondary) => return exit::OK,
        Err(e) => {
            crate::say(&format!("single-instance lock: {e}"));
            None
        }
    };
    let Ok(rt) = crate::session::build_runtime() else {
        crate::say("no tokio runtime");
        return exit::RENDER;
    };
    // The main thread stays in the runtime's context for as long as the loop runs. Everything
    // the loop calls is synchronous, and some of it starts a task with a bare `tokio::spawn`
    // (the Matrix models do, on sign-in and on opening a room): without a context on this thread
    // that is a panic, "there is no reactor running", and it took the application down. Entering
    // is not blocking: `block_on` and blocking calls stay allowed on this thread.
    let runtime_context = rt.handle().clone();
    let _in_runtime = runtime_context.enter();
    let event_loop = match EventLoop::<Wake>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            crate::say(&format!("no event loop: {e}"));
            return exit::RENDER;
        }
    };
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy: EventLoopProxy<Wake> = event_loop.create_proxy();
    let waker: crate::events::Waker = Arc::new(move || {
        let _ = proxy.send_event(Wake);
    });
    pa_platform::dock::set_waker(Arc::clone(&waker));
    let (mailbox, out) = Mailbox::<AppEvent>::new(waker);
    let updater = crate::exec::make_updater(&out);
    match crate::resources::Resources::locate() {
        Some(r) => {
            let missing = r.missing();
            if !missing.is_empty() {
                tracing::warn!(
                    "the resource bundle at {} lacks {missing:?}",
                    r.root().display()
                );
            }
        }
        None => {
            tracing::warn!("no resource bundle found next to the binary (PIXEL_NATIVE_RESOURCES)")
        }
    }
    let mut app = App::new(
        rt,
        out,
        mailbox,
        paths,
        Platform::native(),
        updater,
        gl,
        guard,
    );
    app.hud.perf = perf || crate::perf::env_wants_overlay();
    let ran = event_loop.run_app(&mut app);
    // Normally a no-op: `exiting` already did it, while the display connection was still open.
    app.on_exit();
    if let Err(e) = ran {
        crate::say(&format!("event loop: {e}"));
        return exit::RENDER;
    }
    app.code
}

/// Local `HH:MM` of an epoch time in the system zone (DEV-HUD-5: the chat crate has no zone data).
fn local_hhmm(epoch_ms: f64) -> (u32, u32) {
    let ts =
        jiff::Timestamp::from_millisecond(epoch_ms as i64).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let z = ts.to_zoned_datetime(jiff::tz::TimeZone::system());
    (z.hour() as u32, z.minute() as u32)
}

/// The keys that paste: Ctrl+V (Cmd+V on macOS), Shift+Insert and a keyboard's own Paste key.
/// By the LOGICAL key, as egui-winit decides it, so it is `V` on every layout.
fn is_paste_key(event: &winit::event::KeyEvent, mods: Mods) -> bool {
    use winit::keyboard::{Key, NamedKey};
    let command = if cfg!(target_os = "macos") {
        mods.meta
    } else {
        mods.ctrl
    };
    match &event.logical_key {
        Key::Named(NamedKey::Paste) => true,
        Key::Named(NamedKey::Insert) => mods.shift && !command && !mods.alt,
        Key::Character(c) => command && !mods.alt && c.eq_ignore_ascii_case("v"),
        _ => false,
    }
}

pub(crate) fn epoch_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

impl App {
    /// An application with no window yet. The window loop builds it with the native platform; the
    /// tests of the executor build it with [`Platform::null`] and drive the same methods the loop
    /// does (there is no windowed test environment here: OPEN-APP-1).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        rt: tokio::runtime::Runtime,
        out: Outbox<AppEvent>,
        mailbox: Mailbox<AppEvent>,
        paths: AppPaths,
        platform: Platform,
        updater: Arc<Updater>,
        gl: bool,
        instance_guard: Option<pa_platform::InstanceGuard>,
    ) -> App {
        let shell = Shell::new(&platform, paths.clone());
        let tls = crate::tlsconf::open(&paths.data_dir);
        let subsystem_out = out.clone();
        let mut app = App {
            rt,
            out,
            mailbox,
            platform,
            shell,
            tls,
            token: SharedToken::new(),
            origin: None,
            boot: BootController::new(),
            hud: HudState::default(),
            menus: MenuState::default(),
            modals: ModalStack::default(),
            prefs: Prefs::load(&paths),
            updater,
            tray_flow: TrayFlow::new(env!("CARGO_PKG_VERSION")),
            tray_question: None,
            clock: None,
            clock_confirm: None,
            reported_work_status: None,
            admin: None,
            voice: crate::voice::VoiceHost::new(Some(&paths.data_dir)),
            call: crate::call_host::CallHost::new(),
            editors: crate::editor_host::EditorHost::default(),
            matrix: crate::matrix_host::MatrixHost::new(),
            dock: pa_kit::Dock::default(),
            arcade_host: crate::arcade_host::Host::new(),
            pair_cancel: Arc::new(AtomicBool::new(false)),
            sso_cancel: Arc::new(AtomicBool::new(false)),
            paths,
            win: None,
            code: exit::OK,
            quit: false,
            exited: false,
            #[cfg(test)]
            shutdown_log: Vec::new(),
            subsystems: crate::exec::AppSubsystems::with_outbox(subsystem_out),
            arrive_zone: None,
            trust_prompts: pa_shell::TrustPrompts::default(),
            trust_dialogs: Vec::new(),
            trust_retries: Vec::new(),
            prompted: None,
            tray_poll_at: None,
            gl,
            instance_guard,
        };
        app.menus.bar.desktop = true;
        app.menus.bar.mumble_supported = cfg!(feature = "voice");
        app.menus.bar.matrix_ready = false;
        app.hud.chat.local_hhmm = local_hhmm;
        app
    }

    fn create_running(&mut self, el: &ActiveEventLoop) -> Result<Running, String> {
        let window = Arc::new(
            el.create_window(window_attributes())
                .map_err(|e| e.to_string())?,
        );
        // File choosers are dialogs of this window, not windows of their own.
        pa_platform::set_dialog_parent(window.clone());
        let backend = if self.gl {
            pa_render::BackendChoice::Gl
        } else {
            pa_render::BackendChoice::Primary
        };
        let mut desc =
            wgpu::InstanceDescriptor::new_with_display_handle(Box::new(el.owned_display_handle()));
        desc.backends = if self.gl {
            wgpu::Backends::GL
        } else {
            wgpu::Backends::VULKAN | wgpu::Backends::METAL | wgpu::Backends::DX12
        };
        let instance = wgpu::Instance::new(desc);
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| e.to_string())?;
        let gpu =
            pa_render::Gpu::for_surface(&instance, &surface, backend).map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let scale = window.scale_factor();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: SURFACE_FORMAT,
            color_space: Default::default(),
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
        };
        surface.configure(&gpu.device, &config);
        let (cw, ch) = css_size(size.width, size.height, scale);
        let layer = EguiLayer::new(&gpu, SURFACE_FORMAT, crate::egui_layer::text_system(true));
        let started = Instant::now();
        let world_gpu = GpuWorld::from_gpu(gpu, cw, ch, Some(SURFACE_FORMAT));
        let world = World::new(world_gpu, layer.text.clone(), "uponu", (cw, ch), started);
        let cache = crate::session::art_cache(&self.paths.data_dir, "pending", "anonymous");
        let mut engine = Engine::new(
            world,
            self.rt.handle().clone(),
            self.out.clone(),
            cache,
            "uponu",
        );
        // One `pa-mem` thread for the process; it lives on `engine.upkeep` with the world.
        engine.upkeep = Some(pa_platform::memory::spawn_upkeep());
        engine.world.upkeep = engine.upkeep.clone();
        let egui_state = egui_winit::State::new(
            layer.ctx.clone(),
            egui::ViewportId::ROOT,
            &el.owned_display_handle(),
            Some(scale as f32),
            window.theme(),
            Some(gpu_max_texture(&engine)),
        );
        self.shell.window_created();
        Ok(Running {
            window,
            surface,
            config,
            engine,
            layer,
            egui_state,
            bp: Backpressure::new(),
            coalescer: Coalescer::new(),
            ui_input: false,
            ui_dirty: true,
            perf: crate::perf::PerfMeter::default(),
            egui_due: None,
            was_hidden: false,
            redraw_wanted: true,
            cursor: None,
            mods: Mods::default(),
            guard: crate::guard::FrameGuard::new(),
            world_dock: (0.0, 0.0),
        })
    }

    /// SHELL-02 / D26: carries the Electron client's settings over, once, before the boot flow reads
    /// what was saved. The Electron directory is only read.
    fn import_electron_profile(&mut self) {
        let Some(dir) = pa_platform::AppPaths::electron_user_data(
            pa_platform::paths::HostOs::current(),
            &|k| std::env::var_os(k),
        ) else {
            return;
        };
        let tt_secrets: Arc<dyn pa_platform::SecretStore> =
            Arc::new(pa_platform::KeyringSecretStore::new());
        if let Some(done) = crate::import::import_once(
            &self.paths,
            &dir,
            &pa_platform::import::SystemKeys,
            &*self.platform.secrets,
            tt_secrets,
            &self.tls.trust,
        ) {
            crate::say(&format!("imported the Electron settings: {done:?}"));
        }
    }

    fn on_exit(&mut self) {
        if std::mem::replace(&mut self.exited, true) {
            return;
        }
        // An exit that no quit path announced still shuts the services down (SHELL-08).
        if !self.shell.quitting() {
            self.quit_app();
        }
        if let Some(path) = self.updater.on_quit() {
            crate::say(&format!(
                "installed the downloaded update at {}",
                path.display()
            ));
        }
        self.arcade_shutdown();
        if let Some(r) = &mut self.win {
            r.engine.end_visit();
        }
    }

    /// Drains the mailbox: engine events, updater answers, boot answers.
    fn pump(&mut self, now: Instant) {
        let events = self.mailbox.drain();
        if events.is_empty() {
            return;
        }
        let mut intents: Vec<SceneIntent> = Vec::new();
        for ev in events {
            match ev {
                AppEvent::Update(o) => self.on_update_outcome(o),
                AppEvent::Answer(a) => self.on_answer(a),
                ev => {
                    let marks_ui =
                        matches!(&ev, AppEvent::Loading { .. } | AppEvent::LoadingDone { .. });
                    // The call controller reads a room message BEFORE the scene does (it owns the
                    // meeting-room flow, call_host.rs).
                    let message = match &ev {
                        AppEvent::Session {
                            ev: pa_net::SessionEvent::Message(m),
                            ..
                        } => Some(m.clone()),
                        _ => None,
                    };
                    if let Some(m) = &message {
                        self.call_on_server_msg(m);
                    }
                    if let Some(r) = &mut self.win {
                        let before = (
                            r.engine.verdicts.joined,
                            r.engine.verdicts.join_failure.clone(),
                            r.engine.verdicts.closed.clone(),
                        );
                        let is_msg = matches!(
                            &ev,
                            AppEvent::Session {
                                ev: pa_net::SessionEvent::Message(_),
                                ..
                            }
                        );
                        intents.extend(r.engine.handle(ev, now));
                        let after = (
                            r.engine.verdicts.joined,
                            r.engine.verdicts.join_failure.clone(),
                            r.engine.verdicts.closed.clone(),
                        );
                        if marks_ui || is_msg || before != after {
                            r.ui_dirty = true;
                        }
                    }
                    if message.is_some() {
                        self.call_sync_scene();
                    }
                    self.forward_engine_changes();
                }
            }
        }
        self.run_scene_intents(intents);
    }

    /// The control flow for the next wait.
    fn next_flow(&mut self, now: Instant) -> ControlFlow {
        let Some(r) = &mut self.win else {
            return ControlFlow::Wait;
        };
        let hidden = r.bp.check(now);
        let egui_delay = r.egui_due.map(|t| t.saturating_duration_since(now));
        let mut next =
            r.engine
                .world
                .next_deadline(now, hidden, if hidden { None } else { egui_delay });
        next = earliest(next, r.bp.deadline());
        // The tray reports clicks into a queue nothing can wake us from: while a tray host is
        // present it is looked at once a second (DEV-APP-7). No tray, no timer.
        if let Some(t) = self.tray_poll_at {
            next = earliest(next, Some(t));
        }
        if let Some(t) = self.voice_deadline() {
            next = earliest(next, Some(t));
        }
        if let Some(t) = self.call_deadline() {
            next = earliest(next, Some(t));
        }
        // A cabinet's save deadline, its close grace and the connect poll of a helper that has not
        // answered yet.
        if let Some(ms) = self.arcade_host.next_deadline_ms() {
            next = earliest(next, Some(crate::exec::instant_of_ms(ms)));
        }
        match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        }
    }

    fn wake_cycle(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        let mut hidden_before = false;
        if let Some(r) = &mut self.win {
            match gate(&mut r.bp, &mut r.coalescer, now) {
                Gate::Defer(at) => {
                    el.set_control_flow(ControlFlow::WaitUntil(at));
                    return;
                }
                Gate::Run { hidden } => hidden_before = hidden,
            }
        }
        self.poll_dock();
        self.poll_tray(now);
        self.pump(now);
        self.settle_trust();
        self.settle_tray_question();
        self.settle_clock_confirm();
        self.poll_arcade();
        self.sync_arcade_modal();
        self.settle_voice_trust();
        self.settle_matrix_dialogs();
        self.matrix_follow_identity();
        let focused = attention_focus(&self.shell, self.win.is_some(), hidden_before);
        self.matrix_sync_attention(focused);
        self.poll_voice_alerts();
        if self.quit {
            el.exit();
            return;
        }
        let mut intents = Vec::new();
        let mut want_present = false;
        if let Some(r) = &mut self.win {
            if hidden_before != r.was_hidden {
                r.was_hidden = hidden_before;
                if hidden_before {
                    intents.extend(r.engine.world.on_window_hidden());
                } else {
                    r.engine.world.lp.show();
                    r.engine.world.mark_dirty();
                    r.redraw_wanted = true;
                }
            }
            if !hidden_before {
                let world = &mut r.engine.world;
                let t = Instant::now();
                if let Some(rep) = r.guard.run("frame", || world.frame(now, &mut intents)) {
                    want_present |= rep.drew;
                    if rep.drew {
                        r.perf.on_draw(now, t.elapsed().as_secs_f64() * 1000.0);
                    }
                }
            }
            if self.hud.perf {
                let w = &r.engine.world;
                let (drawn, total) = w.gpu.renderer.cull_counts();
                let st = w.art.stats();
                let pages = w.gpu.pages.borrow();
                let counts = crate::perf::WorldCounts {
                    characters: w.scene.view().characters.len() as u32,
                    textures: (pages.texture_count() + pages.page_count()) as u32,
                    pages: st.pages as u32,
                    frames: st.frames as u32,
                    drawn,
                    total,
                    state: w.lp.idle.state(),
                    errors: r.guard.failures() as u32,
                };
                drop(pages);
                let n = r.perf.numbers(now, &counts);
                if n != self.hud.perf_numbers {
                    self.hud.perf_numbers = n;
                    r.ui_dirty = true;
                }
            }
            let egui_due = r.egui_due.is_some_and(|t| now >= t);
            want_present |= r.ui_input || r.ui_dirty || egui_due || r.redraw_wanted;
            if want_present && !hidden_before {
                r.window.request_redraw();
                r.bp.redraw_requested(now);
            }
        }
        self.run_scene_intents(intents);
        let flow = self.next_flow(Instant::now());
        el.set_control_flow(flow);
    }
}

fn gpu_max_texture(engine: &Engine) -> usize {
    engine
        .world
        .gpu
        .gpu
        .device
        .limits()
        .max_texture_dimension_2d as usize
}

/// The part of the window the game has between two docks of `dl` and `dr` pixels (never empty).
pub fn game_column(screen: egui::Rect, dl: f32, dr: f32) -> egui::Rect {
    let left = (screen.left() + dl).min(screen.right() - 1.0);
    let right = (screen.right() - dr).max(left + 1.0);
    egui::Rect::from_min_max(
        egui::pos2(left, screen.top()),
        egui::pos2(right, screen.bottom()),
    )
}

/// The world's width between two docks of `dl` and `dr` CSS pixels in a window `cw` wide (never 0).
pub fn world_width(cw: u32, dl: f32, dr: f32) -> u32 {
    ((cw as f32 - dl - dr).round().max(1.0)) as u32
}

/// The world's size in CSS pixels for a window of `w` x `h` physical pixels.
pub fn css_size(w: u32, h: u32, scale: f64) -> (u32, u32) {
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (
        ((f64::from(w) / s).round() as u32).max(1),
        ((f64::from(h) / s).round() as u32).max(1),
    )
}

/// The accelerator (canonical form, `Ctrl+Shift+M`) a physical key with these modifiers stands for,
/// by the grammar of mumble.md 3.11: the key from the PHYSICAL code (`KeyM` is `M`, `Digit5` is `5`,
/// `ArrowUp` is `Up`), the modifiers in the canonical order. `None` for a key outside the grammar or
/// a combination it forbids (a bare letter, `Shift+letter`): those never match a stored hotkey.
pub fn key_accelerator(code: winit::keyboard::KeyCode, mods: Mods) -> Option<String> {
    let debug = format!("{code:?}");
    let key = match debug.as_str() {
        "ArrowUp" => "Up".to_owned(),
        "ArrowDown" => "Down".to_owned(),
        "ArrowLeft" => "Left".to_owned(),
        "ArrowRight" => "Right".to_owned(),
        d => d
            .strip_prefix("Key")
            .or_else(|| d.strip_prefix("Digit"))
            .unwrap_or(d)
            .to_owned(),
    };
    let mut text = String::new();
    for (on, name) in [
        (mods.ctrl, "Ctrl"),
        (mods.alt, "Alt"),
        (mods.shift, "Shift"),
        (mods.meta, "Super"),
    ] {
        if on {
            text.push_str(name);
            text.push('+');
        }
    }
    text.push_str(&key);
    pa_platform::accelerator::parse(&text).map(|a| pa_platform::accelerator::format(&a))
}

/// A winit physical key as the scene's `KeyboardEvent.code` name. winit's `KeyCode` variants are
/// named after the W3C codes (`KeyW`, `ArrowUp`, `Space`, `F8`), so `Debug` is the name.
pub fn key_code_name(k: PhysicalKey) -> Option<String> {
    match k {
        PhysicalKey::Code(c) => Some(format!("{c:?}")),
        PhysicalKey::Unidentified(_) => None,
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        pa_platform::dock::install();
        if self.win.is_some() {
            return;
        }
        match self.create_running(el) {
            Ok(r) => {
                self.win = Some(r);
                self.tray_start();
                self.import_electron_profile();
                self.start_time_clock(Arc::new(pa_platform::KeyringSecretStore::new()));
                self.send_reported_work_status();
                if self.voice_configured() {
                    self.voice_start();
                }
                self.boot_start();
                // After the boot flow has read the saved server (its TLS settings are the
                // session's), and without waiting for that server to answer.
                self.matrix_start_stored();
                self.wake_cycle(el);
            }
            Err(e) => {
                crate::say(&format!("could not create the window: {e}"));
                self.code = exit::RENDER;
                el.exit();
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, _: Wake) {
        self.wake_cycle(el);
    }

    /// The last call with the event loop alive, and therefore the last moment the window state
    /// may be dropped. `run_app` consumes the loop, so after it returns the Wayland connection is
    /// closed — but `egui_winit::State` holds a smithay clipboard built on that display as a
    /// BORROWED pointer, and dropping it joins a worker that destroys its proxies on it. Doing
    /// that after the loop is gone was a segfault inside `wl_proxy_destroy` on every quit that
    /// reached it (2026-12-17). So the exit work runs here, and `Running` goes with it.
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.on_exit();
        self.win = None;
    }

    fn new_events(&mut self, el: &ActiveEventLoop, cause: winit::event::StartCause) {
        // The deadline fired: run a cycle. (A user event or a window event runs its own.)
        if matches!(cause, winit::event::StartCause::ResumeTimeReached { .. }) {
            self.wake_cycle(el);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        let now = Instant::now();
        let mut intents: Vec<SceneIntent> = Vec::new();
        let mut redraw = false;
        let arcade_kb = self.arcade_host.keyboard_blocked();
        let mut hotkey: Option<crate::voice::HotkeyAction> = None;
        // A paste of a picture or of copied files into the Matrix message box is taken HERE,
        // before egui sees the key: egui's own paste is text only, and with a picture on the
        // clipboard it would do nothing at all.
        if let WindowEvent::KeyboardInput { event, .. } = &ev
            && event.state == ElementState::Pressed
            && !event.repeat
            && self
                .win
                .as_ref()
                .is_some_and(|r| is_paste_key(event, r.mods))
            && self.matrix_paste_attachment()
        {
            if let Some(r) = &mut self.win {
                r.ui_dirty = true;
            }
            self.wake_cycle(el);
            return;
        }
        {
            let Some(r) = &mut self.win else { return };
            let resp = r.egui_state.on_window_event(&r.window, &ev);
            if resp.repaint {
                r.ui_input = true;
            }
            let scale = r.window.scale_factor();
            let over_ui =
                r.layer.ctx.is_pointer_over_egui() || r.layer.ctx.egui_wants_pointer_input();
            let kb_ui = r.layer.ctx.egui_wants_keyboard_input();
            r.engine.world.scene.set_focus(FocusState {
                text_field: kb_ui,
                arcade_open: arcade_kb,
                ..FocusState::default()
            });
            match &ev {
                WindowEvent::CloseRequested => {
                    self.on_close_requested(el);
                    return;
                }
                WindowEvent::Resized(size) => {
                    r.bp.set_minimised(size.width == 0 || size.height == 0);
                    if size.width > 0 && size.height > 0 {
                        r.config.width = size.width;
                        r.config.height = size.height;
                        r.surface
                            .configure(&r.engine.world.gpu.gpu.device, &r.config);
                        let (cw, ch) = css_size(size.width, size.height, scale);
                        let (dl, dr) = r.world_dock;
                        r.engine.world.resize(world_width(cw, dl, dr), ch);
                        r.ui_dirty = true;
                        redraw = true;
                    }
                }
                WindowEvent::ScaleFactorChanged { .. } => {
                    let size = r.window.inner_size();
                    let (cw, ch) = css_size(size.width, size.height, r.window.scale_factor());
                    let (dl, dr) = r.world_dock;
                    r.engine.world.resize(world_width(cw, dl, dr), ch);
                    r.ui_dirty = true;
                    redraw = true;
                }
                WindowEvent::Occluded(o) => {
                    note_occluded(&mut self.shell, *o);
                    r.bp.set_occluded(*o);
                    if !*o {
                        redraw = true;
                    }
                }
                WindowEvent::Focused(f) => {
                    self.shell.window_focused(*f);
                    r.bp.proof_of_life();
                    if *f {
                        r.engine.world.lp.wake_from(WakeSource::WindowFocus);
                    } else {
                        intents.extend(r.engine.world.on_input(
                            InputEvent::Blur,
                            WakeSource::WindowFocus,
                            now,
                        ));
                    }
                    redraw = true;
                }
                WindowEvent::RedrawRequested => {
                    self.redraw(now);
                    let flow = self.next_flow(Instant::now());
                    el.set_control_flow(flow);
                    return;
                }
                WindowEvent::CursorMoved { position, .. } => {
                    r.bp.proof_of_life();
                    let (x, y) = (position.x / scale, position.y / scale);
                    r.cursor = Some((x, y));
                    let x = x - f64::from(r.world_dock.0);
                    if !over_ui {
                        intents.extend(r.engine.world.on_input(
                            InputEvent::PointerMove { x, y },
                            WakeSource::CanvasPointerMove,
                            now,
                        ));
                    } else {
                        intents.extend(r.engine.world.on_input(
                            InputEvent::PointerLeave,
                            WakeSource::CanvasPointerMove,
                            now,
                        ));
                    }
                }
                WindowEvent::CursorLeft { .. } => {
                    r.cursor = None;
                    intents.extend(r.engine.world.on_input(
                        InputEvent::PointerLeave,
                        WakeSource::CanvasPointerMove,
                        now,
                    ));
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    r.bp.proof_of_life();
                    let b = match button {
                        MouseButton::Left => 0,
                        MouseButton::Middle => 1,
                        MouseButton::Right => 2,
                        _ => 3,
                    };
                    if let Some((x, y)) = r.cursor
                        && !(over_ui || resp.consumed)
                    {
                        let x = x - f64::from(r.world_dock.0);
                        let ev = match state {
                            ElementState::Pressed => InputEvent::PointerDown { x, y, button: b },
                            ElementState::Released => InputEvent::PointerUp {
                                x,
                                y,
                                button: b,
                                click_count: 0,
                            },
                        };
                        intents.extend(r.engine.world.on_input(ev, WakeSource::PointerDown, now));
                    }
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    r.bp.proof_of_life();
                    let (dx, dy) = match delta {
                        MouseScrollDelta::LineDelta(x, y) => {
                            (-f64::from(*x) * 100.0, -f64::from(*y) * 100.0)
                        }
                        MouseScrollDelta::PixelDelta(p) => (-p.x / scale, -p.y / scale),
                    };
                    if let Some((x, y)) = r.cursor
                        && !(over_ui || resp.consumed)
                    {
                        let x = x - f64::from(r.world_dock.0);
                        intents.extend(r.engine.world.on_input(
                            InputEvent::Wheel { x, y, dx, dy },
                            WakeSource::Wheel,
                            now,
                        ));
                    }
                }
                WindowEvent::ModifiersChanged(m) => {
                    let s = m.state();
                    r.mods = Mods {
                        ctrl: s.control_key(),
                        meta: s.super_key(),
                        alt: s.alt_key(),
                        shift: s.shift_key(),
                    };
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    r.bp.proof_of_life();
                    // MUMBLE-47: a stored hotkey the OS did not take works while this window has
                    // focus. Repeats and editable targets are skipped; a match is taken (the
                    // TypeScript's `preventDefault`), so the world never sees it.
                    if event.state == ElementState::Pressed
                        && !event.repeat
                        && !(kb_ui || resp.consumed || arcade_kb)
                        && let PhysicalKey::Code(c) = event.physical_key
                        && let Some(acc) = key_accelerator(c, r.mods)
                        && let Some(a) = self.voice.fallback_hit(&acc)
                    {
                        hotkey = Some(a);
                    } else if let Some(code) = key_code_name(event.physical_key)
                        && !(kb_ui || resp.consumed)
                    {
                        let ev = match event.state {
                            ElementState::Pressed => InputEvent::KeyDown {
                                code,
                                repeat: event.repeat,
                                mods: r.mods,
                            },
                            ElementState::Released => InputEvent::KeyUp(code),
                        };
                        intents.extend(r.engine.world.on_input(ev, WakeSource::KeyDown, now));
                    }
                }
                _ => {}
            }
            if redraw {
                r.redraw_wanted = true;
            }
        }
        if let Some(a) = hotkey {
            self.run_hotkey_action(a);
        }
        self.run_scene_intents(intents);
        self.wake_cycle(el);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.quit {
            el.exit();
        }
    }
}

/// What hiding the window to the tray takes on this windowing system. winit's `set_visible(false)`
/// is a documented no-op on Wayland (a client cannot unmap its own toplevel there), so a hide that
/// only called it did nothing visible while the shell model said "hidden" (SHELL-07, DEV-APP-26).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HidePlan {
    pub set_invisible: bool,
    pub minimise: bool,
}

pub(crate) fn hide_plan(wayland: bool) -> HidePlan {
    HidePlan {
        set_invisible: true,
        // The honest fallback on Wayland: minimise, which every compositor honours.
        minimise: wayland,
    }
}

fn is_wayland(window: &Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    matches!(
        window.window_handle().map(|h| h.as_raw()),
        Ok(RawWindowHandle::Wayland(_))
    )
}

/// Hides `window` the way the platform allows.
pub(crate) fn hide_to_tray(window: &Window) {
    let plan = hide_plan(is_wayland(window));
    if plan.set_invisible {
        window.set_visible(false);
    }
    if plan.minimise {
        window.set_minimized(true);
    }
}

/// An occlusion report is the shell model's "minimised" (SHELL-54): covered or minimised, the
/// reader is not looking, and the model's focus follows.
fn note_occluded(shell: &mut Shell, occluded: bool) {
    shell.window_minimized(occluded);
}

/// SHELL-54: whether the Matrix notifier sees the app as focused, from the shell model.
fn attention_focus(shell: &Shell, has_window: bool, hidden_before: bool) -> bool {
    has_window && shell.app_focused() && !hidden_before
}

impl App {
    /// Hides the window and tells the shell model, always both (a hide that skips the model leaves
    /// the tray menu and the render policy believing the window is shown).
    pub(crate) fn hide_window(&mut self) {
        if let Some(r) = &self.win {
            hide_to_tray(&r.window);
        }
        self.shell.window_visible(false);
    }

    fn on_close_requested(&mut self, el: &ActiveEventLoop) {
        match self.shell.on_close_requested() {
            pa_shell::CloseAction::Hide => {
                self.hide_window();
            }
            pa_shell::CloseAction::Quit => {
                self.quit_app();
                el.exit();
            }
        }
    }

    /// One presented frame: the world is already in its offscreen target; blit it, then run egui
    /// when something asked it to and replay otherwise.
    fn redraw(&mut self, now: Instant) {
        let Some(mut r) = self.win.take() else { return };
        r.bp.redraw_delivered();
        r.redraw_wanted = false;
        let frame = match r.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                r.surface
                    .configure(&r.engine.world.gpu.gpu.device, &r.config);
                r.redraw_wanted = true;
                self.win = Some(r);
                return;
            }
            _ => {
                self.win = Some(r);
                return;
            }
        };
        let gpu = r.engine.world.gpu.gpu.clone();
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let egui_due = r.egui_due.is_some_and(|t| now >= t);
        let need = run_needed(r.ui_input, r.ui_dirty, egui_due, !r.layer.has_run());
        let size_px = [r.config.width, r.config.height];
        let ppp = r.window.scale_factor() as f32;
        if need {
            let raw = r.egui_state.take_egui_input(&r.window);
            let mut ui_intents = UiIntents::default();
            // The UI closure borrows the App's state; the Running is taken out so both can be.
            let out = {
                let view_scene = r.engine.world.scene.view();
                let art = &r.engine.world.art;
                let layer = &mut r.layer;
                // UI-79: a panic in the chrome skips this frame's chrome, not the process.
                r.guard
                    .run("chrome", || {
                        layer.run(&gpu, raw, size_px, ppp, |ctx| {
                            self.draw_ui(ctx, view_scene, art, &mut ui_intents)
                        })
                    })
                    .unwrap_or_default()
            };
            r.egui_state.handle_platform_output(&r.window, out.platform);
            r.egui_due = out.repaint_delay.map(|d| now + d);
            r.ui_input = false;
            r.ui_dirty = false;
            self.win = Some(r);
            self.run_ui_intents(ui_intents);
            r = self.win.take().expect("restored above");
        }
        // The docks decide how much of the window the world gets: it is drawn at that size and
        // blitted between them. A change of width is a resize of the world, drawn next cycle.
        let css_w = f64::from(r.config.width) / f64::from(ppp);
        let css_h = f64::from(r.config.height) / f64::from(ppp);
        let (dl, dr) = self.dock.effective(css_w as f32);
        if (dl, dr) != r.world_dock {
            r.world_dock = (dl, dr);
            r.engine.world.resize(
                world_width(css_w.round() as u32, dl, dr),
                css_h.round() as u32,
            );
            r.redraw_wanted = true;
            r.ui_dirty = true;
        }
        let rect = (dl > 0.0 || dr > 0.0).then(|| {
            let (w, _) = r.engine.world.size();
            let x = (f64::from(dl) * f64::from(ppp)).round() as u32;
            let width = ((f64::from(w) * f64::from(ppp)).round() as u32)
                .min(r.config.width.saturating_sub(x));
            (x, 0, width, r.config.height)
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pa-app frame"),
            });
        r.engine
            .world
            .gpu
            .renderer
            .blit_to(&gpu, &mut encoder, &view, rect);
        r.layer.paint(&gpu, &mut encoder, &view, need);
        gpu.queue.submit(Some(encoder.finish()));
        r.window.pre_present_notify();
        gpu.queue.present(frame);
        self.win = Some(r);
    }
}

/// What the UI closure collected.
#[derive(Default)]
pub struct UiIntents {
    pub(crate) boot: Vec<pa_ui_boot::Action>,
    pub(crate) hud: Vec<pa_ui_hud::Intent>,
    pub(crate) menus: Vec<pa_ui_menus::Intent>,
    pub(crate) kit: Vec<pa_kit::KitIntent>,
    pub(crate) shell: Vec<pa_shell::Intent>,
    pub(crate) clock: Vec<pa_shell::timetracking::PanelIntent>,
    pub(crate) clock_close: bool,
    pub(crate) admin: Vec<pa_admin::Intent>,
    pub(crate) arcade: crate::arcade_host::Intents,
    pub(crate) voice: crate::voice::Intents,
    pub(crate) call: crate::call_host::Intents,
    pub(crate) editor: crate::editor_host::Intents,
    pub(crate) matrix: crate::matrix_host::Intents,
}

impl App {
    /// Tells the HUD where the docked windows are: the strip, the chat and the online list stand
    /// at the inner edge of the left window (`left: calc(0.5rem + var(--pa-dock-l))`) and are no
    /// wider than the room between the two (`--pa-hud-gap`). Without it they stood at the screen
    /// edge, UNDER the Matrix window, which is how the chat and the online list went missing
    /// whenever Matrix was open. The race HUD takes both edges for the same reason. Returns whether
    /// anything changed.
    pub(crate) fn place_hud(&mut self, window_width: f32) -> bool {
        let (dl, dr) = self.dock.effective(window_width);
        let gap = pa_kit::hud_gap(window_width, dl, dr, 0.0);
        let changed = self.hud.dock_l != dl || self.hud.dock_r != dr || self.hud.hud_gap != gap;
        self.hud.dock_l = dl;
        self.hud.dock_r = dr;
        self.hud.hud_gap = gap;
        changed
    }

    /// The boot screens. The loading overlay and the reconnect curtain cover the game column and
    /// not the docked windows: Matrix and Mumble do not depend on the game server, so they stay
    /// usable while it is down. They used to be handed the whole window, which put a click-eating
    /// layer over both docks for as long as the server was away.
    pub(crate) fn show_boot(&mut self, ctx: &egui::Context) -> Vec<pa_ui_boot::Action> {
        let screen = ctx.content_rect();
        let (dl, dr) = self.dock.effective(screen.width());
        pa_ui_boot::views::show(ctx, &mut self.boot, game_column(screen, dl, dr))
    }

    /// The chrome of one egui frame: the boot screens always, and the in-world chrome once the
    /// world is shown. Views are pure; what they ask for comes back in `out`.
    fn draw_ui(
        &mut self,
        ctx: &egui::Context,
        view: &pa_scene::SceneView,
        art: &pa_assets::ArtStore,
        out: &mut UiIntents,
    ) {
        let screen = ctx.content_rect();
        out.boot.extend(self.show_boot(ctx));
        if self.boot.screen == pa_ui_boot::Screen::World {
            self.hud.now = pa_ui_hud::chat::Now {
                mono_ms: 0.0,
                epoch_ms: epoch_ms(),
            };
            self.menus.exempt.clear();
            self.place_hud(screen.width());
            out.hud
                .extend(pa_ui_hud::Hud::show(ctx, view, &mut self.hud));
            self.menus.bar.update_chip = self.boot.chip.visible().then(|| self.boot.chip.label());
            self.refresh_skin_thumbs(ctx, view, art);
            out.menus
                .extend(pa_ui_menus::TopBar::show(ctx, view, &mut self.menus));
        }
        if let Some(c) = &mut self.clock
            && c.open
        {
            // The original's `mkPanel('Time Clock', 'right')`: the skin's popover under the bar,
            // not a stock egui window.
            let (intents, closed) =
                pa_shell::timetracking::views::clock_popover(ctx, &mut c.panel, epoch_ms() as i64);
            out.clock.extend(intents);
            out.clock_close |= closed;
        }
        if let Some(a) = &mut self.admin {
            out.admin.extend(pa_admin::AdminOverlay::show(ctx, a));
        }
        out.arcade.extend(self.show_arcade(ctx));
        let mut dock = self.dock;
        // Each host draws its own side and reports a drag of its grip.
        dock.dragging = false;
        out.matrix.extend(self.show_matrix_dock(ctx, &mut dock));
        out.voice.extend(self.show_voice_dock(ctx, &mut dock));
        out.voice.extend(self.show_audio_popover(ctx));
        self.dock = dock;
        let (dl, dr) = dock.effective(screen.width());
        self.menus.bar.dock_l = dl;
        self.menus.bar.dock_r = dr;
        // The HUD was placed before the docks were drawn (they are drawn above it): a window that
        // opened, closed or was dragged in this frame moves the corner panels in the next one.
        if self.place_hud(screen.width()) {
            ctx.request_repaint();
        }
        self.show_voice_trust(ctx);
        out.call.extend(self.show_calls(ctx));
        out.editor.extend(self.show_editors(ctx, view, art));
        let mut kit = Vec::new();
        let _closed = self.modals.show(ctx, &mut kit);
        out.kit.extend(kit);
        for d in &mut self.trust_dialogs {
            if let Some(i) = d.show(ctx) {
                out.shell.extend(i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shell_59_window_has_app_id_and_an_icon() {
        assert_eq!(super::APP_ID, "org.pixelagents.native");
        let (rgba, w, h) = super::icon_rgba().expect("bundled icon decodes");
        assert!(w > 0 && h > 0 && rgba.len() == (w * h * 4) as usize);
        assert!(rgba.chunks(4).any(|p| p[3] > 0), "icon is not blank");
        let attrs = super::window_attributes();
        assert!(attrs.window_icon.is_some(), "no window icon set");
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let dbg = format!("{attrs:?}");
            assert!(
                dbg.contains(super::APP_ID),
                "app_id/WM_CLASS not set: {dbg}"
            );
        }
    }

    #[test]
    fn shell_07_hiding_minimises_on_wayland_where_set_visible_is_a_no_op() {
        assert!(super::hide_plan(true).minimise);
        assert!(!super::hide_plan(false).minimise);
        assert!(super::hide_plan(false).set_invisible && super::hide_plan(true).set_invisible);
    }

    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn shell_54_focus_and_occlusion_reach_the_shell_model_and_the_matrix_attention() {
        let dir = std::env::temp_dir().join(format!("pa-app-focus-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut shell = Shell::new(&pa_platform::Platform::null(), AppPaths::at(&dir));
        shell.window_created();
        assert!(attention_focus(&shell, true, false));
        // Focus lost: the model says so, and the notifier stops suppressing.
        shell.window_focused(false);
        assert!(!attention_focus(&shell, true, false));
        shell.window_focused(true);
        assert!(attention_focus(&shell, true, false));
        // Covered or minimised.
        note_occluded(&mut shell, true);
        assert!(!shell.app_focused());
        note_occluded(&mut shell, false);
        shell.window_focused(true);
        assert!(attention_focus(&shell, true, false));
        assert!(!attention_focus(&shell, true, true), "gated hidden");
        assert!(!attention_focus(&shell, false, false), "no window");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_world_is_drawn_at_css_pixel_size() {
        assert_eq!(css_size(2800, 1626, 2.0), (1400, 813));
        assert_eq!(css_size(1400, 813, 1.0), (1400, 813));
        // A fractional scale rounds, and a degenerate window never reaches zero or NaN.
        assert_eq!(css_size(1500, 900, 1.5), (1000, 600));
        assert_eq!(css_size(0, 0, 1.0), (1, 1));
        assert_eq!(css_size(100, 100, f64::NAN), (100, 100));
        assert_eq!(css_size(100, 100, 0.0), (100, 100));
    }

    #[test]
    fn mumble_47_a_pressed_key_is_read_as_the_stored_accelerator_form() {
        let none = Mods::default();
        let m = |ctrl, alt, shift, meta| Mods {
            ctrl,
            alt,
            shift,
            meta,
        };
        // Physical keys, modifiers in the canonical order whatever order they were typed in.
        assert_eq!(
            key_accelerator(KeyCode::KeyM, m(true, false, true, false)).as_deref(),
            Some("Ctrl+Shift+M")
        );
        assert_eq!(
            key_accelerator(KeyCode::Digit5, m(false, true, false, false)).as_deref(),
            Some("Alt+5")
        );
        assert_eq!(
            key_accelerator(KeyCode::ArrowUp, m(true, false, false, false)).as_deref(),
            Some("Ctrl+Up")
        );
        assert_eq!(
            key_accelerator(KeyCode::KeyK, m(true, true, true, true)).as_deref(),
            Some("Ctrl+Alt+Shift+Super+K")
        );
        // An F key stands alone; a bare letter, or Shift and a letter, would swallow typing.
        assert_eq!(key_accelerator(KeyCode::F9, none).as_deref(), Some("F9"));
        assert_eq!(key_accelerator(KeyCode::KeyM, none), None);
        assert_eq!(
            key_accelerator(KeyCode::KeyM, m(false, false, true, false)),
            None
        );
        // Outside the grammar.
        assert_eq!(
            key_accelerator(KeyCode::Enter, m(true, false, false, false)),
            None
        );
        assert_eq!(
            key_accelerator(KeyCode::Tab, m(true, false, false, false)),
            None
        );
    }

    #[test]
    fn keys_reach_the_scene_under_their_keyboard_event_code_names() {
        for (k, name) in [
            (KeyCode::KeyW, "KeyW"),
            (KeyCode::ArrowUp, "ArrowUp"),
            (KeyCode::Space, "Space"),
            (KeyCode::F8, "F8"),
            (KeyCode::Digit1, "Digit1"),
            (KeyCode::Enter, "Enter"),
            (KeyCode::Escape, "Escape"),
        ] {
            assert_eq!(key_code_name(PhysicalKey::Code(k)).as_deref(), Some(name));
        }
        assert_eq!(
            key_code_name(PhysicalKey::Unidentified(
                winit::keyboard::NativeKeyCode::Unidentified
            )),
            None
        );
    }
}
