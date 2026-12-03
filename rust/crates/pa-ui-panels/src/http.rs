//! Credentialed JSON requests (GET / POST / DELETE) for the account routes the panels use:
//! `/account/totp*`, `/auth/oauth/link/*`, `/tv/screen*`, `/health`, `/desktop/signout`.
//!
//! Same credential rules as `pa_client_core::server_io::get`: on the desktop the bearer from
//! [`ServerAccess`], in the browser the same-origin session cookie. Every answer is read whatever
//! its status (the routes explain a refusal in `{error}`), and `no-store` is asked for because
//! "is 2FA on" can change between two opens of Settings.

use bevy::prelude::*;
use bevy::tasks::futures_lite::future::{block_on, poll_once};
use bevy::tasks::{IoTaskPool, Task};
use pa_client_core::http as core_http;
use pa_client_core::server_io::ServerAccess;
use serde_json::Value;

/// One answer: the status and the body as JSON (`Null` when it was empty or not JSON).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    /// The server's `error` string, or `fallback`.
    pub fn error_or(&self, fallback: &str) -> String {
        self.body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or(fallback)
            .to_owned()
    }
}

/// What a request is made of.
#[derive(Debug, Clone)]
pub struct Req {
    pub method: &'static str,
    pub path: String,
    pub json: Option<Value>,
    pub headers: Vec<(String, String)>,
    /// A raw body (`/tv/screen` uploads a PNG); wins over `json`.
    pub bytes: Option<Vec<u8>>,
}

impl Req {
    pub fn get(path: &str) -> Req {
        Req {
            method: "GET",
            path: path.to_owned(),
            json: None,
            headers: Vec::new(),
            bytes: None,
        }
    }
    pub fn post(path: &str, json: Value) -> Req {
        Req {
            method: "POST",
            path: path.to_owned(),
            json: Some(json),
            headers: Vec::new(),
            bytes: None,
        }
    }
    pub fn header(mut self, k: &str, v: &str) -> Req {
        self.headers.push((k.to_owned(), v.to_owned()));
        self
    }
}

/// A request in flight. `Err` is a transport failure (no answer at all).
pub struct Pending(Task<Result<Reply, String>>);

impl Pending {
    /// The answer, once it is there (call every frame).
    pub fn poll(&mut self) -> Option<Result<Reply, String>> {
        block_on(poll_once(&mut self.0))
    }
}

/// Start a request on the IO pool.
pub fn spawn(access: &ServerAccess, req: Req) -> Pending {
    let access = access.clone();
    Pending(IoTaskPool::get().spawn(async move { send(&access, req).await }))
}

/// Poll an optional pending request; clears it and returns the answer when it lands.
pub fn take(slot: &mut Option<Pending>) -> Option<Result<Reply, String>> {
    let r = slot.as_mut()?.poll()?;
    *slot = None;
    Some(r)
}

/// Through the one transport in [`pa_client_core::http`], with `no-store` and the body chosen
/// as this crate's [`Req`] says (raw bytes win over JSON).
async fn send(access: &ServerAccess, req: Req) -> Result<Reply, String> {
    let mut r = core_http::Request::new(req.method, req.path).header("Cache-Control", "no-store");
    for (k, v) in &req.headers {
        r = r.header(k, v);
    }
    if let Some(b) = req.bytes {
        r = r.bytes(b);
    } else if let Some(j) = &req.json {
        r = r.json(j);
    }
    let reply = core_http::send(access, r).await;
    if reply.status == 0 {
        return Err(String::from_utf8_lossy(&reply.body).into_owned());
    }
    Ok(Reply {
        status: reply.status,
        body: serde_json::from_slice(&reply.body).unwrap_or(Value::Null),
    })
}

/// Start the app over (the Phaser client's `reloadApp()`): see [`pa_client_core::app::reload`].
pub fn reload_app() {
    pa_client_core::app::reload();
}
