//! `/meet/<slug>` — the guest page and its API, reachable by anyone with the link (no account),
//! so mounted outside the session gate. Ported from `server/src/meetingRoomApi.ts`.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::store::MeetingRoomStore;
use super::{mint_token, now_secs, voice_room_name};
use crate::ApiState;
use crate::gate::{MaybeViewer, blocking, error};
use crate::text::clean_name;

type St = State<Arc<ApiState>>;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/meet/{slug}", get(page))
        .route("/meet/{slug}/info", get(info))
        .route("/meet/{slug}/join", post(join))
}

/// Usable only while not expired AND its owner is not disabled.
fn usable(st: &ApiState, slug: &str) -> Option<super::store::MeetingRoom> {
    let room = MeetingRoomStore::new(st.db.clone()).get(slug)?;
    if MeetingRoomStore::is_expired(&room) || st.users.get(&room.owner_id).is_none_or(|u| u.disabled) {
        return None;
    }
    Some(room)
}

async fn info(State(state): St, MaybeViewer(v): MaybeViewer, Path(slug): Path<String>) -> Response {
    let st = state.clone();
    blocking(move || match usable(&st, &slug) {
        None => Json(json!({ "exists": false })).into_response(),
        Some(r) => Json(json!({
            "exists": true, "needsPassword": r.has_password,
            "authenticatedAs": v.map(|u| u.display_name),
        }))
        .into_response(),
    })
    .await
    .unwrap_or_else(|r| r)
}

/// The client IP for the guess throttle: the peer, or `X-Forwarded-For` when the peer is the
/// loopback proxy (express `trust proxy: 'loopback'`).
fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let peer_ip = peer.map(|p| p.ip());
    if peer_ip.is_none_or(|ip| ip.is_loopback())
        && let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok())
        && let Some(last) = xff.rsplit(',').next()
    {
        return last.trim().to_owned();
    }
    peer_ip.map(|i| i.to_string()).unwrap_or_default()
}

async fn join(
    State(state): St,
    MaybeViewer(v): MaybeViewer,
    Path(slug): Path<String>,
    headers: HeaderMap,
    PeerAddr(peer): PeerAddr,
    body: axum::body::Bytes,
) -> Response {
    if body.len() > 4096 {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let ip = client_ip(&headers, peer);
    let st = state.clone();
    blocking(move || {
        let Some(room) = usable(&st, &slug) else {
            return error(StatusCode::NOT_FOUND, "not found");
        };
        let name = v
            .map(|u| u.display_name)
            .unwrap_or_else(|| clean_name(b.get("name").and_then(Value::as_str).unwrap_or(""), 32));
        if name.is_empty() {
            return error(StatusCode::BAD_REQUEST, "name required");
        }
        if room.has_password {
            // Each guess is a full scrypt: throttled per room and IP (guests have no account).
            let key = format!("meet:{slug}:{ip}");
            let pw = b.get("password").and_then(Value::as_str).unwrap_or("");
            let pw: String = pw.chars().take(256).collect();
            if st.throttle.is_throttled(&key) || !MeetingRoomStore::new(st.db.clone()).verify_password(&slug, &pw) {
                st.throttle.note_fail(&key);
                return error(StatusCode::UNAUTHORIZED, "wrong password");
            }
            st.throttle.clear(&key);
        }
        let Some(lk) = st.config.livekit.clone() else {
            return error(StatusCode::SERVICE_UNAVAILABLE, "not-configured");
        };
        let ns = lk.prefix.clone().unwrap_or_else(|| st.app.voice_ns());
        let room_name = voice_room_name(&ns, &format!("meet-{slug}"));
        // A crypto-random identity per connection: LiveKit drops the older connection of a
        // repeated identity, so a guessable one would let somebody hijack a guest mid-call.
        let identity = format!("meet-{}", crate::text::random_b64url(16));
        let token = mint_token(&lk, &identity, &name, &room_name, now_secs());
        Json(json!({ "token": token, "url": lk.url, "room": room_name, "name": name })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

/// One static file serves every room (the client reads the slug from the path).
async fn page(State(state): St) -> Response {
    let path = state.config.repo_dir.join("client/dist/meet.html");
    match tokio::fs::read_to_string(path).await {
        Ok(s) => Html(s).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "not built").into_response(),
    }
}

/// The TCP peer, when the server was started with `into_make_service_with_connect_info`.
pub struct PeerAddr(pub Option<SocketAddr>);

impl<S: Send + Sync> FromRequestParts<S> for PeerAddr {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(PeerAddr(parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0)))
    }
}
