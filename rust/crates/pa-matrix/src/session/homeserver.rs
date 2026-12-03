//! Homeserver address, discovery, login flows and password login (MATRIX-08..11).
//!
//! These four steps are first-party requests, not the SDK's, exactly as in `session.ts`: they
//! carry no crypto, and keeping the validation of an address that will receive an access token in
//! one auditable place is a security control (the well-known document is third-party content
//! fetched from an origin the user only typed, so its `base_url` goes through the same normaliser
//! as typed input). No cookie jar, no Referer, no pixel-agents credential ever, and a redirect is
//! a failure, not something to follow.
//!
//! Ported from `native/crates/pa-matrix-session/src/homeserver.rs`.

use std::time::Duration;

use serde_json::{Value, json};

use crate::session::error::ApiError;
use crate::session::texts;

/// MATRIX-09: the discovery timeout.
pub const DISCOVER_TIMEOUT: Duration = Duration::from_secs(10);
/// A body larger than this is not a Matrix answer (the largest legitimate answer here is a
/// login response of a few hundred bytes).
const MAX_ANSWER_BYTES: usize = 1024 * 1024;

/// A validated homeserver address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HsUrl {
    /// `<scheme>//<host[:port]><path>` without a trailing slash.
    pub base_url: String,
    /// The lower-cased origin; it is part of the crypto namespace, so it must be exactly the
    /// WHATWG one.
    pub origin: String,
}

/// Why an address was refused (MATRIX-08).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressError {
    /// Empty or unparsable.
    NotAnAddress,
    /// Not `https:`, and not `http:` to localhost.
    HttpsRequired,
}

impl AddressError {
    /// The line the login view shows.
    pub fn text(self) -> &'static str {
        match self {
            AddressError::NotAnAddress => texts::BAD_ADDRESS,
            AddressError::HttpsRequired => texts::HTTPS_REQUIRED,
        }
    }
}

impl std::fmt::Display for AddressError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

impl std::error::Error for AddressError {}

/// `normaliseHomeserverUrl`. Trim; empty is an error; without `://` prefix `https://`; parse with
/// a WHATWG parser (the host is lower-cased and IDNA-encoded, default ports dropped, dot
/// segments resolved: `https://Example.org:443/` is `https://example.org`); `https:` or `http:` to
/// `localhost`, `127.0.0.1` or `[::1]` only; query and fragment dropped; one trailing `/` of the
/// path stripped.
pub fn normalise(raw: &str) -> Result<HsUrl, AddressError> {
    let trimmed = crate::js::trim(raw);
    if trimmed.is_empty() {
        return Err(AddressError::NotAnAddress);
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let mut u = url::Url::parse(&with_scheme).map_err(|_| AddressError::NotAnAddress)?;
    let is_local_http = u.scheme() == "http"
        && u.host_str()
            .is_some_and(|h| matches!(h.to_lowercase().as_str(), "localhost" | "127.0.0.1" | "[::1]"));
    if u.scheme() != "https" && !is_local_http {
        return Err(AddressError::HttpsRequired);
    }
    u.set_query(None);
    u.set_fragment(None);
    let path = u.path().strip_suffix('/').unwrap_or(u.path()).to_owned();
    let host = match (u.host_str(), u.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_owned(),
        // `https://` followed by nothing parses to no host in the WHATWG algorithm for non-special
        // schemes only; for https it is a parse error, handled above.
        _ => return Err(AddressError::NotAnAddress),
    };
    let origin = u.origin().ascii_serialization().to_lowercase();
    Ok(HsUrl {
        base_url: format!("{}://{}{}", u.scheme(), host, path),
        origin,
    })
}

/// Connect timeout of every request (`pa-net/src/http.rs`).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Read timeout of every request (`pa-net/src/http.rs`).
pub const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// The HTTP client of every first-party request: the given TLS trust, HTTP/1.1, no cookie store,
/// **redirects are failures**, no Referer.
#[cfg(not(target_family = "wasm"))]
pub fn first_party_client(tls: &std::sync::Arc<rustls::ClientConfig>) -> reqwest::Result<reqwest::Client> {
    let mut config = (**tls).clone();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    first_party_builder().tls_backend_preconfigured(config).build()
}

/// [`first_party_client`] with the platform's own certificate verification (what a host without
/// a TOFU trust store wants).
pub fn default_first_party_client() -> reqwest::Result<reqwest::Client> {
    first_party_builder().build()
}

#[cfg(not(target_family = "wasm"))]
fn first_party_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .tcp_nodelay(true)
        .http1_only()
        .user_agent(concat!("pixel-agents/", env!("CARGO_PKG_VERSION")))
}

/// In a browser, `fetch` decides TLS, timeouts and the user agent; a redirect cannot be refused
/// from here (DEV: the browser follows same-origin redirects).
#[cfg(target_family = "wasm")]
fn first_party_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
}

/// The HTTP client handed to matrix-sdk.
pub fn default_sdk_client() -> reqwest::Result<reqwest::Client> {
    #[cfg(not(target_family = "wasm"))]
    {
        reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .build()
    }
    #[cfg(target_family = "wasm")]
    {
        reqwest::Client::builder().build()
    }
}

/// `discoverHomeserver`: the typed address, or what `/.well-known/matrix/client` says. Any failure,
/// a non-2xx answer, a redirect, a non-JSON body or a missing / non-string / empty `base_url` falls
/// back to the typed value; a present `base_url` is re-validated and ITS result, an error
/// included, is the answer.
pub async fn discover(client: &reqwest::Client, raw: &str) -> Result<HsUrl, AddressError> {
    let typed = normalise(raw)?;
    let url = format!("{}/.well-known/matrix/client", typed.origin);
    let fetch = async {
        let res = client.get(&url).send().await.ok()?;
        if !res.status().is_success() {
            return None;
        }
        let bytes = res.bytes().await.ok()?;
        if bytes.len() > MAX_ANSWER_BYTES {
            return None;
        }
        let v: Value = serde_json::from_slice(&bytes).ok()?;
        v.get("m.homeserver")?.get("base_url")?.as_str().map(str::to_owned)
    };
    match crate::rt::timeout(DISCOVER_TIMEOUT, fetch).await {
        Ok(Some(discovered)) if !discovered.is_empty() => normalise(&discovered),
        _ => Ok(typed),
    }
}

/// What a first-party request ended in: the body of a success, or the error `mxFetch` builds.
async fn mx_fetch(req: reqwest::RequestBuilder) -> Result<Value, ApiError> {
    let res = req.send().await.map_err(|e| ApiError::transport(&error_chain(&e)))?;
    let status = res.status();
    let reason = status.canonical_reason().unwrap_or("").to_owned();
    let bytes = res.bytes().await.map_err(|e| ApiError::transport(&error_chain(&e)))?;
    if bytes.len() > MAX_ANSWER_BYTES {
        return Err(ApiError::local("The homeserver's answer was too large."));
    }
    if status.is_success() {
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        // A 2xx that is not JSON is not a Matrix homeserver. The TypeScript lets the parse error
        // through as a status-0 error, which its describeError then words as "Could not reach ..
        // (CORS)"; here it is a local error with its own words (DEV-MXS-01).
        return serde_json::from_slice(&bytes).map_err(|_| ApiError::local(texts::NOT_MATRIX));
    }
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let errcode = body.get("errcode").and_then(Value::as_str).unwrap_or("");
    let error = body.get("error").and_then(Value::as_str).unwrap_or(&reason);
    let mut e = ApiError::http(status.as_u16(), errcode, error)
        .with_soft_logout(body.get("soft_logout").and_then(Value::as_bool).unwrap_or(false));
    e.retry_after_ms = body.get("retry_after_ms").and_then(Value::as_u64);
    Err(e)
}

fn error_chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let s = c.to_string();
        if !out.contains(&s) {
            out.push_str(": ");
            out.push_str(&s);
        }
        cur = c.source();
    }
    out
}

/// `probeLoginFlows`: `GET <base>/_matrix/client/v3/login`; password login is supported when a
/// flow has type `m.login.password` (MATRIX-10).
pub async fn probe_login_flows(client: &reqwest::Client, base_url: &str) -> Result<bool, ApiError> {
    let v = mx_fetch(client.get(format!("{base_url}/_matrix/client/v3/login"))).await?;
    Ok(v.get("flows").and_then(Value::as_array).is_some_and(|flows| {
        flows
            .iter()
            .any(|f| f.get("type").and_then(Value::as_str) == Some("m.login.password"))
    }))
}

/// The answer of `POST /login`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginAnswer {
    /// `user_id`.
    pub user_id: String,
    /// `device_id`.
    pub device_id: String,
    /// `access_token`.
    pub access_token: String,
}

/// The device name every login announces.
pub const DEVICE_DISPLAY_NAME: &str = "pixel-agents";

/// The body of `POST /login`: user and password exactly as typed (untrimmed), the device name,
/// and `device_id` only when re-adopting a device after a soft logout (MATRIX-14).
pub fn login_body(user: &str, password: &str, device_id: Option<&str>) -> Value {
    let mut body = json!({
        "type": "m.login.password",
        "identifier": { "type": "m.id.user", "user": user },
        "password": password,
        "initial_device_display_name": DEVICE_DISPLAY_NAME,
    });
    if let Some(d) = device_id.filter(|d| !d.is_empty()) {
        body["device_id"] = Value::String(d.to_owned());
    }
    body
}

/// `loginWithPassword`.
pub async fn login_with_password(
    client: &reqwest::Client,
    base_url: &str,
    user: &str,
    password: &str,
    device_id: Option<&str>,
) -> Result<LoginAnswer, ApiError> {
    let v = mx_fetch(
        client
            .post(format!("{base_url}/_matrix/client/v3/login"))
            .header("Content-Type", "application/json")
            .body(login_body(user, password, device_id).to_string()),
    )
    .await?;
    let field = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    match (field("user_id"), field("device_id"), field("access_token")) {
        (Some(user_id), Some(device_id), Some(access_token)) => Ok(LoginAnswer {
            user_id,
            device_id,
            access_token,
        }),
        _ => Err(ApiError::local(texts::NOT_MATRIX)),
    }
}
