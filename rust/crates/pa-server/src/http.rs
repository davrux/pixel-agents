//! The one public port (invariant 6): pa-api's routes (sign-in, art, admin, meeting rooms, TV,
//! arcade, the agent feed), the zone push, the art and the web client, the connect token, and the
//! game socket.
//!
//! lightyear's WebSocket endpoint binds its own socket, so it binds an internal loopback port and
//! `/ws` relays each upgraded connection to it byte for byte.
//!
//! **The gate is an allow-list** (`isPublicGet`, `pa_api::gate`): everything that answers a GET
//! and is not on it — the page, `/assets` (the world's art), a connect token — sits behind
//! `require_session`. `/ws` is open by design: the netcode handshake on it is the gate, and a
//! connect token is only issued to a session. The zone push authorizes itself with the admin
//! token (constant-time), as in `zonePushApi.ts`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::{Message as AxMsg, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use lightyear::netcode::ConnectToken;
use pa_api::ApiState;
use pa_api::auth::User;
use pa_api::bus::ControlEvent;
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message as TMsg;
use tower_http::services::ServeDir;

use crate::Config;
use crate::assets::SharedAssets;
use crate::stores::{MapsAdapter, ZonesAdapter};

/// How long a connect token may wait before it is used.
const CONNECT_TOKEN_EXPIRE_SEC: i32 = 30;

pub struct HttpState {
    pub config: Config,
    pub api: Arc<ApiState>,
    pub assets: SharedAssets,
}

type St = State<Arc<HttpState>>;

/// The whole router (also what the tests drive).
pub fn router(state: Arc<HttpState>) -> Router {
    let api = state.api.clone();
    let repo = state.config.repo.clone();
    let gate = middleware::from_fn_with_state(api.clone(), pa_api::gate::require_session);
    let gated = Router::new()
        .nest_service("/assets", ServeDir::new(repo.join("assets")))
        // The arcade's self-hosted emulators (`client/public`), served as Node serves them: behind
        // the session gate, deliberately NOT on the public allow-list — they are 99 MB a signed-in
        // viewer needs and an anonymous caller has no business pulling (`auth.ts`, BUILD_DIRS).
        // The WASM client is same-origin, so its cookie rides along; the desktop sends its bearer.
        .nest_service("/jsdos", ServeDir::new(repo.join("client/public/jsdos")))
        .nest_service("/emulatorjs", ServeDir::new(repo.join("client/public/emulatorjs")))
        .route("/rs/connect-token", get(connect_token))
        .route("/", get(index))
        .route("/index.html", get(index))
        .route_layer(gate);
    let push = Router::new()
        .route("/tiled/zone", axum::routing::post(push_zone))
        .route("/tiled/assets", get(list_assets).post(push_assets))
        .layer(DefaultBodyLimit::max(pa_tiled::zone_push::MAX_PUSH_BYTES));
    Router::new()
        .route("/ws", get(ws_upgrade))
        .nest_service("/pkg", ServeDir::new(repo.join("rust/web/pkg")))
        .merge(push)
        .merge(gated)
        .with_state(state)
        .merge(pa_api::router(api.clone()))
        .layer(middleware::from_fn_with_state(api, pa_api::gate::guest_refuse))
}

pub fn spawn(state: Arc<HttpState>) {
    std::thread::Builder::new()
        .name("http".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(serve(state));
        })
        .expect("http thread");
}

async fn serve(state: Arc<HttpState>) {
    // A guest leaves the database's housekeeping to the server that owns it.
    if !state.api.config.shared_db {
        tokio::spawn(sweeps(state.api.clone()));
    }
    tokio::spawn(watch_tilesets(state.clone()));
    let addr = SocketAddr::new(state.config.host, state.config.port);
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            bevy::log::error!("http: cannot bind {addr}: {e}");
            std::process::exit(1);
        }
    };
    bevy::log::info!("listening on http://{addr} (sign-in, art, web client, feed, game socket at /ws)");
    let app = router(state);
    if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await {
        bevy::log::error!("http: {e}");
    }
}

/// Hourly: expired sessions and long-expired meeting rooms (the Node stores' sweeps).
async fn sweeps(api: Arc<ApiState>) {
    let mut every = tokio::time::interval(Duration::from_secs(60 * 60));
    every.tick().await;
    loop {
        every.tick().await;
        let a = api.clone();
        let _ = tokio::task::spawn_blocking(move || {
            a.app.cleanup_expired();
            pa_api::meeting::store::MeetingRoomStore::new(a.db.clone()).prune_expired(24 * 60 * 60 * 1000);
        })
        .await;
    }
}

/// A tileset saved in Tiled: re-bake the atlas if needed, rebuild the catalogs, tell the zones
/// (`watchFurnitureTilesets`). Polled, because a watcher is one more platform dependency for a
/// handful of files.
async fn watch_tilesets(state: Arc<HttpState>) {
    let mut every = tokio::time::interval(Duration::from_secs(2));
    let mut last = state.assets.tilesets_stamp();
    loop {
        every.tick().await;
        let st = state.clone();
        let now = tokio::task::spawn_blocking(move || st.assets.tilesets_stamp())
            .await
            .ok()
            .flatten();
        if now == last {
            continue;
        }
        last = now;
        let st = state.clone();
        let n = tokio::task::spawn_blocking(move || st.assets.rebuild())
            .await
            .unwrap_or(0);
        bevy::log::info!("tilesets changed: catalog reloaded ({n} items)");
        state.api.bus.emit(ControlEvent::AssetChanged {
            asset_type: "furniture".into(),
        });
    }
}

// ── the page ────────────────────────────────────────────────────────

async fn index(State(state): St) -> Response {
    match tokio::fs::read(state.config.repo.join("rust/web/index.html")).await {
        Ok(b) => ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], b).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "web client not built — run scripts/rust-web.sh").into_response(),
    }
}

// ── the zone push (admin token) ─────────────────────────────────────

/// `authorized`: the admin token, compared in constant time; 401 otherwise (and when none is set).
fn push_authorized(state: &HttpState, headers: &HeaderMap) -> bool {
    let Some(token) = state.api.config.admin_token.as_deref() else {
        return false;
    };
    let presented = headers
        .get("x-pixel-admin-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    !presented.is_empty() && bool::from(subtle::ConstantTimeEq::ct_eq(presented.as_bytes(), token.as_bytes()))
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({ "error": "unauthorized" })),
    )
        .into_response()
}

fn refusal(r: pa_tiled::zone_push::Refusal) -> Response {
    (
        StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_REQUEST),
        Json(r.body()),
    )
        .into_response()
}

async fn push_zone(State(state): St, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if !push_authorized(&state, &headers) {
        return unauthorized();
    }
    let Ok(body) = serde_json::from_slice::<Value>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid json" })),
        )
            .into_response();
    };
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let tiled_dir = st.config.repo.join("assets/tiled");
        let assets = st.assets.get();
        let mut maps = MapsAdapter(&st.api.maps);
        let mut zones = ZonesAdapter(&st.api.zones);
        pa_tiled::zone_push::handle_push(
            &body,
            &tiled_dir,
            &assets.client,
            &mut maps,
            &mut zones,
            pa_api::db::now_ms(),
        )
    })
    .await;
    match res {
        Ok(Ok((zone_id, result))) => {
            for l in &result.log {
                bevy::log::info!("{l}");
            }
            bevy::log::info!(
                "[zone-push] {zone_id}: {}×{}, {} furniture, {} unresolved",
                result.cols,
                result.rows,
                result.furniture_count,
                result.unresolved_count
            );
            state.api.bus.emit(ControlEvent::ZoneLayoutChanged {
                zone_id: zone_id.clone(),
            });
            Json(pa_tiled::zone_push::push_response(&zone_id, &result)).into_response()
        }
        Ok(Err(r)) => refusal(r),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn list_assets(State(state): St, headers: HeaderMap) -> Response {
    if !push_authorized(&state, &headers) {
        return unauthorized();
    }
    let dir = state.config.repo.join("assets/tiled");
    match tokio::task::spawn_blocking(move || pa_tiled::zone_push::asset_listing(&dir)).await {
        Ok(v) => Json(v).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn push_assets(State(state): St, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if !push_authorized(&state, &headers) {
        return unauthorized();
    }
    let Ok(body) = serde_json::from_slice::<Value>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid json" })),
        )
            .into_response();
    };
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let dir = st.config.repo.join("assets/tiled");
        let written = pa_tiled::zone_push::handle_asset_push(&body, &dir)?;
        let items = st.assets.rebuild();
        Ok::<_, pa_tiled::zone_push::Refusal>((written, items))
    })
    .await;
    match res {
        Ok(Ok((written, items))) => {
            bevy::log::info!("[zone-push] {written} asset(s) written, catalog reloaded ({items} items)");
            state.api.bus.emit(ControlEvent::AssetChanged {
                asset_type: "furniture".into(),
            });
            Json(serde_json::json!({ "ok": true, "written": written, "catalogItems": items })).into_response()
        }
        Ok(Err(r)) => refusal(r),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

// ── the game socket ─────────────────────────────────────────────────

/// The netcode token's user data: `user\0zone\0arrive`. Who connects rides inside the token's
/// ENCRYPTED user data, so the game server learns it from something only it can read. The zone
/// is a request (`?zone=`, `?arrive=1`), gated again on connect like every other entry.
pub fn token_user_data(
    user_id: &str,
    zone: Option<&str>,
    arrive: bool,
) -> Option<[u8; lightyear::netcode::USER_DATA_BYTES]> {
    let mut d = [0u8; lightyear::netcode::USER_DATA_BYTES];
    let zone = zone.unwrap_or("");
    let valid_zone = zone.len() <= 64
        && zone
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    let text = format!(
        "{user_id}\0{}\0{}",
        if valid_zone { zone } else { "" },
        if arrive { "1" } else { "0" }
    );
    if text.len() > d.len() || user_id.is_empty() || user_id.contains('\0') {
        return None;
    }
    d[..text.len()].copy_from_slice(text.as_bytes());
    Some(d)
}

async fn connect_token(State(state): St, Query(q): Query<HashMap<String, String>>, req: Request) -> Response {
    let Some(user) = req.extensions().get::<User>().cloned() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let arrive = q.get("arrive").is_some_and(|v| v == "1" || v == "true");
    let Some(user_data) = token_user_data(&user.user_id, q.get("zone").map(String::as_str), arrive) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let token = ConnectToken::build(
        state.config.internal_ws,
        pa_proto::PROTOCOL_ID,
        rand::random::<u64>(),
        state.config.netcode_key,
    )
    .expire_seconds(CONNECT_TOKEN_EXPIRE_SEC)
    .user_data(user_data)
    .generate();
    match token.and_then(|t| t.try_into_bytes().map_err(Into::into)) {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            Body::from(bytes.to_vec()),
        )
            .into_response(),
        Err(e) => {
            bevy::log::error!("connect token: {e:?}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn ws_upgrade(State(state): St, ws: WebSocketUpgrade) -> Response {
    let target = format!("ws://{}", state.config.internal_ws);
    ws.on_upgrade(move |socket| relay(socket, target))
}

/// Pipe one client socket to the internal lightyear endpoint and back, until either side closes.
async fn relay(client: WebSocket, target: String) {
    let upstream = match tokio_tungstenite::connect_async(&target).await {
        Ok((s, _)) => s,
        Err(e) => {
            bevy::log::warn!("ws relay: cannot reach the game endpoint: {e}");
            return;
        }
    };
    let (mut c_tx, mut c_rx) = client.split();
    let (mut u_tx, mut u_rx) = upstream.split();
    let up = async {
        while let Some(Ok(m)) = c_rx.next().await {
            let m = match m {
                AxMsg::Binary(b) => TMsg::Binary(b),
                AxMsg::Text(t) => TMsg::Text(t.as_str().into()),
                AxMsg::Ping(p) => TMsg::Ping(p),
                AxMsg::Pong(p) => TMsg::Pong(p),
                AxMsg::Close(_) => break,
            };
            if u_tx.send(m).await.is_err() {
                break;
            }
        }
        let _ = u_tx.close().await;
    };
    let down = async {
        while let Some(Ok(m)) = u_rx.next().await {
            let m = match m {
                TMsg::Binary(b) => AxMsg::Binary(b),
                TMsg::Text(t) => AxMsg::Text(t.as_str().into()),
                TMsg::Ping(p) => AxMsg::Ping(p),
                TMsg::Pong(p) => AxMsg::Pong(p),
                TMsg::Close(_) => break,
                TMsg::Frame(_) => continue,
            };
            if c_tx.send(m).await.is_err() {
                break;
            }
        }
        let _ = c_tx.close().await;
    };
    tokio::select! {
        _ = up => {},
        _ = down => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_data_refuses_what_does_not_fit_and_drops_a_bad_zone() {
        let d = token_user_data("ann", Some("race"), true).unwrap();
        assert_eq!(
            crate::net::parse_user_data(&d),
            Some(("ann".into(), Some("race".into()), true))
        );
        let d = token_user_data("ann", Some("../x"), false).unwrap();
        assert_eq!(crate::net::parse_user_data(&d), Some(("ann".into(), None, false)));
        assert!(token_user_data("", None, false).is_none());
    }
}
