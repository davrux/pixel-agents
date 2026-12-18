//! Who a request is, and the session gate — the request half of `server/src/auth.ts`
//! (`userIdFromCookie`, `userIdFromBearer`, the GET gate) plus `isPublicGet`.
//!
//! Every access decision comes from the session (cookie in a browser, `Authorization: Bearer` on
//! the desktop and the native client), resolved server-side on every request — a disabled or
//! deleted account has no session from the next request on. Nothing a client sends names who it
//! is. Routes that a caller WITHOUT a session must reach (sign-in, the guest meeting page, the
//! OIDC callback, the zone push with its admin token) authorize themselves and are mounted
//! without [`require_session`]; everything else that answers a GET sits behind it.

use std::sync::Arc;

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde_json::json;

use crate::ApiState;
use crate::auth::{COOKIE_MAX_AGE_SECS, SESSION_COOKIE, SESSION_TTL_MS, User};

/// `parseCookies(...)[pixel_stream_sid]` (values are URI-decoded, as Express does).
pub fn cookie_sid(headers: &HeaderMap) -> Option<String> {
    cookie(headers, SESSION_COOKIE)
}

/// One cookie by name.
pub fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(header::COOKIE).iter().find_map(|v| {
        v.to_str().ok()?.split(';').find_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k.trim() == name).then(|| {
                percent_encoding::percent_decode_str(v.trim())
                    .decode_utf8_lossy()
                    .into_owned()
            })
        })
    })
}

/// The opaque sid from `Authorization: Bearer <sid>`.
pub fn bearer(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ").filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The signed-in account, by cookie first and then bearer. Runs the lookup on the blocking pool.
pub async fn request_user(state: &Arc<ApiState>, headers: &HeaderMap) -> Option<User> {
    request_session(state, headers).await.map(|(u, _)| u)
}

/// [`request_user`], plus the cookie's sid when it was the COOKIE that signed the request in —
/// what the gate needs to re-send that cookie, and never a bearer (that would turn a desktop token
/// into a browser cookie).
async fn request_session(state: &Arc<ApiState>, headers: &HeaderMap) -> Option<(User, Option<String>)> {
    let cookie = cookie_sid(headers);
    let bearer = bearer(headers);
    if cookie.is_none() && bearer.is_none() {
        return None;
    }
    let st = state.clone();
    tokio::task::spawn_blocking(move || {
        cookie
            .and_then(|sid| st.auth.session_user(&sid).map(|u| (u, Some(sid))))
            .or_else(|| bearer.and_then(|sid| st.auth.session_user(&sid)).map(|u| (u, None)))
    })
    .await
    .ok()
    .flatten()
}

/// A handler argument that is the signed-in account, or a 401 `{ error: 'unauthorized' }`.
pub struct Viewer(pub User);

impl FromRequestParts<Arc<ApiState>> for Viewer {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<ApiState>) -> Result<Self, Self::Rejection> {
        if let Some(u) = parts.extensions.get::<User>() {
            return Ok(Viewer(u.clone()));
        }
        match request_user(state, &parts.headers).await {
            Some(u) => Ok(Viewer(u)),
            None => Err(unauthorized()),
        }
    }
}

/// The signed-in account, if any.
pub struct MaybeViewer(pub Option<User>);

impl FromRequestParts<Arc<ApiState>> for MaybeViewer {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<ApiState>) -> Result<Self, Self::Rejection> {
        if let Some(u) = parts.extensions.get::<User>() {
            return Ok(MaybeViewer(Some(u.clone())));
        }
        Ok(MaybeViewer(request_user(state, &parts.headers).await))
    }
}

/// A global admin, resolved from the session (`adminApi`'s guard): 401 without a session, 403
/// without the role.
pub struct Admin(pub User);

impl FromRequestParts<Arc<ApiState>> for Admin {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<ApiState>) -> Result<Self, Self::Rejection> {
        let Viewer(u) = Viewer::from_request_parts(parts, state).await?;
        if u.is_admin {
            Ok(Admin(u))
        } else {
            Err(error(StatusCode::FORBIDDEN, "forbidden"))
        }
    }
}

pub fn unauthorized() -> Response {
    error(StatusCode::UNAUTHORIZED, "unauthorized")
}

/// `{ error }` with a status — the shape every JSON route answers a refusal with.
pub fn error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, axum::Json(json!({ "error": msg.into() }))).into_response()
}

/// `isPublicGet`, for this stack: what an anonymous GET may reach, each entry for a reason.
///
/// The sign-in and register pages (self-contained, they are what an ungated navigation is
/// answered with), `/health`, and the client BUILD (`/pkg/` for the WASM client, `/fonts/` the
/// sign-in pages load) — which by contract carry no world data and no secret. Routes registered
/// "before the gate" in TypeScript are mounted outside [`require_session`] instead and authorize
/// themselves, so they need no entry here.
pub fn is_public_get(path: &str) -> bool {
    if matches!(path, "/login" | "/health" | "/register") {
        return true;
    }
    if path.starts_with("/assets/tiled/") || path.starts_with("/arcade/content/") {
        return false;
    }
    ["/pkg/", "/fonts/"].iter().any(|d| path.starts_with(d)) || path.ends_with(".ico") || path.ends_with(".webmanifest")
}

/// The gate for routes that need a session: the account goes into the request's extensions, a
/// navigation without one gets the sign-in page (or, with SSO-first, the provider), and anything
/// else an honest 401 — never HTML-as-200 to a client that would cache it as data.
pub async fn require_session(State(state): State<Arc<ApiState>>, mut req: Request, next: Next) -> Response {
    if req.method() == axum::http::Method::GET && is_public_get(req.uri().path()) {
        return next.run(req).await;
    }
    match request_session(&state, req.headers()).await {
        Some((u, cookie)) => {
            // A signed-in page load re-sends the cookie, so the browser's 400-day clock restarts
            // with each visit and only the row's sliding TTL ever ends a session. Navigations
            // only: a Set-Cookie on every asset and API response would sit on cacheable bytes.
            let refresh = cookie.filter(|_| req.method() == axum::http::Method::GET && wants_html(req.headers()));
            let refresh = refresh.map(|sid| session_cookie(req.headers(), &sid));
            req.extensions_mut().insert(u);
            let mut res = next.run(req).await;
            if let Some(c) = refresh {
                res.headers_mut().append(header::SET_COOKIE, c);
            }
            res
        }
        None => {
            if req.method() == axum::http::Method::GET && wants_html(req.headers()) {
                let st = state.clone();
                let (auto, page) = tokio::task::spawn_blocking(move || {
                    let p = crate::oidc::presentation(&st);
                    (p.auto_redirect, crate::auth_routes::login_page_html(&st, ""))
                })
                .await
                .unwrap_or((false, String::new()));
                if auto {
                    return Redirect::to("/auth/oauth/start").into_response();
                }
                return Html(page).into_response();
            }
            unauthorized()
        }
    }
}

/// A navigation, as opposed to a programmatic fetch.
fn wants_html(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/html"))
}

/// The session cookie, `Secure` when the request came in over TLS (here: via the proxy). Its
/// lifetime is the browser's ([`COOKIE_MAX_AGE_SECS`]), not the session's: the row decides.
pub fn session_cookie(headers: &HeaderMap, sid: &str) -> HeaderValue {
    let secure = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()) == Some("https");
    let c = format!(
        "{SESSION_COOKIE}={sid}; Path=/; Max-Age={COOKIE_MAX_AGE_SECS}; HttpOnly; SameSite=Lax{}",
        if secure { "; Secure" } else { "" }
    );
    HeaderValue::from_str(&c).expect("cookie is ASCII")
}

/// Run blocking work (SQLite, scrypt, PNG) off the async workers. A panic becomes a 500.
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Response> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "internal error"))
}

/// The host a request addressed (for the otpauth account label).
pub fn host_of(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .map(|h| h.split(':').next().unwrap_or(h).to_owned())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "localhost".into())
}

/// `Cache-Control: no-store`, for anything carrying a secret the user sees once.
pub fn no_store(mut r: Response) -> Response {
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub const SESSION_TTL_SECS: i64 = SESSION_TTL_MS / 1000;

/// Whether a guest on a shared database (`PIXEL_RS_SHARED_DB`) refuses this request: a change to
/// state the Node server keeps in memory — the admin surface (zones, rights, users, sign-in,
/// quotes, meeting rooms), the shared art gallery, television pictures and map/tileset pushes.
/// Reads, sign-in and personal data (own avatar, prefs, 2FA, arcade saves) are not refused.
pub fn guest_refuses(method: &axum::http::Method, path: &str) -> bool {
    use axum::http::Method;
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    ["/admin/", "/art/asset/", "/tv/screen", "/tiled/"]
        .iter()
        .any(|p| path.starts_with(p))
}

/// Middleware form of [`guest_refuses`]; a no-op unless the server is a guest.
pub async fn guest_refuse(State(state): State<Arc<ApiState>>, req: Request, next: Next) -> Response {
    if state.config.shared_db && guest_refuses(req.method(), req.uri().path()) {
        return (
            StatusCode::CONFLICT,
            axum::Json(json!({
                "error": "This server shares its world data with the main server: make this change there."
            })),
        )
            .into_response();
    }
    next.run(req).await
}

#[cfg(test)]
mod guest_tests {
    use axum::http::Method;

    use super::guest_refuses;

    #[test]
    fn shared_writes_refused_personal_ones_not() {
        assert!(guest_refuses(&Method::PUT, "/admin/zone/uponu/private"));
        assert!(guest_refuses(&Method::PATCH, "/admin/users/ann"));
        assert!(guest_refuses(&Method::POST, "/art/asset/character/char_1"));
        assert!(guest_refuses(&Method::POST, "/tiled/zone"));
        assert!(guest_refuses(&Method::POST, "/tv/screen"));
        assert!(!guest_refuses(&Method::GET, "/admin/users"));
        assert!(!guest_refuses(&Method::POST, "/art/avatar"));
        assert!(!guest_refuses(&Method::POST, "/login"));
        assert!(!guest_refuses(&Method::POST, "/account/totp/setup"));
    }
}
