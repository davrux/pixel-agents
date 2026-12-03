//! Every byte the client fetches from the server goes through here — the Rust counterpart of
//! `serverFetch` in the Phaser client, and for the same reason: the art is gated, so a request has
//! to say who is asking. In the browser that is the session cookie (same origin, sent by `fetch`);
//! on the desktop it is the bearer from `/desktop/token`.
//!
//! The `server://` asset source routes Bevy's asset loading through the same function, so a sprite
//! sheet and a connect token are fetched the same way on both platforms.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use bevy::asset::io::{AssetReader, AssetReaderError, AssetSourceBuilder, PathStream, Reader, VecReader};
use bevy::prelude::*;

/// Who we are to the server: the base URL and, on the desktop, the bearer. On the desktop both
/// are decided at runtime (the sign-in screen); change the resource and the `server://` asset
/// source follows on the next frame.
#[derive(Resource, Clone, Debug)]
pub struct ServerAccess {
    pub base: String,
    /// Desktop only; the browser's credential is the cookie, which it sends by itself.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub bearer: Option<String>,
}

#[derive(Debug)]
pub enum FetchError {
    Status(u16),
    Other(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Status(s) => write!(f, "HTTP {s}"),
            FetchError::Other(e) => f.write_str(e),
        }
    }
}

/// GET `path` (absolute, starting with `/`) from the server.
#[cfg(not(target_arch = "wasm32"))]
pub async fn get(access: &ServerAccess, path: &str) -> Result<Vec<u8>, FetchError> {
    let url = format!("{}{}", access.base, path);
    let bearer = access.bearer.clone();
    blocking::unblock(move || {
        let mut req = agent().get(&url);
        if let Some(b) = bearer {
            req = req.header("Authorization", &format!("Bearer {b}"));
        }
        match req.call() {
            Ok(mut resp) => resp
                .body_mut()
                .with_config()
                .limit(64 * 1024 * 1024)
                .read_to_vec()
                .map_err(|e| FetchError::Other(e.to_string())),
            Err(ureq::Error::StatusCode(s)) => Err(FetchError::Status(s)),
            Err(e) => Err(FetchError::Other(e.to_string())),
        }
    })
    .await
}

#[cfg(not(target_arch = "wasm32"))]
fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| ureq::Agent::config_builder().build().new_agent())
}

/// GET `path` from the page's own origin; the cookie rides along because it is same-origin.
#[cfg(target_arch = "wasm32")]
pub async fn get(access: &ServerAccess, path: &str) -> Result<Vec<u8>, FetchError> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let url = format!("{}{}", access.base, path);
    let window = web_sys::window().ok_or_else(|| FetchError::Other("no window".into()))?;
    let init = web_sys::RequestInit::new();
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    let resp = JsFuture::from(window.fetch_with_str_and_init(&url, &init))
        .await
        .map_err(|e| FetchError::Other(format!("{e:?}")))?;
    let resp: web_sys::Response = resp
        .dyn_into()
        .map_err(|_| FetchError::Other("not a Response".into()))?;
    if resp.status() != 200 {
        return Err(FetchError::Status(resp.status()));
    }
    let buf = JsFuture::from(resp.array_buffer().map_err(|e| FetchError::Other(format!("{e:?}")))?)
        .await
        .map_err(|e| FetchError::Other(format!("{e:?}")))?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// `server://<path>` = `<base>/assets/<path>`, fetched with our credentials.
struct ServerReader(Arc<RwLock<ServerAccess>>);

/// The asset source's copy of [`ServerAccess`].
#[derive(Resource, Clone)]
struct SharedAccess(Arc<RwLock<ServerAccess>>);

impl AssetReader for ServerReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        let p = path.to_string_lossy().replace('\\', "/");
        let access = self
            .0
            .read()
            .map(|a| a.clone())
            .unwrap_or_else(|e| e.into_inner().clone());
        match get(&access, &format!("/assets/{p}")).await {
            Ok(bytes) => Ok(VecReader::new(bytes)),
            Err(FetchError::Status(404)) => Err(AssetReaderError::NotFound(path.to_owned())),
            Err(FetchError::Status(s)) => Err(AssetReaderError::HttpError(s)),
            Err(FetchError::Other(e)) => Err(AssetReaderError::Io(std::sync::Arc::new(std::io::Error::other(e)))),
        }
    }

    /// No `.meta` files exist on the server; saying so here saves a request per asset.
    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        Err::<VecReader, _>(AssetReaderError::NotFound(PathBuf::from(path)))
    }

    async fn read_directory<'a>(&'a self, path: &'a Path) -> Result<Box<PathStream>, AssetReaderError> {
        Err(AssetReaderError::NotFound(path.to_owned()))
    }

    async fn is_directory<'a>(&'a self, _path: &'a Path) -> Result<bool, AssetReaderError> {
        Ok(false)
    }
}

/// Register `server://` — must run before `DefaultPlugins` adds the asset plugin.
pub fn register(app: &mut App, access: ServerAccess) {
    let shared = Arc::new(RwLock::new(access.clone()));
    let reader = shared.clone();
    app.register_asset_source(
        "server",
        AssetSourceBuilder::new(move || Box::new(ServerReader(reader.clone()))),
    );
    app.insert_resource(access)
        .insert_resource(SharedAccess(shared))
        .add_systems(First, sync_access);
}

fn sync_access(access: Res<ServerAccess>, shared: Res<SharedAccess>) {
    if access.is_changed()
        && let Ok(mut s) = shared.0.write()
    {
        *s = access.clone();
    }
}

/// What a password sign-in at `/desktop/token` answered.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignIn {
    /// The bearer.
    Token(String),
    /// Two-factor is on: send the code with this ticket to `/desktop/token/totp`.
    Totp { ticket: String },
    /// Refused, with the server's words.
    Refused(String),
}

#[cfg(not(target_arch = "wasm32"))]
fn post_json(base: &str, path: &str, body: serde_json::Value) -> Result<(u16, serde_json::Value), String> {
    let mut resp = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .build()
        .new_agent()
        .post(&format!("{base}{path}"))
        .send_json(body)
        .map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let v = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_json::<serde_json::Value>()
        .unwrap_or(serde_json::Value::Null);
    Ok((status, v))
}

#[cfg(not(target_arch = "wasm32"))]
fn sign_in_answer(status: u16, r: &serde_json::Value) -> SignIn {
    if let Some(t) = r.get("token").and_then(|t| t.as_str()).filter(|t| !t.is_empty()) {
        return SignIn::Token(t.to_owned());
    }
    if r.get("totpRequired").and_then(|v| v.as_bool()) == Some(true) {
        return SignIn::Totp {
            ticket: r.get("ticket").and_then(|t| t.as_str()).unwrap_or_default().to_owned(),
        };
    }
    SignIn::Refused(
        r.get("error")
            .and_then(|e| e.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Sign-in failed (HTTP {status}).")),
    )
}

/// `POST /desktop/token`: login id and password — plus the server's admin token, which creates
/// the account if it is new and makes it an admin (the register path). Blocking.
#[cfg(not(target_arch = "wasm32"))]
pub fn password_sign_in(base: &str, user: &str, password: &str, admin_token: Option<&str>) -> Result<SignIn, String> {
    let mut body = serde_json::json!({ "username": user, "password": password });
    if let Some(t) = admin_token.filter(|t| !t.is_empty()) {
        body["token"] = serde_json::json!(t);
    }
    let (status, r) = post_json(base, "/desktop/token", body)?;
    Ok(sign_in_answer(status, &r))
}

/// `POST /desktop/token/totp`: the second step, with the ticket (never the password). Blocking.
#[cfg(not(target_arch = "wasm32"))]
pub fn totp_sign_in(base: &str, ticket: &str, code: &str) -> Result<SignIn, String> {
    let (status, r) = post_json(
        base,
        "/desktop/token/totp",
        serde_json::json!({ "ticket": ticket, "code": code }),
    )?;
    Ok(sign_in_answer(status, &r))
}

/// A provider sign-in started at `/desktop/oauth/start`: open `auth_url` in the system browser,
/// then poll [`oauth_poll`] with `device_code` every `interval` seconds.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairing {
    pub auth_url: String,
    pub device_code: String,
    pub interval: u64,
    pub expires_in: u64,
    pub label: String,
}

/// `POST /desktop/oauth/start`. Blocking.
#[cfg(not(target_arch = "wasm32"))]
pub fn oauth_start(base: &str) -> Result<Pairing, String> {
    let (status, r) = post_json(base, "/desktop/oauth/start", serde_json::json!({}))?;
    let s = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_owned();
    if status != 200 || s("authUrl").is_empty() {
        return Err(r
            .get("error")
            .and_then(|e| e.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Single sign-on is not available (HTTP {status}).")));
    }
    Ok(Pairing {
        auth_url: s("authUrl"),
        device_code: s("deviceCode"),
        interval: r
            .get("intervalSeconds")
            .and_then(|v| v.as_u64())
            .unwrap_or(2)
            .clamp(1, 30),
        expires_in: r.get("expiresInSeconds").and_then(|v| v.as_u64()).unwrap_or(300),
        label: s("label"),
    })
}

/// `POST /desktop/oauth/token`: `Ok(None)` while the browser has not finished. Blocking.
#[cfg(not(target_arch = "wasm32"))]
pub fn oauth_poll(base: &str, device_code: &str) -> Result<Option<String>, String> {
    let (status, r) = post_json(
        base,
        "/desktop/oauth/token",
        serde_json::json!({ "deviceCode": device_code }),
    )?;
    if status == 202 {
        return Ok(None);
    }
    match sign_in_answer(status, &r) {
        SignIn::Token(t) => Ok(Some(t)),
        SignIn::Refused(e) | SignIn::Totp { ticket: e } => Err(e),
    }
}

/// `GET /auth/oauth/config`: whether the server offers a provider button, and its label. Blocking.
#[cfg(not(target_arch = "wasm32"))]
pub fn oauth_config(base: &str) -> Option<String> {
    let mut r = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .build()
        .new_agent()
        .get(&format!("{base}/auth/oauth/config"))
        .call()
        .ok()?;
    let v = r.body_mut().read_json::<serde_json::Value>().ok()?;
    (v.get("enabled").and_then(|e| e.as_bool()) == Some(true)).then(|| {
        v.get("label")
            .and_then(|l| l.as_str())
            .unwrap_or("single sign-on")
            .to_owned()
    })
}

/// `GET /health`: is a pixel-agents server answering at `base`? Blocking.
#[cfg(not(target_arch = "wasm32"))]
pub fn probe(base: &str) -> Result<(), String> {
    match ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(6)))
        .build()
        .new_agent()
        .get(&format!("{base}/health"))
        .call()
    {
        Ok(_) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// The development shortcut, before the window opens: `PIXEL_RS_TOKEN` (a bearer), or
/// `PIXEL_RS_USER` + `PIXEL_RS_PASSWORD` (+ `PIXEL_RS_TOTP` when two-factor is on). `None` when
/// none of them is set — the sign-in screen takes over.
#[cfg(not(target_arch = "wasm32"))]
pub fn env_sign_in(base: &str) -> Option<Result<String, String>> {
    if let Ok(t) = std::env::var("PIXEL_RS_TOKEN") {
        return Some(Ok(t));
    }
    let (Ok(user), Ok(password)) = (std::env::var("PIXEL_RS_USER"), std::env::var("PIXEL_RS_PASSWORD")) else {
        return None;
    };
    Some(match password_sign_in(base, &user, &password, None) {
        Ok(SignIn::Token(t)) => Ok(t),
        Ok(SignIn::Totp { ticket }) => match std::env::var("PIXEL_RS_TOTP") {
            Ok(code) => match totp_sign_in(base, &ticket, &code) {
                Ok(SignIn::Token(t)) => Ok(t),
                Ok(SignIn::Refused(e)) => Err(e),
                Ok(SignIn::Totp { .. }) => Err("two-factor sign-in failed".into()),
                Err(e) => Err(e),
            },
            Err(_) => Err("two-factor is on: set PIXEL_RS_TOTP".into()),
        },
        Ok(SignIn::Refused(e)) => Err(e),
        Err(e) => Err(e),
    })
}
