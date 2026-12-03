//! The OIDC routes — a port of `server/src/oidc/routes.ts`. All of them are reachable without a
//! session (they are how a caller without one gets one) and each authorizes itself; the link
//! routes resolve the caller from its own session, and the confirmation is authorized by its
//! one-time token alone (it may be posted from a system browser with no session here).

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base64::Engine;
use serde_json::{Value, json};

use super::pending::{Outcome, PAIRING_POLL_INTERVAL_S, PAIRING_TTL_MS, Poll, code_challenge};
use super::{Endpoints, OidcConfig, discover, oidc_config, presentation, provision};
use crate::ApiState;
use crate::auth_routes::login_page_html;
use crate::gate::{Viewer, blocking, cookie, error, session_cookie};
use crate::text::escape_html;

type St = State<Arc<ApiState>>;

const STATE_COOKIE: &str = "pixel_oauth_state";
const STATE_COOKIE_MAX_AGE_S: i64 = 10 * 60;
/// The detail is logged, never shown.
const GENERIC_FAILURE: &str = "Signing in with the identity provider failed. Try again, or use a password.";

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/auth/oauth/config", get(config))
        .route("/auth/oauth/start", get(start))
        .route("/auth/oauth/callback", get(callback))
        .route("/desktop/oauth/start", post(desktop_start))
        .route("/desktop/oauth/token", post(desktop_token))
        .route("/auth/oauth/link/status", get(link_status))
        .route("/auth/oauth/link/start", post(link_start))
        .route("/auth/oauth/link/poll", post(link_poll))
        .route("/auth/oauth/link/confirm", post(link_confirm))
        .route("/auth/oauth/link/disconnect", post(link_disconnect))
}

fn not_configured() -> Response {
    error(StatusCode::NOT_FOUND, "no identity provider is configured")
}

fn state_cookie(headers: &HeaderMap, state: &str) -> HeaderValue {
    let secure = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()) == Some("https");
    HeaderValue::from_str(&format!(
        "{STATE_COOKIE}={state}; Path=/auth/oauth; Max-Age={STATE_COOKIE_MAX_AGE_S}; HttpOnly; SameSite=Lax{}",
        if secure { "; Secure" } else { "" }
    ))
    .expect("ascii")
}

fn clear_state_cookie(r: &mut Response) {
    r.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_static("pixel_oauth_state=; Path=/auth/oauth; Max-Age=0; HttpOnly; SameSite=Lax"),
    );
}

/// The provider URL a browser is sent to. PKCE regardless of a client secret: it binds the code to
/// THIS flow.
fn authorize_url(cfg: &OidcConfig, e: &Endpoints, state: &str, nonce: &str, verifier: &str) -> String {
    let Ok(mut u) = url::Url::parse(&e.authorization) else {
        return e.authorization.clone();
    };
    u.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", &cfg.redirect_uri)
        .append_pair("scope", &cfg.scopes)
        .append_pair("state", state)
        .append_pair("nonce", nonce)
        .append_pair("code_challenge", &code_challenge(verifier))
        .append_pair("code_challenge_method", "S256");
    u.to_string()
}

/// Redeem the code (blocking). Returns (access token, id token).
fn exchange_code(
    cfg: &OidcConfig,
    e: &Endpoints,
    code: &str,
    verifier: &str,
) -> Result<(String, Option<String>), String> {
    let mut req = super::http_agent()
        .post(&e.token)
        .header("content-type", "application/x-www-form-urlencoded");
    if let Some(secret) = &cfg.client_secret {
        let enc = |s: &str| percent_encoding::utf8_percent_encode(s, crate::art::bundle::URI_COMPONENT).to_string();
        let basic =
            base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", enc(&cfg.client_id), enc(secret)));
        req = req.header("authorization", &format!("Basic {basic}"));
    }
    let body = form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("redirect_uri", &cfg.redirect_uri)
        .append_pair("code_verifier", verifier)
        .append_pair("client_id", &cfg.client_id)
        .finish();
    let json = super::finish_json(req.send(body.as_bytes())).map_err(|e2| format!("{}: {e2}", e.token))?;
    let access = json
        .get("access_token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if access.is_empty() {
        return Err("the token endpoint returned no access_token".into());
    }
    Ok((access, json.get("id_token").and_then(Value::as_str).map(str::to_owned)))
}

/// The ID token's payload, unverified — trusted only because this server fetched it itself over
/// TLS from the token endpoint (OIDC §3.1.3.7). Bounded.
fn id_token_claims(t: Option<&str>) -> Option<Value> {
    let parts: Vec<&str> = t?.split('.').collect();
    if parts.len() != 3 || parts[1].len() > 8192 {
        return None;
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(parts[1].trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

async fn config(State(state): St) -> Response {
    let st = state.clone();
    blocking(move || {
        let p = presentation(&st);
        Json(json!({ "enabled": p.button_visible, "label": p.label })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn start(State(state): St, headers: HeaderMap) -> Response {
    let st = state.clone();
    blocking(move || {
        let Some(cfg) = oidc_config(&st) else {
            return not_configured();
        };
        match discover(&st, &cfg) {
            Ok(e) => {
                let f = st.oidc_pending.create_flow(None, None);
                let mut r = Redirect::to(&authorize_url(&cfg, &e, &f.state, &f.nonce, &f.verifier)).into_response();
                r.headers_mut()
                    .insert(header::SET_COOKIE, state_cookie(&headers, &f.state));
                r
            }
            Err(err) => {
                tracing::error!("[oidc] cannot start a login: {err}");
                (StatusCode::BAD_GATEWAY, Html(login_page_html(&st, GENERIC_FAILURE))).into_response()
            }
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

fn pairing_start(st: &ApiState, link_user: Option<String>) -> Response {
    let Some(cfg) = oidc_config(st) else {
        return not_configured();
    };
    match discover(st, &cfg) {
        Ok(e) => {
            let code = st.oidc_pending.create_pairing();
            let f = st.oidc_pending.create_flow(Some(code.clone()), link_user);
            Json(json!({
                "authUrl": authorize_url(&cfg, &e, &f.state, &f.nonce, &f.verifier),
                "deviceCode": code,
                "intervalSeconds": PAIRING_POLL_INTERVAL_S,
                "expiresInSeconds": PAIRING_TTL_MS / 1000,
                "label": presentation(st).label,
            }))
            .into_response()
        }
        Err(err) => {
            tracing::error!("[oidc] cannot start a pairing: {err}");
            error(StatusCode::BAD_GATEWAY, GENERIC_FAILURE)
        }
    }
}

/// Anonymous by necessity (how the app signs in); hands out nothing until a login completes.
async fn desktop_start(State(state): St) -> Response {
    let st = state.clone();
    blocking(move || pairing_start(&st, None)).await.unwrap_or_else(|r| r)
}

fn device_code(body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| {
            v.get("deviceCode")
                .and_then(Value::as_str)
                .map(|s| s.chars().take(128).collect())
        })
        .unwrap_or_default()
}

/// The device code is the credential, consumed on success: a token exactly once.
async fn desktop_token(State(state): St, body: axum::body::Bytes) -> Response {
    if body.len() > 1024 {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    match state.oidc_pending.poll(&device_code(&body)) {
        Poll::Pending => (StatusCode::ACCEPTED, Json(json!({ "status": "pending" }))).into_response(),
        Poll::Error(e) => error(StatusCode::UNAUTHORIZED, e),
        Poll::Ready(sid) => Json(json!({ "token": sid })).into_response(),
        Poll::Linked => error(StatusCode::BAD_REQUEST, "that request is not a sign-in"),
    }
}

async fn link_status(State(state): St, Viewer(u): Viewer) -> Response {
    let st = state.clone();
    blocking(move || {
        let p = presentation(&st);
        let link = provision::link_for(&st.db, &u.user_id);
        let has_pw = st.users.get(&u.user_id).is_some_and(|x| x.has_password);
        Json(json!({
            "enabled": p.button_visible,
            "label": p.label,
            "linked": link.is_some(),
            "connectedAt": link.as_ref().map(|l| l.1),
            "canDisconnect": link.is_some() && has_pw,
            "disconnectBlockedReason": (link.is_some() && !has_pw)
                .then(|| format!("{} is the only way into this account. Set a password first.", p.label)),
        }))
        .into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

/// The target account is taken from the SESSION and kept server-side in the flow.
async fn link_start(State(state): St, Viewer(u): Viewer) -> Response {
    let st = state.clone();
    blocking(move || {
        if oidc_config(&st).is_none() {
            return not_configured();
        }
        if provision::link_for(&st.db, &u.user_id).is_some() {
            return error(
                StatusCode::CONFLICT,
                format!("This account is already connected to {}.", presentation(&st).label),
            );
        }
        pairing_start(&st, Some(u.user_id))
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn link_poll(State(state): St, Viewer(_u): Viewer, body: axum::body::Bytes) -> Response {
    if body.len() > 1024 {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    match state.oidc_pending.poll(&device_code(&body)) {
        Poll::Pending => (StatusCode::ACCEPTED, Json(json!({ "status": "pending" }))).into_response(),
        Poll::Linked => Json(json!({ "status": "linked" })).into_response(),
        Poll::Error(e) => error(StatusCode::BAD_REQUEST, e),
        Poll::Ready(_) => error(StatusCode::BAD_REQUEST, "that request is not a link"),
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct ConfirmForm {
    token: String,
}

/// Authorized by the one-time token alone — see the module header.
async fn link_confirm(State(state): St, Form(f): Form<ConfirmForm>) -> Response {
    let st = state.clone();
    blocking(move || {
        let token: String = f.token.chars().take(256).collect();
        let Some(p) = st.oidc_pending.take_link(&token) else {
            return (
                StatusCode::BAD_REQUEST,
                Html(result_page(
                    "This confirmation has expired — start again from Settings.",
                    false,
                )),
            )
                .into_response();
        };
        let label = presentation(&st).label;
        match provision::link_account(&st.db, &p.user_id, &p.subject, &label) {
            Err(e) => {
                if let Some(d) = &p.device_code {
                    st.oidc_pending.complete_pairing(d, Outcome::Error(e.clone()));
                }
                (StatusCode::CONFLICT, Html(result_page(&e, false))).into_response()
            }
            Ok(_) => {
                if let Some(d) = &p.device_code {
                    st.oidc_pending.complete_pairing(d, Outcome::Linked);
                }
                Html(result_page(
                    &format!(
                        "Connected. You can close this tab — {label} now signs you in as \"{}\".",
                        p.user_id
                    ),
                    true,
                ))
                .into_response()
            }
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn link_disconnect(State(state): St, Viewer(u): Viewer) -> Response {
    let st = state.clone();
    blocking(move || {
        let label = presentation(&st).label;
        match provision::unlink_account(&st.db, &u.user_id, &label) {
            Ok(()) => Json(json!({ "ok": true })).into_response(),
            Err(e) => error(StatusCode::BAD_REQUEST, e),
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct CallbackQuery {
    state: String,
    code: String,
    error: String,
}

async fn callback(State(state): St, headers: HeaderMap, Query(q): Query<CallbackQuery>) -> Response {
    let st = state.clone();
    blocking(move || handle_callback(&st, &headers, q))
        .await
        .unwrap_or_else(|r| r)
}

fn handle_callback(st: &ApiState, headers: &HeaderMap, q: CallbackQuery) -> Response {
    let Some(cfg) = oidc_config(st) else {
        return not_configured();
    };
    let state: String = q.state.chars().take(256).collect();
    let code: String = q.code.chars().take(4096).collect();
    let provider_error: String = q.error.chars().take(128).collect();
    let cookie_state = cookie(headers, STATE_COOKIE);
    let flow = st.oidc_pending.take_flow(&state);
    let device = flow.as_ref().and_then(|f| f.device_code.clone());
    let fail = |msg: &str, log: &str, status: u16| -> Response {
        tracing::warn!("[oidc] login failed: {log}");
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST);
        let mut r = if let Some(d) = &device {
            st.oidc_pending.complete_pairing(d, Outcome::Error(msg.to_owned()));
            (status, Html(result_page(msg, false))).into_response()
        } else {
            (status, Html(login_page_html(st, msg))).into_response()
        };
        clear_state_cookie(&mut r);
        r
    };
    let Some(flow) = flow else {
        return fail(GENERIC_FAILURE, "unknown or expired state", 400);
    };
    // The cookie makes this browser's callback its own (login CSRF).
    if flow.device_code.is_none() && cookie_state.as_deref() != Some(flow.state.as_str()) {
        return fail(
            GENERIC_FAILURE,
            "the state cookie does not match the callback state",
            400,
        );
    }
    if !provider_error.is_empty() {
        let denied = provider_error == "access_denied";
        return fail(
            if denied {
                "The identity provider refused this sign-in."
            } else {
                GENERIC_FAILURE
            },
            &format!("the provider answered error={provider_error}"),
            if denied { 403 } else { 400 },
        );
    }
    if code.is_empty() {
        return fail(GENERIC_FAILURE, "the callback carried no code", 400);
    }
    let fetched = discover(st, &cfg).and_then(|e| {
        let (access, id) = exchange_code(&cfg, &e, &code, &flow.verifier)?;
        let info = super::fetch_json_bounded(
            super::http_agent()
                .get(&e.userinfo)
                .header("authorization", &format!("Bearer {access}")),
        )?;
        Ok((info, id))
    });
    let (info, id_token) = match fetched {
        Ok(v) => v,
        Err(e) => return fail(GENERIC_FAILURE, &e, 502),
    };
    let id_claims = id_token_claims(id_token.as_deref());
    let claims = match provision::read_claims(&info, &cfg, id_claims.as_ref()) {
        Ok(c) => c,
        Err(e) => return fail(&e, &format!("unusable claims: {e}"), 400),
    };
    if let Some(idc) = &id_claims {
        if let Some(n) = idc.get("nonce").and_then(Value::as_str)
            && n != flow.nonce
        {
            return fail(GENERIC_FAILURE, "the ID token nonce does not match the flow", 400);
        }
        if let Some(s) = idc.get("sub").and_then(Value::as_str)
            && s != claims.sub
        {
            return fail(
                GENERIC_FAILURE,
                "the ID token subject does not match the userinfo subject",
                400,
            );
        }
    }
    // A link stops one step short of writing anything: the next page names both and asks.
    if let Some(target) = &flow.link_user_id {
        let Some(owner) = st.users.get(target) else {
            return fail("That account no longer exists.", "link target is gone", 404);
        };
        let name = [&claims.preferred_username, &claims.email, &claims.name, &claims.sub]
            .into_iter()
            .find(|s| !s.is_empty())
            .cloned()
            .unwrap_or_default();
        let p = st.oidc_pending.create_link(
            owner.user_id.clone(),
            claims.sub.clone(),
            name,
            flow.device_code.clone(),
        );
        let mut r = Html(confirm_link_page(
            &p.token,
            &p.provider_name,
            &owner.user_id,
            &presentation(st).label,
        ))
        .into_response();
        clear_state_cookie(&mut r);
        return r;
    }
    let (user_id, created) = match provision::resolve_user(&st.db, &claims, &cfg) {
        Ok(v) => v,
        Err((status, e)) => return fail(&e, &format!("provisioning refused: {e}"), status),
    };
    tracing::info!(
        "[oidc] signed in \"{user_id}\"{}",
        if created { " (new account)" } else { "" }
    );
    let sid = match st.auth.create_session(&user_id) {
        Ok(s) => s,
        Err(e) => return fail(GENERIC_FAILURE, &e, 500),
    };
    if let Some(d) = &flow.device_code {
        // The session goes to the app's own poll; the token never touches the URL.
        st.oidc_pending.complete_pairing(d, Outcome::Sid(sid));
        let mut r = Html(result_page(
            "You are signed in — you can close this tab and return to the app.",
            true,
        ))
        .into_response();
        clear_state_cookie(&mut r);
        return r;
    }
    let mut r = Redirect::to("/").into_response();
    *r.status_mut() = StatusCode::SEE_OTHER;
    clear_state_cookie(&mut r);
    r.headers_mut()
        .append(header::SET_COOKIE, session_cookie(headers, &sid));
    r
}

fn result_page(message: &str, ok: bool) -> String {
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>pixel-agents — sign-in</title>
<style>html,body{{height:100%;margin:0}}body{{background:#141312;color:#f1efec;
font-family:ui-monospace,monospace;display:flex;align-items:center;justify-content:center;text-align:center}}
div{{background:#1c1a19;border:2px solid #0a0908;border-radius:0.6rem;padding:24px 28px;max-width:26rem;
box-shadow:inset 0 2px 0 #292725,inset 0 -3px 0 #030303,0 12px 28px rgba(0,0,0,.55)}}
h3{{margin:0 0 10px;color:#f5f3f0}}p{{margin:0;color:{};line-height:1.5}}</style>
</head><body><div><h3>pixel-agents</h3><p>{}</p></div></body></html>"#,
        if ok { "#adb0b2" } else { "#f6cdd4" },
        escape_html(message)
    )
}

fn confirm_link_page(token: &str, provider_name: &str, account: &str, label: &str) -> String {
    let (t, n, a, l) = (
        escape_html(token),
        escape_html(provider_name),
        escape_html(account),
        escape_html(label),
    );
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>pixel-agents — connect account</title>
<style>html,body{{height:100%;margin:0}}body{{background:#141312;color:#f1efec;
font-family:ui-monospace,monospace;display:flex;align-items:center;justify-content:center;text-align:center}}
form{{background:#1c1a19;border:2px solid #0a0908;border-radius:0.6rem;padding:24px 28px;max-width:28rem;
box-shadow:inset 0 2px 0 #292725,inset 0 -3px 0 #030303,0 12px 28px rgba(0,0,0,.55)}}
h3{{margin:0 0 10px;color:#f5f3f0}}p{{margin:0 0 16px;color:#adb0b2;line-height:1.55}}
b{{color:#f1efec}}
button{{background:#c51a1b;color:#fff;border:2px solid #0a0908;border-radius:0.45rem;padding:10px 18px;
font:bold 14px ui-monospace,monospace;cursor:pointer;box-shadow:inset 0 2px 0 #e2585a,inset 0 -3px 0 #5c0f10}}
button:hover{{background:#d42021}}
.warn{{color:#e6c48f;font-size:13px;margin:14px 0 0;line-height:1.5}}</style></head><body>
<form method="post" action="/auth/oauth/link/confirm"><h3>pixel-agents</h3>
<p>Connect the {l} account <b>{n}</b> to the pixel-agents account
<b>{a}</b>?<br>After this, signing in with {l} signs you in as
<b>{a}</b>.</p>
<input type="hidden" name="token" value="{t}">
<div><button type="submit">Connect</button></div>
<p class="warn">If <b>{a}</b> is not your account, close this tab instead — somebody
else would be signing in as you.</p></form></body></html>"#
    )
}
