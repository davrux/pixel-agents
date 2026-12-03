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

fn main() {
    let config = Config::from_env();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(Duration::from_secs_f64(1.0 / 60.0))))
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

    app.add_plugins(bevy::state::app::StatesPlugin)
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
        .add_systems(Startup, start_server);
    http::spawn(Arc::new(http::HttpState { config, api, assets }));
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
