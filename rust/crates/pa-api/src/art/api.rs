//! The art routes — a port of `server/src/artApi.ts` and `artSaveApi.ts`.
//!
//! `GET /art/<kind>/<id>?v=<hash>`: a character skin (`char_N`, a user-added one, or a player's
//! avatar `pa:<user>`), a pet slot, an effect sheet or a vehicle. Behind the session gate — an
//! avatar is personal art — and with no file extension so no extension rule can ever exempt it.
//! The bytes are served as they lie (a bundled file or the `assets.png` BLOB); the ETag is the
//! content hash, and with `v` the response is immutable.
//!
//! `POST /art/avatar` (your own, no id anywhere) and `POST /art/asset/:type/:name` (admin): the
//! sheet is the BODY, its metadata JSON in `X-Pixel-Sheet`; both go through the PNG gate on the
//! blocking pool and are re-encoded before they are stored.
//!
//! Not ported: encoding a legacy pixel-row row on the fly (`encodeDirectionalSheet`). Such rows
//! answer 404 here until `scripts/repack-art.sh` has packed them, which the Node server does.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::PLAYER_AVATAR;
use super::bundle::{ASSET_TYPES, CHAR_FRAME, PET_FRAME, PLAYER_AVATAR_SKIN_PREFIX, art_hash};
use super::guard::valid_sheet_meta;
use super::sheet_png::{MAX_SHEET_PNG_BYTES, sheet_from_png};
use crate::ApiState;
use crate::app_store::AssetRow;
use crate::bus::ControlEvent;
use crate::gate::{Viewer, blocking, error};

type St = State<Arc<ApiState>>;

/// `META_HEADER`.
pub const META_HEADER: &str = "x-pixel-sheet";
const MAX_META_BYTES: usize = 4096;
/// `EFFECT_SHEETS` ids (`shared/office/effects.ts`).
pub const EFFECT_IDS: [&str; 7] = ["scuffle", "matrix-rain", "beam", "phoenix", "implode", "fold", "smoke"];
/// `VEHICLE_ART` ids (`shared/office/race/kartArt.ts`).
pub const VEHICLE_IDS: [&str; 8] = [
    "car-red",
    "car-blue",
    "car-yellow",
    "car-green",
    "car-orange",
    "car-violet",
    "car-cyan",
    "car-pink",
];

/// Effect and vehicle files, read once per (id, mtime+size). Bounded by the two id tables.
#[derive(Default)]
pub struct FileArtCache(Mutex<HashMap<String, Stamped>>);

/// (mtime+size stamp, bytes).
type Stamped = (String, Arc<Vec<u8>>);

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/art/avatar", post(save_avatar))
        .route("/art/asset/{ty}/{name}", post(save_asset))
        .layer(DefaultBodyLimit::max(MAX_SHEET_PNG_BYTES))
}

/// The GET, which must sit behind the session gate.
pub fn gated_routes() -> Router<Arc<ApiState>> {
    Router::new().route("/art/{kind}/{id}", get(get_art))
}

fn file_art(state: &ApiState, dir: &str, id: &str) -> Option<Arc<Vec<u8>>> {
    let path = state.config.repo_dir.join("assets").join(dir).join(format!("{id}.png"));
    let meta = std::fs::metadata(&path).ok()?;
    let stamp = format!("{:?}:{}", meta.modified().ok(), meta.len());
    let key = format!("{dir}/{id}");
    let mut c = state.file_art.0.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((s, b)) = c.get(&key)
        && *s == stamp
    {
        return Some(b.clone());
    }
    let bytes = Arc::new(std::fs::read(&path).ok()?);
    c.insert(key, (stamp, bytes.clone()));
    Some(bytes)
}

/// The bytes for one piece of art and the entry they are hashed with. Blocking.
fn source(state: &ApiState, kind: &str, id: &str) -> Option<(Value, Arc<Vec<u8>>)> {
    match kind {
        "pet" => {
            let m = state.bundle.merged();
            let e = m.pet(id)?;
            Some((e.meta.clone(), e.png.clone()?))
        }
        "character" => {
            if let Some(user) = id.strip_prefix(PLAYER_AVATAR_SKIN_PREFIX) {
                // The row AS STORED: the URL's `v` is hashed from the same row by the world.
                let row = state.app.asset_row(PLAYER_AVATAR, user)?;
                Some((row.meta, Arc::new(row.png?)))
            } else {
                let m = state.bundle.merged();
                let e = m.character(id)?;
                Some((e.meta.clone(), e.png.clone()?))
            }
        }
        "effect" if EFFECT_IDS.contains(&id) => file_art(state, "effects", id).map(|b| (json!({}), b)),
        "vehicle" if VEHICLE_IDS.contains(&id) => file_art(state, "vehicles", id).map(|b| (json!({}), b)),
        _ => None,
    }
}

async fn get_art(
    State(state): St,
    Path((kind, id)): Path<(String, String)>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let st = state.clone();
    let Ok(Some((meta, png))) = blocking(move || source(&st, &kind, &id)).await else {
        return error(StatusCode::NOT_FOUND, "not found");
    };
    let etag = format!("\"{}\"", art_hash(&meta, Some(&png)));
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let cache = if q.get("v").is_some_and(|v| !v.is_empty()) {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };
    let mut r = (StatusCode::OK, png.as_ref().clone()).into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    r
}

/// `sheetRowFrom`: the stored row for a posted sheet, or why not. Blocking (PNG decode+encode).
pub fn sheet_row_from(body: &[u8], meta_raw: Option<&str>, fallback: (i64, i64)) -> Result<AssetRow, String> {
    let meta_raw = meta_raw.filter(|m| !m.is_empty()).ok_or("missing sheet metadata")?;
    if meta_raw.len() > MAX_META_BYTES {
        return Err("sheet metadata too long".into());
    }
    let meta: Value = serde_json::from_str(meta_raw).map_err(|_| "sheet metadata is not JSON")?;
    if !meta.is_object() {
        return Err("sheet metadata is not an object".into());
    }
    let claimed = meta.get("spec").and_then(|s| s.get("frame"));
    let dim = |k: &str, d: i64| {
        claimed
            .and_then(|f| f.get(k))
            .filter(|v| v.is_i64() || v.is_u64())
            .and_then(Value::as_i64)
            .unwrap_or(d)
    };
    let (fw, fh) = (dim("w", fallback.0), dim("h", fallback.1));
    let sheet = sheet_from_png(body, fw, fh)?;
    // Only the three named fields are kept: anything else in the header has nowhere to go.
    let mut kept = json!({ "name": meta.get("name").cloned().unwrap_or(Value::Null) });
    for k in ["spec", "petConfig"] {
        if let Some(v) = meta.get(k) {
            kept[k] = v.clone();
        }
    }
    if !valid_sheet_meta(&mut kept, sheet.frames as i64) {
        return Err("invalid name, spec or pet config".into());
    }
    kept["frame"] = json!({ "w": fw, "h": fh });
    kept["dirs"] = json!(sheet.dirs);
    Ok(AssetRow {
        meta: kept,
        png: Some(sheet.png),
    })
}

fn meta_header(headers: &HeaderMap) -> Option<String> {
    headers
        .get(META_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

/// A viewer's own avatar. No id in the path or the payload: it is whoever is signed in.
async fn save_avatar(State(state): St, Viewer(u): Viewer, headers: HeaderMap, body: Bytes) -> Response {
    let meta = meta_header(&headers);
    let st = state.clone();
    blocking(move || {
        let row = match sheet_row_from(&body, meta.as_deref(), CHAR_FRAME) {
            Ok(r) => r,
            Err(e) => return error(StatusCode::BAD_REQUEST, e),
        };
        if let Err(e) = st.app.save_asset(PLAYER_AVATAR, &u.user_id, &row) {
            tracing::error!("save avatar: {e}");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "could not save");
        }
        st.bus.emit(ControlEvent::AvatarChanged { user_id: u.user_id });
        Json(json!({ "ok": true })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

/// A gallery skin or a pet — `gallery.edit`, i.e. a global admin.
async fn save_asset(
    State(state): St,
    Viewer(u): Viewer,
    Path((ty, name)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !u.is_admin {
        return error(StatusCode::FORBIDDEN, "forbidden");
    }
    if !ASSET_TYPES.contains(&ty.as_str()) {
        return error(StatusCode::BAD_REQUEST, "unknown type");
    }
    let name_ok = (1..=40).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'-'));
    if !name_ok {
        return error(StatusCode::BAD_REQUEST, "bad name");
    }
    let frame = if ty == "pet" { PET_FRAME } else { CHAR_FRAME };
    let meta = meta_header(&headers);
    let st = state.clone();
    blocking(move || {
        let row = match sheet_row_from(&body, meta.as_deref(), frame) {
            Ok(r) => r,
            Err(e) => return error(StatusCode::BAD_REQUEST, e),
        };
        if let Err(e) = st.app.save_asset(&ty, &name, &row) {
            tracing::error!("save asset: {e}");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "could not save");
        }
        st.bundle.invalidate();
        st.bus.emit(ControlEvent::AssetChanged { asset_type: ty });
        Json(json!({ "ok": true })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}
