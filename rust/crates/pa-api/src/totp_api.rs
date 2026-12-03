//! Two-factor sign-in from the profile — a port of `server/src/totpApi.ts`.
//!
//! Every route resolves the caller from its session and acts on THAT account; no route takes an
//! account id. Starting an enrolment needs only the session (it changes nothing about sign-in);
//! finishing one needs the PASSWORD plus a code (the code proves the app has the secret, the
//! password that it is the owner); turning it off and new recovery codes need the password AND a
//! current code. An account with no password has nothing for 2FA to guard and is refused.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::ApiState;
use crate::gate::{Viewer, blocking, error, host_of, no_store};
use crate::totp::otpauth_uri;

type St = State<Arc<ApiState>>;
const ISSUER: &str = "pixel-agents";
const MAX_BODY: usize = 2048;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/account/totp", get(status))
        .route("/account/totp/setup", post(setup))
        .route("/account/totp/enable", post(enable))
        .route("/account/totp/cancel", post(cancel))
        .route("/account/totp/disable", post(disable))
        .route("/account/totp/recovery", post(recovery))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Body {
    password: String,
    code: Option<serde_json::Value>,
}

fn body(b: &[u8]) -> Result<Body, Response> {
    if b.len() > MAX_BODY {
        return Err(StatusCode::PAYLOAD_TOO_LARGE.into_response());
    }
    Ok(serde_json::from_slice(b).unwrap_or_default())
}

fn code_str(b: &Body) -> String {
    match &b.code {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The QR code of the otpauth URI, as SVG.
fn qr_svg(uri: &str) -> String {
    qrcode::QrCode::with_error_correction_level(uri, qrcode::EcLevel::M)
        .map(|c| c.render::<qrcode::render::svg::Color>().quiet_zone(true).build())
        .unwrap_or_default()
}

async fn status(State(state): St, Viewer(u): Viewer) -> Response {
    let st = state.clone();
    blocking(move || {
        let s = st.auth.totp_status(&u.user_id);
        let has_pw = st.users.get(&u.user_id).is_some_and(|x| x.has_password);
        no_store(
            Json(json!({
                "enabled": s.enabled, "pending": s.pending,
                "recoveryCodesLeft": s.recovery_codes_left, "hasPassword": has_pw,
            }))
            .into_response(),
        )
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn setup(State(state): St, Viewer(u): Viewer, headers: HeaderMap) -> Response {
    let host = host_of(&headers);
    let st = state.clone();
    blocking(move || {
        if !st.users.get(&u.user_id).is_some_and(|x| x.has_password) {
            return error(
                StatusCode::CONFLICT,
                "Set a password first — two-factor protects signing in with it.",
            );
        }
        let Some(secret) = st.auth.totp_begin_enrolment(&u.user_id) else {
            return error(StatusCode::CONFLICT, "Two-factor sign-in is already on.");
        };
        let uri = otpauth_uri(&secret, ISSUER, &format!("{}@{host}", u.user_id));
        let svg = qr_svg(&uri);
        no_store(Json(json!({ "secret": secret, "uri": uri, "qrSvg": svg })).into_response())
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn enable(State(state): St, Viewer(u): Viewer, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    blocking(move || {
        if st.auth.totp_pending_secret(&u.user_id).is_none() {
            return error(StatusCode::CONFLICT, "Start the setup first.");
        }
        if let Err((c, m)) = st.auth.reauthenticate(&u.user_id, &b.password, None) {
            return error(StatusCode::from_u16(c).unwrap_or(StatusCode::FORBIDDEN), m);
        }
        match st.auth.totp_confirm_enrolment(&u.user_id, &code_str(&b)) {
            Some(codes) => no_store(Json(json!({ "ok": true, "recoveryCodes": codes })).into_response()),
            None => error(
                StatusCode::BAD_REQUEST,
                "That code is not right — check the time on your phone and try the next one.",
            ),
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

/// Abandon an enrolment that was never confirmed. Cannot touch an enabled one.
async fn cancel(State(state): St, Viewer(u): Viewer) -> Response {
    let st = state.clone();
    blocking(move || {
        if st.auth.totp_pending_secret(&u.user_id).is_some() {
            st.auth.totp_disable(&u.user_id);
        }
        Json(json!({ "ok": true })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

fn with_factor(st: &ApiState, user_id: &str, b: &Body) -> Result<(), Response> {
    if !st.auth.totp_enabled(user_id) {
        return Err(error(StatusCode::CONFLICT, "Two-factor sign-in is not on."));
    }
    st.auth
        .reauthenticate(user_id, &b.password, Some(&code_str(b)))
        .map_err(|(c, m)| error(StatusCode::from_u16(c).unwrap_or(StatusCode::FORBIDDEN), m))
}

async fn disable(State(state): St, Viewer(u): Viewer, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    blocking(move || {
        if let Err(r) = with_factor(&st, &u.user_id, &b) {
            return r;
        }
        st.auth.totp_disable(&u.user_id);
        Json(json!({ "ok": true })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn recovery(State(state): St, Viewer(u): Viewer, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    blocking(move || {
        if let Err(r) = with_factor(&st, &u.user_id, &b) {
            return r;
        }
        let codes = st.auth.totp_regenerate_recovery_codes(&u.user_id);
        no_store(Json(json!({ "ok": true, "recoveryCodes": codes })).into_response())
    })
    .await
    .unwrap_or_else(|r| r)
}
