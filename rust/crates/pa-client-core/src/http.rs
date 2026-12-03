//! Credentialed HTTP with a method, headers and a body — the counterpart of `serverFetch` and the
//! admin `req()` for everything this crate writes. Same credential rule as
//! [`crate::server_io::get`]: the desktop sends `Authorization: Bearer`, the browser relies
//! on its same-origin session cookie.
//!
//! A request never fails as a `Result`: a network failure is status 0 with the error text as the
//! body, exactly like the TypeScript `req()` which returns `{ok:false, status:0, error}`.

use crate::server_io::ServerAccess;
use bevy::tasks::futures_lite::future::{block_on, poll_once};
use bevy::tasks::{AsyncComputeTaskPool, ConditionalSend, IoTaskPool, Task};
use serde_json::Value;

/// One request.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: &'static str,
    /// Absolute path on the server (`/admin/users`).
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

impl Request {
    pub fn new(method: &'static str, path: impl Into<String>) -> Request {
        Request {
            method,
            path: path.into(),
            headers: Vec::new(),
            body: None,
        }
    }

    /// A JSON body (`Content-Type: application/json`).
    pub fn json(mut self, v: &Value) -> Request {
        self.headers.push(("Content-Type".into(), "application/json".into()));
        self.body = Some(v.to_string().into_bytes());
        self
    }

    pub fn header(mut self, k: &str, v: &str) -> Request {
        self.headers.push((k.into(), v.into()));
        self
    }

    pub fn bytes(mut self, body: Vec<u8>) -> Request {
        self.body = Some(body);
        self
    }
}

/// The answer. `status == 0` means the server was not reached (`body` holds the reason).
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The body as JSON; a non-JSON body is `{}` (`res.json().catch(() => ({}))`).
    pub fn json(&self) -> Value {
        serde_json::from_slice::<Value>(&self.body).unwrap_or_else(|_| Value::Object(Default::default()))
    }

    /// `data.error` when not ok; the transport's message for status 0.
    pub fn error(&self) -> Option<String> {
        if self.ok() {
            return None;
        }
        if self.status == 0 {
            return Some(String::from_utf8_lossy(&self.body).into_owned());
        }
        self.json().get("error").and_then(Value::as_str).map(str::to_owned)
    }

    /// `body.error ?? "HTTP <status>"` — the editor's and the television's refusal text.
    pub fn reason(&self) -> String {
        if self.status == 0 {
            return "The server did not answer.".into();
        }
        self.json()
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("HTTP {}", self.status))
    }
}

/// Send `req` to the server.
#[cfg(not(target_arch = "wasm32"))]
pub async fn send(access: &ServerAccess, req: Request) -> Reply {
    let url = format!("{}{}", access.base, req.path);
    let bearer = access.bearer.clone();
    blocking::unblock(move || {
        static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
        let agent = AGENT.get_or_init(|| {
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .new_agent()
        });
        let auth = bearer.map(|b| format!("Bearer {b}"));
        macro_rules! finish {
            ($b:expr) => {{
                let mut b = $b;
                if let Some(a) = &auth {
                    b = b.header("Authorization", a);
                }
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                b
            }};
        }
        let body = req.body.clone().unwrap_or_default();
        let res = match req.method {
            "GET" => finish!(agent.get(&url)).call(),
            "DELETE" => finish!(agent.delete(&url)).call(),
            "POST" => finish!(agent.post(&url)).send(&body[..]),
            "PUT" => finish!(agent.put(&url)).send(&body[..]),
            "PATCH" => finish!(agent.patch(&url)).send(&body[..]),
            m => {
                return Reply {
                    status: 0,
                    body: format!("unsupported method {m}").into_bytes(),
                };
            }
        };
        match res {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let body = resp
                    .body_mut()
                    .with_config()
                    .limit(64 * 1024 * 1024)
                    .read_to_vec()
                    .unwrap_or_default();
                Reply { status, body }
            }
            Err(e) => Reply {
                status: 0,
                body: e.to_string().into_bytes(),
            },
        }
    })
    .await
}

/// Send `req` to the page's own origin; the cookie rides along because it is same-origin.
#[cfg(target_arch = "wasm32")]
pub async fn send(access: &ServerAccess, req: Request) -> Reply {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let fail = |e: wasm_bindgen::JsValue| Reply {
        status: 0,
        body: e
            .dyn_ref::<js_sys::Error>()
            .map(|e| String::from(e.message()))
            .unwrap_or_else(|| "could not reach the server".into())
            .into_bytes(),
    };
    let url = format!("{}{}", access.base, req.path);
    let Some(window) = web_sys::window() else {
        return Reply {
            status: 0,
            body: b"no window".to_vec(),
        };
    };
    let init = web_sys::RequestInit::new();
    init.set_method(req.method);
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    let headers = match web_sys::Headers::new() {
        Ok(h) => h,
        Err(e) => return fail(e),
    };
    for (k, v) in &req.headers {
        if let Err(e) = headers.set(k, v) {
            return fail(e);
        }
    }
    init.set_headers(&headers);
    if let Some(b) = &req.body {
        let arr = js_sys::Uint8Array::from(&b[..]);
        init.set_body(&arr);
    }
    let resp = match JsFuture::from(window.fetch_with_str_and_init(&url, &init)).await {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let Ok(resp) = resp.dyn_into::<web_sys::Response>() else {
        return Reply {
            status: 0,
            body: b"not a Response".to_vec(),
        };
    };
    let status = resp.status();
    let body = match resp.array_buffer() {
        Ok(p) => match JsFuture::from(p).await {
            Ok(buf) => js_sys::Uint8Array::new(&buf).to_vec(),
            Err(_) => Vec::new(),
        },
        Err(_) => Vec::new(),
    };
    Reply { status, body }
}

/// Start `req` on the IO pool.
pub fn spawn(access: &ServerAccess, req: Request) -> Task<Reply> {
    let access = access.clone();
    IoTaskPool::get().spawn(async move { send(&access, req).await })
}

/// Run CPU-heavy work (encoding, packing) off the UI thread where there is one.
pub fn compute<T: ConditionalSend + 'static>(f: impl FnOnce() -> T + ConditionalSend + 'static) -> Task<T> {
    AsyncComputeTaskPool::get().spawn(async move { f() })
}

/// Any future on the IO pool.
pub fn spawn_future<T: ConditionalSend + 'static>(f: impl Future<Output = T> + ConditionalSend + 'static) -> Task<T> {
    IoTaskPool::get().spawn(f)
}

/// The result of a task if it has finished.
pub fn poll<T>(task: &mut Task<T>) -> Option<T> {
    block_on(poll_once(task))
}

/// `encodeURIComponent`.
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_uri_component() {
        assert_eq!(enc("pa:ann b/é"), "pa%3Aann%20b%2F%C3%A9");
        assert_eq!(enc("char_3"), "char_3");
    }

    #[test]
    fn reply_reasons() {
        let r = Reply {
            status: 400,
            body: br#"{"error":"bad name"}"#.to_vec(),
        };
        assert_eq!(r.reason(), "bad name");
        assert_eq!(r.error().as_deref(), Some("bad name"));
        let r = Reply {
            status: 413,
            body: b"<html>".to_vec(),
        };
        assert_eq!(r.reason(), "HTTP 413");
        assert!(r.json().as_object().unwrap().is_empty());
    }
}
