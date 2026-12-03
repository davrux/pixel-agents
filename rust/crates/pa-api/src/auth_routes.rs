//! The sign-in routes — a port of `registerAuth` in `server/src/auth.ts`: `/login` (+ `/login/totp`),
//! `/register` with the admin token, `/desktop/token` (+ `/totp`, `/signout`) and `/logout`.
//!
//! This supersedes the sign-in routes `pa-server/src/http.rs` carries today (its `/login`,
//! `/login/totp`, `/logout`, `/desktop/token*` and `/desktop/logout`): mount these instead. Same
//! cookie, same JSON contract, plus the register screen and the OIDC button.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::ApiState;
use crate::auth::{FirstFactor, SESSION_COOKIE};
use crate::gate::{bearer, blocking, cookie_sid, session_cookie};
use crate::text::escape_html;
use crate::user_store::MIN_PASSWORD_LEN;

type St = State<Arc<ApiState>>;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/login", get(login_page).post(login))
        .route("/login/totp", post(login_totp))
        .route("/register", get(register_page).post(register))
        .route("/desktop/token", post(desktop_token))
        .route("/desktop/token/totp", post(desktop_token_totp))
        .route("/desktop/signout", post(desktop_signout))
        // The Rust client's earlier name for the same thing.
        .route("/desktop/logout", post(desktop_signout))
        .route("/logout", get(logout).post(logout))
}

/// The shared chrome both auth pages are served with (AGENTS.md "UI — one look for all chrome").
/// Self-contained — no script, no stylesheet to fetch — so an anonymous navigation can be
/// answered with it.
fn auth_page_html(title: &str, action: &str, err: &str, fields: &str, submit: &str, footer: &str) -> String {
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>pixel-agents — {title}</title>
<style>
@font-face{{font-family:'FS Pixel Sans';src:url('/fonts/FSPixelSansUnicode-Regular.ttf') format('truetype');
font-weight:400;font-display:swap}}
html,body{{height:100%;margin:0}}body{{background:#141312;color:#f1efec;
font-family:'FS Pixel Sans',ui-monospace,monospace;display:flex;align-items:center;justify-content:center}}
form{{background:#1c1a19;border:2px solid #0a0908;border-radius:0.6rem;padding:24px 28px;
box-shadow:inset 0 2px 0 #292725,inset 0 -3px 0 #030303,0 12px 28px rgba(0,0,0,.55)}}
h3{{margin:0 0 14px;color:#f5f3f0}}.err{{color:#f6cdd4;min-height:1.2em;margin:6px 0}}
label{{font-size:12px;color:#818586;display:block;margin:8px 0 2px;letter-spacing:1px;text-transform:uppercase}}
input{{background:#262422;color:#f1efec;border:2px solid #0a0908;border-radius:0.35rem;padding:9px;width:300px;
font:14px 'FS Pixel Sans',ui-monospace,monospace;display:block;
box-shadow:inset 0 2px 0 #4a4744,inset 0 -3px 0 #050505}}
input:focus-visible{{outline:3px solid #4998c0;outline-offset:2px}}
.hint{{color:#818586;font-size:11px;margin-top:4px;max-width:320px}}
.alt{{color:#adb0b2;font-size:11px;margin-top:14px;max-width:320px}}
.alt a{{color:#4998c0}}
button{{margin-top:14px;background:#c51a1b;color:#fff;border:2px solid #0a0908;border-radius:0.45rem;padding:10px 18px;
font:bold 14px 'FS Pixel Sans',ui-monospace,monospace;cursor:pointer;
box-shadow:inset 0 2px 0 #e2585a,inset 0 -3px 0 #5c0f10}}
button:hover{{background:#d42021}}
button:focus-visible{{outline:3px solid #4998c0;outline-offset:2px}}
a.oauth{{display:block;box-sizing:border-box;width:300px;margin:0 0 4px;padding:10px 18px;text-align:center;
text-decoration:none;background:#37342f;color:#f1efec;border:2px solid #0a0908;border-radius:0.45rem;
font:bold 14px 'FS Pixel Sans',ui-monospace,monospace;
box-shadow:inset 0 2px 0 #4a4744,inset 0 -3px 0 #050505}}
a.oauth:hover{{background:#413d38}}
a.oauth:focus-visible{{outline:3px solid #4998c0;outline-offset:2px}}
.or{{width:300px;text-align:center;color:#818586;font-size:11px;margin:10px 0 2px;letter-spacing:1px;text-transform:uppercase}}
</style></head><body>
<form method="post" action="{action}"><h3>pixel-agents</h3><div class="err">{err}</div>
{fields}
<div><button type="submit">{submit}</button></div>
<div class="alt">{footer}</div></form></body></html>"#,
        err = escape_html(err)
    )
}

const LOGIN_ID_FIELD: &str = r#"<label for="u">Login id</label>
<input id="u" name="username" type="text" placeholder="your login id" maxlength="32" autofocus autocomplete="username">"#;

/// The sign-in page. Also what a failed OIDC login is answered with. Synchronous (reads the
/// OIDC presentation settings).
pub fn login_page_html(state: &ApiState, err: &str) -> String {
    let p = crate::oidc::presentation(state);
    let provider = if p.button_visible {
        format!(
            "<a class=\"oauth\" href=\"/auth/oauth/start\">Sign in with {}</a>\n<div class=\"or\">or sign in with a password</div>",
            escape_html(&p.label)
        )
    } else {
        String::new()
    };
    auth_page_html(
        "Login",
        "/login",
        err,
        &format!(
            "{provider}{LOGIN_ID_FIELD}\n<label for=\"p\">Password</label>\n<input id=\"p\" name=\"password\" type=\"password\" placeholder=\"password\" autocomplete=\"current-password\">"
        ),
        "Sign in",
        "First time here? <a href=\"/register\">Create an account</a>.",
    )
}

/// The second step: it carries the TICKET, never the password.
fn totp_page_html(ticket: &str, err: &str) -> String {
    auth_page_html(
        "Two-factor sign-in",
        "/login/totp",
        err,
        &format!(
            r#"<input type="hidden" name="ticket" value="{}">
<label for="c">Authentication code</label>
<input id="c" name="code" type="text" inputmode="numeric" placeholder="123456" maxlength="16" autofocus autocomplete="one-time-code">
<div class="hint">The 6-digit code from your authenticator app — or one of your recovery codes.</div>"#,
            escape_html(ticket)
        ),
        "Verify",
        "<a href=\"/login\">Start over</a>",
    )
}

/// The register screen: the admin token lives HERE and nowhere else.
fn register_html(state: &ApiState, err: &str) -> String {
    let p = crate::oidc::presentation(state);
    let token_available = state.config.admin_token.is_some();
    let label = escape_html(&p.label);
    let provider = if p.button_visible {
        format!(
            "<a class=\"oauth\" href=\"/auth/oauth/start\">Sign in with {label}</a>\n<div class=\"hint\">Signing in with {label} creates your account automatically — no\nadmin token needed.</div>{}",
            if token_available {
                "<div class=\"or\">or create a local account</div>"
            } else {
                ""
            }
        )
    } else {
        String::new()
    };
    let local = if token_available {
        format!(
            r#"{LOGIN_ID_FIELD}
<label for="p">Password</label>
<input id="p" name="password" type="password" placeholder="at least {MIN_PASSWORD_LEN} characters" autocomplete="new-password">
<label for="t">Admin token</label>
<input id="t" name="token" type="password" placeholder="the server's admin token" autocomplete="off">
<div class="hint">Accounts are created with the server's admin token, and the account it
creates is an admin. Entering an existing login id with the token makes that account an admin.</div>"#
        )
    } else {
        format!(
            "<div class=\"hint\">This server has no admin token configured, so local accounts cannot be\ncreated here.{}</div>",
            if p.button_visible {
                ""
            } else {
                " Ask an administrator to set one."
            }
        )
    };
    auth_page_html(
        "Create account",
        "/register",
        err,
        &format!("{provider}{local}"),
        "Create account",
        "Already have an account? <a href=\"/login\">Sign in</a>.",
    )
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Credentials {
    username: String,
    password: String,
    token: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TicketForm {
    ticket: String,
    code: String,
}

fn status(code: u16) -> StatusCode {
    StatusCode::from_u16(code).unwrap_or(StatusCode::UNAUTHORIZED)
}

fn html(code: u16, body: String) -> Response {
    (status(code), Html(body)).into_response()
}

/// A session cookie and a 303 to the app.
fn signed_in(state: &ApiState, headers: &HeaderMap, user_id: &str) -> Response {
    match state.auth.create_session(user_id) {
        Ok(sid) => {
            let mut r = Redirect::to("/").into_response();
            *r.status_mut() = StatusCode::SEE_OTHER;
            r.headers_mut()
                .insert(header::SET_COOKIE, session_cookie(headers, &sid));
            r
        }
        Err(e) => {
            tracing::error!("create session: {e}");
            html(500, login_page_html(state, "Could not sign in — try again."))
        }
    }
}

async fn login_page(State(state): St) -> Response {
    let st = state.clone();
    match blocking(move || login_page_html(&st, "")).await {
        Ok(p) => Html(p).into_response(),
        Err(r) => r,
    }
}

async fn login(State(state): St, headers: HeaderMap, Form(f): Form<Credentials>) -> Response {
    let st = state.clone();
    blocking(move || match st.auth.verify_login(&f.username, &f.password) {
        Err((code, msg)) => html(code, login_page_html(&st, msg)),
        Ok(user_id) => match st.auth.after_first_factor(user_id) {
            FirstFactor::In(u) => signed_in(&st, &headers, &u),
            FirstFactor::Ticket(t) => html(200, totp_page_html(&t, "")),
        },
    })
    .await
    .unwrap_or_else(|r| r)
}

/// Authorizes itself: the ticket is the proof of the password step, and the account comes from
/// the ticket, never from the body.
async fn login_totp(State(state): St, headers: HeaderMap, Form(f): Form<TicketForm>) -> Response {
    let st = state.clone();
    blocking(move || match st.auth.verify_second_factor(&f.ticket, &f.code) {
        Ok(user_id) => signed_in(&st, &headers, &user_id),
        Err((code, msg, true)) => html(
            code,
            totp_page_html(&f.ticket.chars().take(64).collect::<String>(), msg),
        ),
        Err((code, msg, false)) => html(code, login_page_html(&st, msg)),
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn register_page(State(state): St) -> Response {
    let st = state.clone();
    blocking(move || Html(register_html(&st, "")).into_response())
        .await
        .unwrap_or_else(|r| r)
}

async fn register(State(state): St, headers: HeaderMap, Form(f): Form<Credentials>) -> Response {
    let st = state.clone();
    blocking(move || {
        let admin_token = st.config.admin_token.clone();
        match st
            .auth
            .verify_registration(&f.username, &f.password, &f.token, admin_token.as_deref())
        {
            Err((code, msg)) => html(code, register_html(&st, &msg)),
            // The admin token for an EXISTING account is a first factor like any other.
            Ok(user_id) => match st.auth.after_first_factor(user_id) {
                FirstFactor::In(u) => signed_in(&st, &headers, &u),
                FirstFactor::Ticket(t) => html(200, totp_page_html(&t, "")),
            },
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

fn json_body<T: for<'de> Deserialize<'de> + Default>(body: &[u8]) -> T {
    serde_json::from_slice(body).unwrap_or_default()
}

/// The same credentials as `/login`, answered with the session id as a bearer.
async fn desktop_token(State(state): St, body: axum::body::Bytes) -> Response {
    let b: Credentials = json_body(&body);
    let st = state.clone();
    blocking(move || {
        let admin_token = st.config.admin_token.clone();
        let user_id = match st
            .auth
            .verify_credentials(&b.username, &b.password, &b.token, admin_token.as_deref())
        {
            Ok(u) => u,
            Err((code, msg)) => return (status(code), Json(json!({ "error": msg }))).into_response(),
        };
        match st.auth.after_first_factor(user_id) {
            FirstFactor::In(u) => match st.auth.create_session(&u) {
                Ok(sid) => Json(json!({ "token": sid })).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            },
            // 401 with the ticket: a build that knows two-factor asks for the code; an older one
            // shows `error`, which therefore says what to do.
            FirstFactor::Ticket(t) => (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": "Two-factor sign-in is on for this account — update the app to enter your code.",
                    "totpRequired": true,
                    "ticket": t,
                })),
            )
                .into_response(),
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn desktop_token_totp(State(state): St, body: axum::body::Bytes) -> Response {
    if body.len() > 2048 {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let b: TicketForm = json_body(&body);
    let st = state.clone();
    blocking(move || match st.auth.verify_second_factor(&b.ticket, &b.code) {
        Ok(u) => match st.auth.create_session(&u) {
            Ok(sid) => Json(json!({ "token": sid })).into_response(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        },
        Err((code, msg, alive)) => (status(code), Json(json!({ "error": msg, "ticketAlive": alive }))).into_response(),
    })
    .await
    .unwrap_or_else(|r| r)
}

/// Revoke the bearer session. Idempotent — always 204, never revealing whether it existed.
async fn desktop_signout(State(state): St, headers: HeaderMap) -> StatusCode {
    if let Some(sid) = bearer(&headers) {
        let st = state.clone();
        let _ = blocking(move || st.auth.delete_session(&sid)).await;
    }
    StatusCode::NO_CONTENT
}

/// Drop the session, expire the cookie, and — with `PIXEL_OIDC_END_SESSION` on and a provider
/// identity — end the session AT the provider too.
async fn logout(State(state): St, headers: HeaderMap) -> Response {
    let sid = cookie_sid(&headers);
    let st = state.clone();
    let provider_url: Option<String> = blocking(move || {
        let user = sid.as_deref().and_then(|s| st.auth.session_user(s));
        if let Some(s) = &sid {
            st.auth.delete_session(s);
        }
        user.and_then(|u| crate::oidc::provider_logout_url(&st, &u.user_id))
    })
    .await
    .unwrap_or(None);
    let mut r = Redirect::to(provider_url.as_deref().unwrap_or("/")).into_response();
    *r.status_mut() = StatusCode::SEE_OTHER;
    r.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&format!("{SESSION_COOKIE}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax")).expect("ascii"),
    );
    r
}
