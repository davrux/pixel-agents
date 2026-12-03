//! Arcade HTTP: the catalog and a cabinet's allowed games (public metadata — curation, not access
//! control, registered before the gate in TypeScript), and the operator's content files, which
//! need a session (`/arcade/content/` is never anonymous).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;

use super::{Catalog, content_dir, resolve_allowed_games};
use crate::ApiState;
use crate::gate::blocking;

type St = State<Arc<ApiState>>;

static CATALOG: OnceLock<Catalog> = OnceLock::new();

/// The games the content directory offers right now. Blocking (reads a file on change).
pub fn catalog(state: &ApiState) -> Vec<super::ArcadeGame> {
    let dir = content_dir(state.config.arcade_content_dir.as_deref(), &state.config.repo_dir);
    CATALOG.get_or_init(Catalog::default).games(dir.as_deref())
}

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/arcade/catalog", get(get_catalog))
        .route("/arcade/allowed-games", get(allowed))
        .route("/mumble/config", get(mumble))
        .route("/timetracking/config", get(timetracking))
}

/// Content files behind the session gate. Empty when no content directory exists.
pub fn gated_routes(state: &ApiState) -> Router<Arc<ApiState>> {
    match content_dir(state.config.arcade_content_dir.as_deref(), &state.config.repo_dir) {
        Some(d) if d.exists() => Router::new().nest_service("/arcade/content", tower_http::services::ServeDir::new(d)),
        _ => Router::new(),
    }
}

async fn get_catalog(State(state): St) -> Response {
    let st = state.clone();
    blocking(move || Json(json!({ "games": catalog(&st) })).into_response())
        .await
        .unwrap_or_else(|r| r)
}

async fn allowed(State(state): St, Query(q): Query<HashMap<String, String>>) -> Response {
    let st = state.clone();
    blocking(move || {
        let zone = q.get("zone").cloned().unwrap_or_default();
        let cabinet = q.get("cabinet").cloned().unwrap_or_default();
        let unsigned = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        let cab_ok = cabinet.split_once(',').is_some_and(|(a, b)| unsigned(a) && unsigned(b));
        let over = (!zone.is_empty() && cab_ok)
            .then(|| st.zones.cabinet_games_override(&zone, &cabinet))
            .flatten();
        let games = catalog(&st);
        Json(json!({ "gameIds": resolve_allowed_games(&st.app, &games, over) })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

/// Suggested Mumble address (suggestion only). Checks the session itself.
async fn mumble(State(state): St, crate::gate::Viewer(_u): crate::gate::Viewer) -> Response {
    let (host, port, channel) = state.config.mumble.clone();
    Json(json!({ "host": host, "port": port, "channel": channel })).into_response()
}

/// Suggested TimeTracking address (suggestion only). Checks the session itself.
async fn timetracking(State(state): St, crate::gate::Viewer(_u): crate::gate::Viewer) -> Response {
    Json(json!({ "baseUrl": state.config.timetracking_url })).into_response()
}
