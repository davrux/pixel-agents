//! `POST /tv/screen`, `POST /tv/screen/clear` and the capability GET — `server/src/tvScreenApi.ts`.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use super::{
    TV_MAX_FRAME_H, TV_MAX_FRAME_W, TV_MAX_FRAMES, TV_UPLOAD_HEADER, is_screen_key, store, tv_frame_delay, tv_grid,
};
use crate::ApiState;
use crate::art::sheet_png::{MAX_TV_PNG_BYTES, ScreenBounds, screen_from_png};
use crate::bus::ControlEvent;
use crate::gate::{Viewer, blocking, error};

type St = State<Arc<ApiState>>;
const MAX_META_BYTES: usize = 2048;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/tv/screen", post(upload))
        .route("/tv/screen/clear", post(clear))
        .layer(DefaultBodyLimit::max(MAX_TV_PNG_BYTES))
}

pub fn gated_routes() -> Router<Arc<ApiState>> {
    Router::new().route("/tv/{zone}/{screen}/{hash}", get(fetch))
}

fn read_meta(headers: &HeaderMap) -> Option<Map<String, Value>> {
    let raw = headers.get(TV_UPLOAD_HEADER)?.to_str().ok()?;
    if raw.is_empty() || raw.len() > MAX_META_BYTES {
        return None;
    }
    match serde_json::from_str(raw).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

fn ticket_str(m: &Map<String, Value>) -> String {
    match m.get("ticket") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => v.to_string(),
        _ => String::new(),
    }
}

fn num(v: Option<&Value>) -> i64 {
    // Number(x) then the integer check of screenFromPng: a fraction is refused, not rounded.
    match v.and_then(Value::as_f64) {
        Some(f) if f.fract() == 0.0 && f.abs() < 1e9 => f as i64,
        _ => -1,
    }
}

async fn upload(State(state): St, Viewer(u): Viewer, headers: HeaderMap, body: Bytes) -> Response {
    let Some(meta) = read_meta(&headers) else {
        return error(StatusCode::BAD_REQUEST, "missing or malformed metadata");
    };
    let raw_ticket = ticket_str(&meta);
    let st = state.clone();
    blocking(move || {
        let Some(t) = st.tv_tickets.ticket_for(&raw_ticket, &u.user_id) else {
            return error(StatusCode::FORBIDDEN, "walk up to the television again");
        };
        let delays: Vec<i64> = match meta.get("delays").and_then(Value::as_array) {
            Some(a) if !a.is_empty() && a.len() <= TV_MAX_FRAMES as usize => a.iter().map(tv_frame_delay).collect(),
            _ => return error(StatusCode::BAD_REQUEST, "bad frame count"),
        };
        let (fw, fh) = (num(meta.get("frameW")), num(meta.get("frameH")));
        let largest = tv_grid(TV_MAX_FRAME_W, TV_MAX_FRAME_H, TV_MAX_FRAMES);
        let bounds = ScreenBounds {
            max_w: TV_MAX_FRAME_W,
            max_h: TV_MAX_FRAME_H,
            max_frames: TV_MAX_FRAMES,
            max_pixels: largest.0 as u64 * largest.1 as u64,
        };
        let png = match screen_from_png(&body, (fw, fh, delays.len() as i64), bounds, tv_grid) {
            Ok(p) => p,
            Err(e) => return error(StatusCode::BAD_REQUEST, e),
        };
        store::set(&st.db, &t.zone_id, &t.screen, &png, fw, fh, &delays);
        st.tv_tickets.consume(&raw_ticket);
        tracing::info!(
            "[tv] {} put {} frame(s) on {}/{}",
            u.user_id,
            delays.len(),
            t.zone_id,
            t.screen
        );
        st.bus.emit(ControlEvent::TvScreenChanged {
            zone_id: t.zone_id,
            screen: t.screen,
        });
        Json(json!({ "ok": true })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn clear(State(state): St, Viewer(u): Viewer, headers: HeaderMap) -> Response {
    let raw_ticket = read_meta(&headers).map(|m| ticket_str(&m)).unwrap_or_default();
    let st = state.clone();
    blocking(move || {
        let Some(t) = st.tv_tickets.ticket_for(&raw_ticket, &u.user_id) else {
            return error(StatusCode::FORBIDDEN, "walk up to the television again");
        };
        store::clear(&st.db, &t.zone_id, &t.screen);
        st.tv_tickets.consume(&raw_ticket);
        tracing::info!("[tv] {} switched off {}/{}", u.user_id, t.zone_id, t.screen);
        st.bus.emit(ControlEvent::TvScreenChanged {
            zone_id: t.zone_id,
            screen: t.screen,
        });
        Json(json!({ "ok": true })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

/// Only the CURRENT picture: an old URL is a 404, not a way back to what was replaced.
async fn fetch(
    State(state): St,
    Viewer(_u): Viewer,
    Path((zone, screen, hash)): Path<(String, String, String)>,
) -> Response {
    let zone: String = zone.chars().take(64).collect();
    let hash_ok = hash.len() == 24 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !is_screen_key(&screen) || !hash_ok {
        return StatusCode::NOT_FOUND.into_response();
    }
    let st = state.clone();
    let tv = blocking(move || store::get(&st.db, &zone, &screen))
        .await
        .ok()
        .flatten();
    let Some(tv) = tv.filter(|t| t.hash == hash) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut r = (StatusCode::OK, tv.png).into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!("\"{hash}\"")) {
        h.insert(header::ETAG, v);
    }
    r
}
