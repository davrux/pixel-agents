//! Credentialed GETs against the pixel-agents server, with the answer's status kept: the arcade's
//! catalog, a cabinet's allow-list, the content probe (ARCADE-18/20 tell a 401 from a 404) and
//! `/timetracking/config`. Same credential rules as `pa_client_core::server_io::get` — the bearer
//! on the desktop, the same-origin session cookie in the browser — and never `Accept: text/html`,
//! which would make the gate answer a refusal with the login page as a 200 (arcade.md §3.1).

use bevy::tasks::futures_lite::future::{block_on, poll_once};
use bevy::tasks::{IoTaskPool, Task};
use pa_client_core::server_io::ServerAccess;

/// One answer: the status and at most `max` bytes of the body.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

/// A request in flight; `Err` is a transport failure (no answer at all).
pub struct Pending(Task<Result<Reply, String>>);

impl Pending {
    pub fn poll(&mut self) -> Option<Result<Reply, String>> {
        block_on(poll_once(&mut self.0))
    }
}

/// GET `path` on the IO pool. `range` is sent as a `Range` header; only `max` bytes are kept.
pub fn get(access: &ServerAccess, path: &str, range: Option<&str>, max: usize) -> Pending {
    let access = access.clone();
    let path = path.to_owned();
    let range = range.map(str::to_owned);
    Pending(IoTaskPool::get().spawn(async move { send(&access, &path, range.as_deref(), max).await }))
}

#[cfg(not(target_arch = "wasm32"))]
async fn send(access: &ServerAccess, path: &str, range: Option<&str>, max: usize) -> Result<Reply, String> {
    use std::io::Read;
    let url = format!("{}{}", access.base, path);
    let bearer = access.bearer.clone();
    let range = range.map(str::to_owned);
    blocking::unblock(move || {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(20)))
            .build()
            .new_agent();
        let mut req = agent
            .get(&url)
            .header("Accept", "application/json, */*;q=0.1")
            .header("Cache-Control", "no-store");
        if let Some(b) = &bearer {
            req = req.header("Authorization", &format!("Bearer {b}"));
        }
        if let Some(r) = &range {
            req = req.header("Range", r);
        }
        let resp = req.call().map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let mut body = Vec::new();
        let _ = resp.into_body().into_reader().take(max as u64).read_to_end(&mut body);
        Ok(Reply { status, body })
    })
    .await
}

#[cfg(target_arch = "wasm32")]
async fn send(access: &ServerAccess, path: &str, range: Option<&str>, max: usize) -> Result<Reply, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let url = format!("{}{}", access.base, path);
    let window = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    init.set_cache(web_sys::RequestCache::NoStore);
    let headers = web_sys::Headers::new().map_err(|e| format!("{e:?}"))?;
    let _ = headers.set("Accept", "application/json, */*;q=0.1");
    if let Some(r) = range {
        let _ = headers.set("Range", r);
    }
    init.set_headers(&headers);
    let resp = JsFuture::from(window.fetch_with_str_and_init(&url, &init))
        .await
        .map_err(|e| format!("{e:?}"))?;
    let resp: web_sys::Response = resp.dyn_into().map_err(|_| "not a Response")?;
    let status = resp.status();
    let mut body = match resp.array_buffer() {
        Ok(p) => JsFuture::from(p)
            .await
            .map(|b| js_sys::Uint8Array::new(&b).to_vec())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    body.truncate(max);
    Ok(Reply { status, body })
}
