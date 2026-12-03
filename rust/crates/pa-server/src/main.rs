//! The Rust world server: headless Bevy plus lightyear — the port of `server/src/index.ts` and
//! `rooms/SimRoom.ts`.
//!
//! It reads the SAME data the Node server does — `pixel.db` (accounts, zones, maps, prefs, scores)
//! and the Tiled tilesets under `assets/tiled` — so both can run side by side over one world.
//!
//! Boot, in `index.ts`'s order: open the database (schema, world reset, startup cleanup — none of
//! which may keep the server from starting), re-bake the furniture atlas if its sources changed,
//! build the catalogs, seed bundled maps into zones that have none, then serve.
//!
//! Environment (all optional; pa-api reads the rest — `PIXEL_ADMIN_TOKEN`, `PIXEL_OIDC_*`,
//! `LIVEKIT_*`, `ARCADE_*`, `MUMBLE_*`, `PIXEL_RESET_WORLD`):
//! - `PIXEL_REPO_DIR`        the repository root (default: two levels above this crate)
//! - `PIXEL_STREAM_DATA_DIR` where `pixel.db` lives (default: `<repo>/tmp/data`, as the Node server)
//! - `PIXEL_RS_ZONE`         where a connection that names no zone lands (default `uponu`)
//! - `PIXEL_RS_HOST`         interface to listen on (default 127.0.0.1)
//! - `PIXEL_RS_PORT`         the one public port (default 2620)

mod assets;
mod commands;
mod handlers;
mod http;
mod js;
mod net;
mod room;
mod shutdown;
mod stores;
mod sync;
mod world;

#[cfg(test)]
mod tests;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bevy::app::ScheduleRunnerPlugin;
use bevy::log::LogPlugin;
use bevy::prelude::*;
use lightyear::netcode::NetcodeServer;
use lightyear::prelude::server::*;
use lightyear::prelude::*;
use lightyear::websocket::endpoint::{ServerConfig, WebSocketEndpoint};

/// Paths and ports, resolved once from the environment.
#[derive(Resource, Clone)]
pub struct Config {
    pub repo: PathBuf,
    pub host: IpAddr,
    pub port: u16,
    /// lightyear's own socket, on loopback only; `/ws` on the public port relays to it.
    pub internal_ws: SocketAddr,
    /// netcode's key for connect tokens: random per process, so a token never outlives the
    /// server that issued it and nothing secret has to be configured.
    pub netcode_key: [u8; 32],
}

impl Config {
    fn from_env() -> Config {
        let repo = std::env::var_os("PIXEL_REPO_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."));
        let repo = repo.canonicalize().unwrap_or(repo);
        let port = |k: &str, d: u16| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        Config {
            repo,
            host: std::env::var("PIXEL_RS_HOST")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(Ipv4Addr::LOCALHOST.into()),
            port: port("PIXEL_RS_PORT", 2620),
            internal_ws: free_loopback_port(),
            netcode_key: rand::random(),
        }
    }
}

/// A loopback port nobody is using (asked of the OS, then released for lightyear to bind).
fn free_loopback_port() -> SocketAddr {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|l| l.local_addr())
        .expect("a free loopback port")
}

/// `serverVersion`: env override, else the crate version.
fn server_version() -> String {
    std::env::var("PIXEL_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| format!("rs-{}", env!("CARGO_PKG_VERSION")))
}

/// One thread per Bevy task pool. Nothing on the server uses a pool (blocking work goes through
/// tokio on the http runtime), so the default 8 + 4 + 4 threads on a 16-core box only woke and
/// parked for nothing.
fn one_thread_pools() -> bevy::app::TaskPoolPlugin {
    use bevy::app::{TaskPoolOptions, TaskPoolPlugin, TaskPoolThreadAssignmentPolicy};
    let policy = TaskPoolThreadAssignmentPolicy {
        min_threads: 1,
        max_threads: 1,
        percent: 0.0,
        on_thread_spawn: None,
        on_thread_destroy: None,
    };
    TaskPoolPlugin {
        task_pool_options: TaskPoolOptions {
            min_total_threads: 1,
            max_total_threads: 3,
            io: policy.clone(),
            async_compute: policy.clone(),
            compute: policy,
        },
    }
}

/// Every schedule on the single-threaded executor, as in the client: the net systems are
/// `.chain()`ed over one `ResMut<WorldRes>`, so they never ran in parallel, and waking compute
/// threads per system cost more than the systems. Set in `finish`, repeated in `cleanup` for what
/// other plugins added late. `PIXEL_RS_EXEC_MULTI=1` keeps Bevy's default, for comparing.
struct SingleThreadedSchedules;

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

impl Plugin for SingleThreadedSchedules {
    fn build(&self, _: &mut App) {}
    fn finish(&self, app: &mut App) {
        if std::env::var_os("PIXEL_RS_EXEC_MULTI").is_none() {
            Self::apply(app.world_mut());
        }
    }
    fn cleanup(&self, app: &mut App) {
        if std::env::var_os("PIXEL_RS_EXEC_MULTI").is_none() {
            Self::apply(app.world_mut());
        }
    }
}

/// `ScheduleRunnerPlugin`'s loop (sleep the remainder AFTER the work, so every frame's dt is at
/// least the wait and the 20 Hz accumulators step once per frame), with the wait read from
/// `net::LoopRate` after each update instead of fixed at build time.
fn run_loop(mut app: App) -> AppExit {
    use bevy::app::PluginsState;
    if app.plugins_state() != PluginsState::Cleaned {
        while app.plugins_state() == PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
        }
        app.finish();
        app.cleanup();
    }
    loop {
        let start = std::time::Instant::now();
        app.update();
        if let Some(exit) = app.should_exit() {
            return exit;
        }
        let wait = app.world().resource::<net::LoopRate>().wait;
        let spent = start.elapsed();
        if spent < wait {
            std::thread::sleep(wait - spent);
        }
    }
}

fn main() {
    // First, before Config::from_env and before any thread exists: it sets glibc tunables and an
    // environment variable.
    pa_mem::early_process_setup();
    let config = Config::from_env();
    let mut app = App::new();
    app.add_plugins(
        MinimalPlugins
            .set(ScheduleRunnerPlugin::run_loop(Duration::from_secs_f64(1.0 / 60.0)))
            .set(one_thread_pools()),
    )
    .add_plugins(LogPlugin::default());

    // The database first: schema, world reset and housekeeping run before anything reads it.
    let api_config = pa_api::ApiConfig::from_env(config.repo.clone());
    let api = pa_api::ApiState::open(api_config).unwrap_or_else(|e| panic!("open pixel.db: {e}"));
    if api.config.admin_token.is_none() && api.config.oidc_env.is_none() {
        warn!("no login configured (PIXEL_ADMIN_TOKEN / PIXEL_OIDC_*) — only existing accounts can sign in");
    }
    let (baked, why) = pa_tiled::furniture_atlas::ensure_furniture_atlas(&config.repo);
    info!("furniture atlas: {}{why}", if baked { "baked — " } else { "" });
    let assets = assets::SharedAssets::new(&config.repo);
    {
        let set = assets.get();
        info!(
            "catalog: {} furniture ids, {} draw ids, {} sheets ({} B packed)",
            set.sim.len(),
            set.client.entries.len(),
            set.client.sheets.len(),
            set.packed.len()
        );
        // A guest leaves seeding to the server that owns the database (`PIXEL_RS_SHARED_DB`).
        let seeded = if api.config.shared_db {
            Default::default()
        } else {
            pa_tiled::seed_bundled_zones::seed_bundled_zone_maps(
                &config.repo,
                &set.client,
                &mut stores::MapsAdapter(&api.maps),
                &mut stores::ZonesAdapter(&api.zones),
                pa_api::db::now_ms(),
            )
        };
        if !seeded.seeded.is_empty() {
            info!("[zones] seeded from the image: {}", seeded.seeded.join(", "));
        }
        if !seeded.kept.is_empty() {
            info!("[zones] kept the pushed map: {}", seeded.kept.join(", "));
        }
        for w in &seeded.warnings {
            warn!("[zones] {w}");
        }
    }

    let feed = api.feed.take_receiver();
    let bus = api.bus.subscribe();
    let world = world::World::new(api.clone(), assets.clone(), config.repo.clone(), server_version());
    info!("pixel-agents {} (Rust)", world.version);

    // aeronet builds a multi-thread tokio runtime with one worker per core by default; one
    // websocket listener and a few loopback connections need one.
    let ws_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("ws-io")
        .enable_all()
        .build()
        .expect("ws runtime");
    app.insert_resource(lightyear::websocket::prelude::WebSocketRuntime::from(ws_runtime))
        .add_plugins(bevy::state::app::StatesPlugin)
        .add_plugins(ServerPlugins {
            tick_duration: Duration::from_secs_f64(1.0 / pa_proto::TICK_HZ),
        })
        .add_plugins(pa_proto::ProtocolPlugin)
        .insert_resource(ReplicationMetadata::new(pa_proto::SEND_INTERVAL))
        .insert_resource(config.clone())
        .insert_resource(net::WorldRes::new(world))
        .insert_resource(net::Inbound { bus, feed })
        .add_plugins(net::NetPlugin)
        .add_plugins(shutdown::ShutdownPlugin)
        .add_systems(Startup, start_server)
        .add_plugins(SingleThreadedSchedules);
    http::spawn(Arc::new(http::HttpState { config, api, assets }));
    app.set_runner(run_loop);
    let _upkeep = pa_mem::spawn_upkeep();
    app.run();
}

fn start_server(mut commands: Commands, config: Res<Config>) {
    let addr = config.internal_ws;
    let server = commands
        .spawn((
            Name::new("server"),
            NetcodeServer::new(lightyear::netcode::prelude::server::NetcodeConfig {
                protocol_id: pa_proto::PROTOCOL_ID,
                private_key: config.netcode_key,
                ..Default::default()
            }),
            LocalAddr(addr),
            // Plain ws: TLS is the reverse proxy's business, as it is for the Node server.
            WebSocketEndpoint {
                config: ServerConfig::builder().with_bind_address(addr).with_no_encryption(),
            },
            Server,
        ))
        .id();
    commands.trigger(Start { entity: server });
    info!("lightyear endpoint on ws://{addr} (internal)");
}
