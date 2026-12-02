//! HTTP-02, HTTP-05 .. HTTP-11, HTTP-16 .. HTTP-18: probing, signing in, the TOTP second step,
//! the identity-provider pairing and signing out, with the interpretation of http.md 3.4 - 3.9.
//!
//! The pure halves (`interpret_*`) take a status and a body so every row of the interpretation
//! table can be tested without a socket.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::NetError;
use crate::http::Http;

pub use crate::origin::normalize_login_id;

/// What every sign-in failure the server did not explain shows (`NETWORK_ERROR_MESSAGE`).
pub const GENERIC_ERROR: &str = "Sign-in failed — check your connection and try again.";
/// Shown for a 429 on `/desktop/token` (the server's own text, DEV-NET-1).
pub const RATE_LIMITED_MESSAGE: &str = "Too many attempts — wait a minute and try again.";
/// Local refusal of an empty login id.
pub const NO_LOGIN_ID: &str = "Enter a login id.";
/// Local refusal of registration without an admin token.
pub const NO_ADMIN_TOKEN: &str = "An admin token is required to create an account.";
/// Pairing could not start.
pub const PROVIDER_START_ERROR: &str =
    "Could not start the sign-in — check your connection and try again.";
/// The pairing deadline passed.
pub const PAIRING_TIMED_OUT: &str = "The sign-in took too long — try again.";
/// The label of a provider that names none.
pub const DEFAULT_PROVIDER_LABEL: &str = "single sign-on";

/// Outcome of a first factor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInResult {
    /// Signed in; the desktop bearer.
    Token(String),
    /// A TOTP code is needed; the ticket (never the password) carries the second step.
    NeedsTotp {
        /// MFA ticket.
        ticket: String,
    },
    /// Refused with the message to show: the server's `error` text, or [`GENERIC_ERROR`].
    Refused(String),
    /// 429: [`RATE_LIMITED_MESSAGE`].
    RateLimited,
    /// The second step was refused. `restart` sends the user back to the password step
    /// (`res.ok || ticketAlive !== true`); otherwise the code field stays.
    TotpRejected {
        /// The message to show.
        message: String,
        /// Back to the password step, password cleared.
        restart: bool,
    },
}

fn parse(body: &[u8]) -> Option<Value> {
    serde_json::from_slice(body).ok()
}

fn str_field(v: &Option<Value>, key: &str) -> Option<String> {
    match v.as_ref()?.get(key)? {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

/// HTTP-08, `requestToken`. 401 carries either `totpRequired` + a ticket, or the server's text; a
/// 403 (disabled account, registration off) shows the server's text instead of the generic
/// message (DEV-NET-1, owner decision 1); 429 is its own variant; anything else is generic.
pub fn interpret_sign_in(status: u16, body: &[u8]) -> SignInResult {
    let json = parse(body);
    match status {
        200..=299 => match non_empty(str_field(&json, "token")) {
            Some(t) => SignInResult::Token(t),
            None => SignInResult::Refused(GENERIC_ERROR.to_owned()),
        },
        401 => {
            let totp =
                json.as_ref().and_then(|v| v.get("totpRequired")) == Some(&Value::Bool(true));
            if totp && let Some(ticket) = non_empty(str_field(&json, "ticket")) {
                return SignInResult::NeedsTotp { ticket };
            }
            SignInResult::Refused(
                str_field(&json, "error").unwrap_or_else(|| GENERIC_ERROR.to_owned()),
            )
        }
        403 => SignInResult::Refused(
            non_empty(str_field(&json, "error")).unwrap_or_else(|| GENERIC_ERROR.to_owned()),
        ),
        429 => SignInResult::RateLimited,
        _ => SignInResult::Refused(GENERIC_ERROR.to_owned()),
    }
}

/// HTTP-09, the second step (`signin.ts:455-462`).
pub fn interpret_totp(status: u16, body: &[u8]) -> SignInResult {
    let json = parse(body);
    let ok = (200..300).contains(&status);
    if ok && let Some(t) = non_empty(str_field(&json, "token")) {
        return SignInResult::Token(t);
    }
    let message = str_field(&json, "error").unwrap_or_else(|| GENERIC_ERROR.to_owned());
    let alive = json.as_ref().and_then(|v| v.get("ticketAlive")) == Some(&Value::Bool(true));
    SignInResult::TotpRejected {
        message,
        restart: ok || !alive,
    }
}

/// `JSON.stringify` of a string.
fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned())
}

async fn token_request(http: &Http, body: String) -> Result<SignInResult, NetError> {
    let rb = http.request(reqwest::Method::POST, "/desktop/token")?;
    let rb = rb.header("content-type", "application/json").body(body);
    let res = http.send(rb).await?;
    Ok(interpret_sign_in(res.status, &res.body))
}

/// `/desktop/token` with a password. The session the answer carries lives 7 days from its creation,
/// hard, and nothing refreshes it (HTTP-19): the next join after it ran out is an auth failure and
/// the way back is this call again. The login id is normalised here (HTTP-05); an empty one is
/// refused locally and never sent. The password goes as typed.
pub async fn sign_in(http: &Http, login: &str, password: &str) -> Result<SignInResult, NetError> {
    let id = normalize_login_id(login);
    if id.is_empty() {
        return Ok(SignInResult::Refused(NO_LOGIN_ID.to_owned()));
    }
    token_request(
        http,
        format!("{{\"username\":{},\"password\":{}}}", js(&id), js(password)),
    )
    .await
}

/// `/desktop/token` with the admin token: creates the account (or promotes it). The token is
/// trimmed; an empty one is refused locally, because the server would take a token-less body for
/// a sign-in and answer "Invalid login id or password.".
pub async fn register(
    http: &Http,
    login: &str,
    password: &str,
    admin_token: &str,
) -> Result<SignInResult, NetError> {
    let id = normalize_login_id(login);
    if id.is_empty() {
        return Ok(SignInResult::Refused(NO_LOGIN_ID.to_owned()));
    }
    let token = pa_shared::js::trim(admin_token);
    if token.is_empty() {
        return Ok(SignInResult::Refused(NO_ADMIN_TOKEN.to_owned()));
    }
    let body = format!(
        "{{\"username\":{},\"password\":{},\"token\":{}}}",
        js(&id),
        js(password),
        js(token)
    );
    token_request(http, body).await
}

/// Second step with a ticket. The code goes UNMODIFIED: the server strips spaces and dashes and
/// tells a TOTP code from a recovery code itself.
pub async fn totp(http: &Http, ticket: &str, code: &str) -> Result<SignInResult, NetError> {
    let rb = http.request(reqwest::Method::POST, "/desktop/token/totp")?;
    let body = format!("{{\"ticket\":{},\"code\":{}}}", js(ticket), js(code));
    let res = http
        .send(rb.header("content-type", "application/json").body(body))
        .await?;
    Ok(interpret_totp(res.status, &res.body))
}

// ---- the provider -----------------------------------------------------------------------------

/// HTTP-10: `GET /auth/oauth/config`. `Some(label)` when the button should exist; any failure,
/// a non-2xx, an unparsable body or `enabled !== true` is `None`.
pub async fn oidc_probe(http: &Http) -> Option<String> {
    let res = http
        .send(
            http.request_public(reqwest::Method::GET, "/auth/oauth/config")
                .ok()?,
        )
        .await
        .ok()?;
    interpret_probe(res.status, &res.body)
}

/// The decision of [`oidc_probe`].
pub fn interpret_probe(status: u16, body: &[u8]) -> Option<String> {
    if !(200..300).contains(&status) {
        return None;
    }
    let v = parse(body)?;
    if v.get("enabled") != Some(&Value::Bool(true)) {
        return None;
    }
    Some(
        non_empty(str_field(&Some(v), "label"))
            .unwrap_or_else(|| DEFAULT_PROVIDER_LABEL.to_owned()),
    )
}

/// What `POST /desktop/oauth/start` and `POST /auth/oauth/link/start` answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingStart {
    /// The provider's authorize URL: open it in the SYSTEM browser, never an embedded view.
    pub auth_url: String,
    /// The device code the poll presents.
    pub device_code: String,
    /// Poll interval, clamped to at least one second.
    pub interval: Duration,
    /// How long the pairing lives.
    pub expires_in: Duration,
    /// The provider's label.
    pub label: Option<String>,
}

fn secs(v: &Option<Value>, key: &str, default: f64) -> f64 {
    match v.as_ref().and_then(|v| v.get(key)) {
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()).unwrap_or(default),
        _ => default,
    }
}

/// `interval = max(1000, intervalSeconds*1000)`, `expires = expiresInSeconds*1000`, defaults 2 s
/// and 600 s when not numbers; `authUrl` and `deviceCode` must be strings. `failure` is what a
/// refusal without a text of its own shows.
pub fn interpret_pairing_start(
    status: u16,
    body: &[u8],
    failure: &str,
) -> Result<PairingStart, NetError> {
    let json = parse(body);
    let refuse = |reason: String| NetError::Status { status, reason };
    if !(200..300).contains(&status) {
        return Err(refuse(
            str_field(&json, "error").unwrap_or_else(|| failure.to_owned()),
        ));
    }
    let (Some(auth_url), Some(device_code)) =
        (str_field(&json, "authUrl"), str_field(&json, "deviceCode"))
    else {
        return Err(refuse(failure.to_owned()));
    };
    let interval = (secs(&json, "intervalSeconds", 2.0) * 1000.0).max(1000.0);
    let expires = (secs(&json, "expiresInSeconds", 600.0) * 1000.0).max(0.0);
    Ok(PairingStart {
        auth_url,
        device_code,
        interval: Duration::from_millis(interval as u64),
        expires_in: Duration::from_millis(expires as u64),
        label: non_empty(str_field(&json, "label")),
    })
}

/// HTTP-11: `POST /desktop/oauth/start`. The caller opens `auth_url` only after this answered.
pub async fn oidc_pair_start(http: &Http) -> Result<PairingStart, NetError> {
    let rb = http.request(reqwest::Method::POST, "/desktop/oauth/start")?;
    let res = http
        .send(rb.header("content-type", "application/json").body("{}"))
        .await?;
    interpret_pairing_start(res.status, &res.body, PROVIDER_START_ERROR)
}

/// One poll of a pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollStep<T> {
    /// 202: keep waiting.
    Pending,
    /// Finished.
    Done(T),
}

/// `POST /desktop/oauth/token` interpretation: 202 pending; a 2xx with a non-empty string token is
/// done; anything else stops with the server's text or the generic one.
pub fn interpret_pair_poll(status: u16, body: &[u8]) -> Result<PollStep<String>, NetError> {
    if status == 202 {
        return Ok(PollStep::Pending);
    }
    let json = parse(body);
    if (200..300).contains(&status)
        && let Some(t) = non_empty(str_field(&json, "token"))
    {
        return Ok(PollStep::Done(t));
    }
    Err(NetError::Status {
        status,
        reason: str_field(&json, "error").unwrap_or_else(|| GENERIC_ERROR.to_owned()),
    })
}

/// Provider pairing: poll once. `Err(Transport)` means "the request itself failed": the loop
/// keeps waiting then (the user is mid-login in a browser tab).
pub async fn oidc_pair_poll(http: &Http, device_code: &str) -> Result<PollStep<String>, NetError> {
    let rb = http.request(reqwest::Method::POST, "/desktop/oauth/token")?;
    let body = serde_json::to_vec(&json!({ "deviceCode": device_code }))
        .map_err(|e| NetError::Transport(e.to_string()))?;
    let res = http
        .send(rb.header("content-type", "application/json").body(body))
        .await?;
    interpret_pair_poll(res.status, &res.body)
}

/// How a poll loop ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollEnd<T> {
    /// The pairing finished.
    Done(T),
    /// A poll was answered with a refusal: the message to show.
    Failed(String),
    /// The caller cancelled (nothing is sent to the server; the pairing simply expires there).
    Cancelled,
    /// The deadline passed before the user finished.
    TimedOut,
}

/// The loop of `signin.ts:525-551` and `OfficeScene.ts:5434-5448`: SLEEP first, then look at the
/// cancel flag, then poll; a transport error is retried, any other error ends it; the deadline is
/// checked before each sleep only, so one last poll can go out after it.
pub async fn poll_until<T, F, Fut>(
    interval: Duration,
    expires_in: Duration,
    cancel: &AtomicBool,
    mut poll: F,
) -> PollEnd<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<PollStep<T>, NetError>>,
{
    let deadline = tokio::time::Instant::now() + expires_in;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(interval).await;
        if cancel.load(Ordering::SeqCst) {
            return PollEnd::Cancelled;
        }
        match poll().await {
            Ok(PollStep::Pending) => {}
            Ok(PollStep::Done(t)) => return PollEnd::Done(t),
            Err(NetError::Transport(_) | NetError::Timeout(_)) => {}
            Err(e) => return PollEnd::Failed(e.message_or(GENERIC_ERROR)),
        }
    }
    PollEnd::TimedOut
}

/// Runs the whole pairing after the browser was opened: the bearer, or why not.
pub async fn oidc_pair_run(
    http: &Http,
    start: &PairingStart,
    cancel: &AtomicBool,
) -> PollEnd<String> {
    poll_until(start.interval, start.expires_in, cancel, || {
        oidc_pair_poll(http, &start.device_code)
    })
    .await
}

// ---- sign-out and the health probe --------------------------------------------------------------

/// How long a sign-out may take before the local sign-out goes ahead without it.
pub const SIGN_OUT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long one health probe may take.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);

/// Sign out (revokes the bearer server-side): `POST /desktop/signout` with the bearer, only when
/// there is one, bounded (the original waited on the OS). Best effort: callers ignore the result
/// and clear the token regardless (http.md 4.2 rule 4).
pub async fn sign_out(http: &Http) -> Result<(), NetError> {
    if http.bearer().is_none() {
        return Ok(());
    }
    let rb = http.request(reqwest::Method::POST, "/desktop/signout")?;
    http.send_within(rb, SIGN_OUT_TIMEOUT, "sign-out")
        .await
        .map(|_| ())
}

/// `/health` probe (HTTP-02): `GET {origin}/health`, no bearer, no headers; success is a 2xx.
/// Over the same trust path as everything else (the original had two). A failure that is an
/// untrusted certificate comes back as [`NetError::Trust`] so the shell can ask; any other
/// failure is "down".
pub async fn health(http: &Http) -> Result<(), NetError> {
    let client = http.reqwest()?;
    let rb = client.get(http.url("/health"));
    let res = http.send_within(rb, HEALTH_TIMEOUT, "health probe").await?;
    if res.is_ok() {
        Ok(())
    } else {
        Err(NetError::Status {
            status: res.status,
            reason: String::new(),
        })
    }
}

/// [`health`] as the boolean `isServerUp()` is.
pub async fn is_server_up(http: &Http) -> bool {
    health(http).await.is_ok()
}
