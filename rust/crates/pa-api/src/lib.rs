//! The server's HTTP side and its stores: accounts and sign-in, the art routes, admin, meeting
//! rooms and LiveKit tokens, the arcade, television pictures, scores and records — everything the
//! Node server answers over HTTP, over the same `pixel.db`, so the two servers can run side by
//! side (same tables, same row formats, same `pixel_stream_sid` cookie).
//!
//! **How the world uses it.** Build an [`ApiConfig`] (usually [`ApiConfig::from_env`]), open the
//! state with [`ApiState::open`] (synchronous — before the runtime, or in `spawn_blocking`), and
//! merge [`router`] into the one public axum router. Routes the world keeps for itself that need a
//! session go behind [`gate::require_session`]. The world listens on [`ApiState::bus`] for
//! [`bus::ControlEvent`]s, and feeds and reads the shared handles documented on [`ApiState`].

pub mod admin_api;
pub mod agent_mail;
pub mod app_store;
pub mod arcade;
pub mod art;
pub mod auth;
pub mod auth_routes;
pub mod bus;
pub mod data_bootstrap;
pub mod db;
pub mod gate;
pub mod ingest;
pub mod maintenance;
pub mod meeting;
pub mod oidc;
pub mod permissions;
pub mod prefs;
pub mod presence;
pub mod pwhash;
pub mod quotes;
pub mod schema;
pub mod scores;
pub mod secret;
pub mod text;
pub mod throttle;
pub mod totp;
pub mod totp_api;
pub mod tv;
pub mod user_store;
pub mod world_reset;
pub mod zone_map_store;
pub mod zone_store;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::middleware;
use axum::routing::get;

/// Paths and secrets, resolved once.
#[derive(Clone, Debug)]
pub struct ApiConfig {
    /// Where `pixel.db` lives (`PIXEL_STREAM_DATA_DIR`, default `<repo>/tmp/data`).
    pub data_dir: PathBuf,
    /// The repository root: `assets/` (character/pet sheets, effects, vehicles, tilesets).
    pub repo_dir: PathBuf,
    /// True when nobody configured a data directory: development-only conveniences may run.
    pub dev_data_dir: bool,
    /// `PIXEL_ADMIN_TOKEN`: creates local accounts on `/register`, authorizes a zone push.
    pub admin_token: Option<String>,
    /// The provider half of SSO that comes from the environment.
    pub oidc_env: Option<oidc::OidcEnv>,
    /// LiveKit (`LIVEKIT_URL`, `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET`) — never sent to a client.
    pub livekit: Option<meeting::LiveKitConfig>,
    /// `ARCADE_CONTENT_DIR`: operator-mounted bundles and ROMs, served behind the session.
    pub arcade_content_dir: Option<PathBuf>,
    /// `PIXEL_RESET_WORLD`: wipe everything but accounts, once per token.
    pub reset_world: Option<String>,
    /// `MUMBLE_HOST` / `MUMBLE_PORT` / `MUMBLE_CHANNEL` and `TIMETRACKING_URL` — suggestions only.
    pub mumble: (Option<String>, u16, Option<String>),
    pub timetracking_url: Option<String>,
    /// `PIXEL_RS_SHARED_DB`: guest on a database the Node server owns (see [`ApiState::open`]).
    pub shared_db: bool,
}

impl ApiConfig {
    /// From the same environment variables the Node server reads.
    pub fn from_env(repo_dir: PathBuf) -> ApiConfig {
        let env = |k: &str| {
            std::env::var(k)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let data = env("PIXEL_STREAM_DATA_DIR");
        ApiConfig {
            dev_data_dir: data.is_none(),
            data_dir: data.map(PathBuf::from).unwrap_or_else(|| repo_dir.join("tmp/data")),
            admin_token: env("PIXEL_ADMIN_TOKEN"),
            oidc_env: oidc::OidcEnv::from_env(),
            livekit: meeting::LiveKitConfig::from_env(),
            arcade_content_dir: env("ARCADE_CONTENT_DIR").map(PathBuf::from),
            reset_world: env("PIXEL_RESET_WORLD"),
            mumble: (
                env("MUMBLE_HOST"),
                env("MUMBLE_PORT").and_then(|p| p.parse().ok()).unwrap_or(64738),
                env("MUMBLE_CHANNEL"),
            ),
            timetracking_url: env("TIMETRACKING_URL"),
            shared_db: env("PIXEL_RS_SHARED_DB").is_some_and(|v| v != "0"),
            repo_dir,
        }
    }

    /// A config for tests and tools: everything off.
    pub fn bare(data_dir: PathBuf, repo_dir: PathBuf) -> ApiConfig {
        ApiConfig {
            data_dir,
            repo_dir,
            dev_data_dir: false,
            admin_token: None,
            oidc_env: None,
            livekit: None,
            arcade_content_dir: None,
            reset_world: None,
            mumble: (None, 64738, None),
            timetracking_url: None,
            shared_db: false,
        }
    }
}

/// Everything the routes share. One per process; hand an `Arc` to [`router`] and to the world.
///
/// World-facing handles:
/// - [`ApiState::bus`]: subscribe for [`bus::ControlEvent`]s.
/// - [`ApiState::tv_tickets`]: the world issues a ticket when a player ARRIVES at a television
///   ([`tv::TvTickets::issue`]) and sends it to that one client.
/// - [`ApiState::meetings`]: which accounts are members of which call (the world's proximity
///   decides membership; `/meet` and the LiveKit token read it).
/// - [`ApiState::arcade`]: the arcade lobby (who sits at which cabinet).
/// - [`ApiState::presence`]: the world reports joins/leaves; the roster is read back from it.
/// - [`ApiState::feed`]: the world takes the receiver of agent events ([`ingest::FeedHub::take_receiver`]).
/// - [`ApiState::bundle`]: `characterSpritesLoaded` / `petSpritesLoaded` payloads for a join.
/// - The stores (`users`, `app`, `zones`, `maps`, scores) for whatever else the world reads.
pub struct ApiState {
    pub config: ApiConfig,
    pub db: db::Db,
    pub auth: auth::Auth,
    pub users: user_store::UserStore,
    pub app: app_store::AppStore,
    pub zones: zone_store::ZoneStore,
    pub maps: zone_map_store::ZoneMapStore,
    pub bundle: art::bundle::Bundle,
    pub bus: bus::ControlBus,
    pub throttle: throttle::Throttle,
    pub tv_tickets: tv::TvTickets,
    pub meetings: meeting::Meetings,
    pub arcade: arcade::ArcadeLobby,
    pub presence: presence::Presence,
    pub feed: ingest::FeedHub,
    pub agent_mail: agent_mail::AgentMail,
    pub oidc_pending: oidc::pending::Pending,
    pub discovery: oidc::DiscoveryCache,
    pub file_art: art::api::FileArtCache,
}

impl ApiState {
    /// Open `pixel.db`, bring the schema up to date, run the boot housekeeping (world reset, then
    /// the startup cleanup — neither can keep the server from starting) and build the stores.
    /// Synchronous: call before the runtime starts or from `spawn_blocking`.
    pub fn open(config: ApiConfig) -> Result<Arc<ApiState>, String> {
        if config.dev_data_dir && !config.shared_db {
            data_bootstrap::bootstrap_data_dir(&config.data_dir);
        }
        let db = db::Db::open(&config.data_dir.join("pixel.db"))?;
        if config.shared_db {
            // GUEST on a database the Node server owns: it creates and migrates the schema, runs
            // the world reset and the boot housekeeping. Two processes doing that independently is
            // how a table disappears, so here nothing is changed — the schema is only CHECKED, and
            // a database missing a table or column this build needs refuses to start.
            schema::verify_schema(&db.lock())?;
            if config.reset_world.is_some() {
                tracing::warn!(
                    "[schema] PIXEL_RESET_WORLD ignored: PIXEL_RS_SHARED_DB is set (Node owns the database)"
                );
            }
            tracing::info!("[schema] guest on a shared database: no migrations, no boot housekeeping");
        } else {
            let conn = db.lock();
            schema::ensure_schema(&conn, db.path());
            if let Some(token) = &config.reset_world {
                world_reset::maybe_reset_world(&conn, db.path(), token);
                schema::ensure_schema(&conn, db.path());
            }
        }
        let app = app_store::AppStore::new(db.clone());
        if !config.shared_db {
            maintenance::run_startup_cleanup(&db, &config.repo_dir);
            // Long-expired meeting rooms (the Node store sweeps at boot and hourly).
            meeting::store::MeetingRoomStore::new(db.clone()).prune_expired(24 * 60 * 60 * 1000);
        }
        let state = ApiState {
            auth: auth::Auth::new(db.clone()),
            users: user_store::UserStore::new(db.clone()),
            zones: zone_store::ZoneStore::new(db.clone()),
            maps: zone_map_store::ZoneMapStore::new(db.clone()),
            bundle: art::bundle::Bundle::new(&config.repo_dir, app.clone()),
            app,
            bus: bus::ControlBus::default(),
            throttle: throttle::Throttle::default(),
            tv_tickets: tv::TvTickets::default(),
            meetings: meeting::Meetings::default(),
            arcade: arcade::ArcadeLobby::default(),
            presence: presence::Presence::default(),
            feed: ingest::FeedHub::default(),
            agent_mail: agent_mail::AgentMail::default(),
            oidc_pending: oidc::pending::Pending::default(),
            discovery: oidc::DiscoveryCache::default(),
            file_art: art::api::FileArtCache::default(),
            db,
            config,
        };
        Ok(Arc::new(state))
    }

    /// The principal for `permissions::can`, from a session's account.
    pub fn principal(&self, u: &auth::User) -> permissions::Principal {
        permissions::Principal {
            user_id: u.user_id.clone(),
            is_admin: u.is_admin,
        }
    }
}

/// Every route this crate answers, mounted with its gate: self-authorizing routes bare, GETs that
/// need a session behind [`gate::require_session`]. Merge it into the world's router.
///
/// It supersedes `pa-server`'s own sign-in routes (`/login`, `/login/totp`, `/logout`,
/// `/desktop/token*`, `/desktop/logout`) — drop those when merging.
pub fn router(state: Arc<ApiState>) -> Router {
    let gated = Router::new()
        .merge(art::api::gated_routes())
        .merge(tv::api::gated_routes())
        .merge(arcade::api::gated_routes(&state))
        .route_layer(middleware::from_fn_with_state(state.clone(), gate::require_session));
    Router::new()
        .route(
            "/health",
            get(|| async { axum::Json(serde_json::json!({ "ok": true })) }),
        )
        .merge(auth_routes::routes())
        .merge(oidc::routes::routes())
        .merge(totp_api::routes())
        .merge(art::api::routes())
        .merge(tv::api::routes())
        .merge(meeting::api::routes())
        .merge(arcade::api::routes())
        .merge(admin_api::routes())
        .merge(ingest::routes())
        .merge(agent_mail::routes())
        .merge(gated)
        .with_state(state)
}

#[cfg(test)]
mod route_tests;
#[cfg(test)]
pub(crate) mod testing;
