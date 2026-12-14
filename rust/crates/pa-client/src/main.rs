//! The Bevy client — one code base for the desktop and the browser (WASM).
//!
//! A renderer, as the Phaser client is (invariant 2): it draws what the server replicates and sends
//! intent. The zone map and the catalog arrive once per join as messages; pawns arrive as replicated
//! entities whose position is interpolated between server updates.
//!
//! One port: art, connect tokens and the game socket (`/ws`) all live on the server's base URL —
//! on the desktop the server picked on the boot screen (remembered; `PIXEL_RS_URL` overrides), in
//! the browser the page's own origin. Signing in: the session cookie in the browser (the server's
//! `/login` page), a bearer on the desktop from its sign-in screen ([`boot`]).

// A packaged Windows build is a GUI program: without this every start opens a console window
// beside the game. Debug builds keep the console for their logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
mod boot;
#[cfg(not(target_arch = "wasm32"))]
mod gamma;
mod net;
mod perf;
#[cfg(not(target_arch = "wasm32"))]
mod probe;
#[cfg(not(target_arch = "wasm32"))]
mod probe_dump;
#[cfg(not(target_arch = "wasm32"))]
mod stats;

use bevy::prelude::*;
use bevy::window::WindowResolution;
use lightyear::prelude::client::ClientPlugins;
use pa_client_core::Endpoints;

fn main() {
    // Very first, before any thread exists: glibc tunables and an environment variable.
    #[cfg(not(target_arch = "wasm32"))]
    pa_mem::early_process_setup();
    // Two TLS stacks are linked (the asset fetcher's and the socket's), each bringing a different
    // crypto backend, so rustls cannot pick one by itself.
    #[cfg(not(target_arch = "wasm32"))]
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    #[cfg(not(target_arch = "wasm32"))]
    let (endpoints, bearer, phase, boot) = desktop_start();
    #[cfg(target_arch = "wasm32")]
    let (endpoints, bearer, phase) = (Endpoints::resolve(), None, pa_client_core::app::AppPhase::World);
    let mut app = App::new();
    app.insert_resource(phase);
    pa_client_core::server_io::register(
        &mut app,
        pa_client_core::server_io::ServerAccess {
            base: endpoints.http.clone(),
            bearer,
        },
    );
    let default_plugins = DefaultPlugins;
    // Native: pools sized to need. The default is one compute thread per core (8 here) plus 4 IO and
    // 4 async; with single-threaded schedules only `par_iter` still fans out to the compute pool, and
    // `ComputeTaskPool` with one thread makes bevy_ecs run those inline.
    #[cfg(not(target_arch = "wasm32"))]
    let default_plugins = default_plugins.set(bevy::app::TaskPoolPlugin {
        task_pool_options: bevy::app::TaskPoolOptions {
            min_total_threads: 1,
            max_total_threads: 4,
            io: pool_threads(2),
            async_compute: pool_threads(1),
            compute: pool_threads(1),
        },
    });
    #[cfg(not(target_arch = "wasm32"))]
    app.insert_resource(ws_runtime());
    app.add_plugins(
        default_plugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Pixels".into(),
                    // X11 WM_CLASS / Wayland app id: what the AppImage's .desktop entry names as
                    // StartupWMClass, so the dock groups the window under the launcher's icon.
                    name: Some("pixel-agents-rs".into()),
                    resolution: WindowResolution::new(1400, 820),
                    canvas: Some("#pixels".into()),
                    fit_canvas_to_parent: true,
                    // Development: `PIXEL_RS_NO_VSYNC=1` lets a frame start as soon as the last one is
                    // done, so the `cpu` probe measures what a frame costs rather than what the
                    // compositor allows (a locked or hidden window gets ~1 frame/s under vsync).
                    present_mode: if std::env::var_os("PIXEL_RS_NO_VSYNC").is_some() {
                        bevy::window::PresentMode::AutoNoVsync
                    } else {
                        bevy::window::PresentMode::default()
                    },
                    ..default()
                }),
                ..default()
            })
            // Pixel art: never blur a texel.
            .set(ImagePlugin::default_nearest()),
    )
    .add_plugins(ClientPlugins {
        tick_duration: std::time::Duration::from_secs_f64(1.0 / pa_proto::TICK_HZ),
    })
    // All chrome is egui; its primary context is created on the world camera.
    .add_plugins(bevy_egui::EguiPlugin::default())
    .add_plugins(pa_proto::ProtocolPlugin)
    .insert_resource(ClearColor(Color::srgb_u8(0x17, 0x15, 0x14)))
    .insert_resource(endpoints)
    .add_plugins((
        net::NetPlugin,
        pa_client_core::CorePlugin,
        pa_world_render::RenderPlugin,
    ));
    app.add_plugins((
        pa_ui_social::SocialPlugin,
        pa_ui_panels::PanelsPlugin,
        pa_ui_admin::AdminPlugin,
        pa_ui_comms::CommsPlugin,
        pa_ui_matrix::MatrixPlugin,
    ));
    #[cfg(feature = "arcade")]
    app.add_plugins(pa_ui_arcade::ArcadePlugin);
    #[cfg(not(target_arch = "wasm32"))]
    app.insert_resource(boot)
        .add_plugins((boot::BootPlugin, probe::ProbePlugin));
    app.add_plugins(perf::PerfPlugin);
    #[cfg(not(target_arch = "wasm32"))]
    app.add_plugins(stats::StatsPlugin);
    // After EguiPlugin (above): it rewrites the shader that plugin registered.
    #[cfg(not(target_arch = "wasm32"))]
    app.add_plugins(gamma::GammaCompositingPlugin);
    #[cfg(not(target_arch = "wasm32"))]
    app.add_plugins(SingleThreadedSchedules);
    // Trims the heap and hands clean executable pages back, at 20 s, 45 s and every minute; the
    // handle stops the thread when `run` returns.
    #[cfg(not(target_arch = "wasm32"))]
    let _upkeep = pa_mem::spawn_upkeep();
    app.run();
}

/// aeronet's websocket runtime defaults to one tokio worker per core (16 here); the one game socket
/// needs one.
#[cfg(not(target_arch = "wasm32"))]
fn ws_runtime() -> lightyear::websocket::prelude::WebSocketRuntime {
    lightyear::websocket::prelude::WebSocketRuntime::from(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("ws-io")
            .enable_all()
            .build()
            .expect("ws runtime"),
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn pool_threads(n: usize) -> bevy::app::TaskPoolThreadAssignmentPolicy {
    bevy::app::TaskPoolThreadAssignmentPolicy {
        min_threads: n,
        max_threads: n,
        percent: 0.0,
        on_thread_spawn: None,
        on_thread_destroy: None,
    }
}

/// Every schedule of the main and the render app on the single-threaded executor (the render app
/// still runs on its own thread, pipelined). The multi-threaded executor hands each system to a
/// compute thread, and this client's frame is a few hundred small systems over a few thousand
/// sprites: waking and parking six threads hundreds of times a frame cost more than the systems
/// themselves. Measured standing in uponu with pets walking, unthrottled (`PIXEL_RS_NO_VSYNC`):
/// 13.9 ms of CPU per frame multi-threaded, 5.4 ms single-threaded, and the frame rate went UP
/// (65 → 80 frames/s). The browser build is single-threaded anyway. `PIXEL_RS_EXEC_MULTI=1` keeps
/// Bevy's default, for comparing.
///
/// Set in `finish`, when every plugin has built: not in `cleanup`, because pipelined rendering's
/// own `cleanup` moves the render app onto its thread and out of reach. A schedule created after
/// startup gets Bevy's default.
#[cfg(not(target_arch = "wasm32"))]
struct SingleThreadedSchedules;

#[cfg(not(target_arch = "wasm32"))]
impl SingleThreadedSchedules {
    fn apply(world: &mut World) {
        use bevy::ecs::schedule::{Schedules, SingleThreadedExecutor};
        if let Some(mut s) = world.get_resource_mut::<Schedules>() {
            for (_, sch) in s.iter_mut() {
                sch.set_executor(SingleThreadedExecutor::new());
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Plugin for SingleThreadedSchedules {
    fn build(&self, _: &mut App) {}

    fn finish(&self, app: &mut App) {
        if std::env::var_os("PIXEL_RS_EXEC_MULTI").is_some() {
            return;
        }
        Self::apply(app.world_mut());
        if let Some(r) = app.get_sub_app_mut(bevy::render::RenderApp) {
            Self::apply(r.world_mut());
        }
    }

    fn cleanup(&self, app: &mut App) {
        // Whatever another plugin's `finish` added to the main app after ours ran.
        if std::env::var_os("PIXEL_RS_EXEC_MULTI").is_none() {
            Self::apply(app.world_mut());
        }
    }
}

/// Where the desktop starts: the server (`PIXEL_RS_URL`, else the remembered one), and either a
/// bearer — the development shortcut (`PIXEL_RS_TOKEN`, `PIXEL_RS_USER` + `PIXEL_RS_PASSWORD`) or
/// the remembered sign-in for that server — or the sign-in screen.
#[cfg(not(target_arch = "wasm32"))]
fn desktop_start() -> (Endpoints, Option<String>, pa_client_core::app::AppPhase, boot::Boot) {
    use pa_client_core::app::{AppPhase, saved_session};
    let saved = saved_session();
    let env_url = std::env::var("PIXEL_RS_URL")
        .ok()
        .and_then(|u| boot::normalize_server(&u));
    let server = env_url.clone().or_else(|| saved.server.clone());
    let mut bearer = None;
    if let Some(base) = &server {
        match pa_client_core::server_io::env_sign_in(base) {
            Some(Ok(t)) => bearer = Some(t),
            Some(Err(e)) => eprintln!("sign-in from the environment: {e}"),
            None if saved.server.as_deref() == Some(base.as_str()) => bearer = saved.token.clone(),
            None => {}
        }
    }
    let base = server.clone().unwrap_or_else(|| "http://127.0.0.1:2620".into());
    let phase = if bearer.is_some() {
        AppPhase::World
    } else {
        AppPhase::SignIn
    };
    (Endpoints::from_base(base), bearer, phase, boot::Boot::new(server))
}
