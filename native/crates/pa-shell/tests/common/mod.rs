//! Shared test support: fixtures, an in-memory secret store, a scripted HTTP server and the
//! adapters that turn the TypeScript bridge's calls into this crate's API.
#![allow(dead_code, missing_docs)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pa_platform::{AppPaths, PlatformError, SecretStore};
use pa_shell::timetracking::client::{
    BoxFut, Method, ReqwestTransport, Transport, TtRequest, TtResponse,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub fn fixture(name: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .expect("fixture JSON")
}

pub fn platform_fixture(name: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/platform")
        .join(name);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .expect("fixture JSON")
}

pub fn shared_fixture(name: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/sharedlogic")
        .join(name);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .expect("fixture JSON")
}

/// A fresh directory under the target dir.
pub fn temp_dir(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pa-shell-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn temp_paths(tag: &str) -> AppPaths {
    AppPaths::at(&temp_dir(tag))
}

/// `{"$undefined":true}`, the generator's marker.
pub fn undefined(v: &Value) -> bool {
    v.get("$undefined").is_some()
}

// ---- secrets ---------------------------------------------------------------------------------------

pub struct MemSecrets {
    pub available: bool,
    map: Mutex<HashMap<String, String>>,
}

impl MemSecrets {
    pub fn new(available: bool) -> Arc<MemSecrets> {
        Arc::new(MemSecrets {
            available,
            map: Mutex::default(),
        })
    }
}

impl SecretStore for MemSecrets {
    fn available(&self) -> bool {
        self.available
    }
    fn get(&self, key: &str) -> pa_platform::Result<Option<String>> {
        Ok(self.map.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> pa_platform::Result<()> {
        if !self.available {
            return Err(PlatformError::Unavailable("no store".into()));
        }
        self.map.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> pa_platform::Result<()> {
        self.map.lock().unwrap().remove(key);
        Ok(())
    }
}

// ---- the scripted server ----------------------------------------------------------------------------

/// One scripted answer.
#[derive(Debug, Clone, Default)]
pub struct Resp {
    pub status: Option<u16>,
    pub json: Option<Value>,
    pub text: Option<String>,
    pub pad: Option<usize>,
    pub headers: Vec<(String, String)>,
    pub throw: bool,
    pub hang: bool,
}

impl Resp {
    pub fn from_fixture(v: &Value) -> Resp {
        Resp {
            status: v.get("status").and_then(Value::as_u64).map(|s| s as u16),
            json: v.get("json").cloned(),
            text: v.get("text").and_then(Value::as_str).map(str::to_owned),
            pad: v.get("pad").and_then(Value::as_u64).map(|n| n as usize),
            headers: v
                .get("headers")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                        .collect()
                })
                .unwrap_or_default(),
            throw: v.get("throw").is_some(),
            hang: v.get("hang").and_then(Value::as_bool).unwrap_or(false),
        }
    }

    /// The status, the body text and whether the body is sent at all.
    pub fn render(&self) -> (u16, Option<String>) {
        let status = self.status.unwrap_or(200);
        let text = if let Some(n) = self.pad {
            Some(format!("{{\"a\":\"{}\"}}", "x".repeat(n)))
        } else if let Some(t) = &self.text {
            Some(t.clone())
        } else if let Some(j) = &self.json {
            Some(serde_json::to_string(j).unwrap())
        } else if status == 204 {
            None
        } else {
            Some(String::new())
        };
        (
            status,
            if matches!(status, 204 | 304) {
                None
            } else {
                text
            },
        )
    }
}

/// What the server saw.
#[derive(Debug, Clone, PartialEq)]
pub struct Logged {
    pub method: String,
    pub target: String,
    pub accept: Option<String>,
    pub content_type: Option<String>,
    pub authorization: Option<String>,
    pub body: Option<String>,
}

impl Logged {
    pub fn to_json(&self) -> Value {
        json!({
            "method": self.method, "target": self.target, "accept": self.accept,
            "contentType": self.content_type, "authorization": self.authorization, "body": self.body,
        })
    }
}

type Script = HashMap<String, Vec<Resp>>;

pub struct Server {
    pub addr: std::net::SocketAddr,
    pub log: Arc<Mutex<Vec<Logged>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn pick(
    script: &Script,
    used: &mut HashMap<String, usize>,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Option<Resp> {
    let mut keys = Vec::new();
    if let Some(g) = body
        .and_then(|b| serde_json::from_str::<Value>(b).ok())
        .and_then(|v| {
            v.get("grant_type")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
    {
        keys.push(format!("{method} {path}#{g}"));
    }
    keys.push(format!("{method} {path}"));
    for k in keys {
        let Some(list) = script.get(&k).filter(|l| !l.is_empty()) else {
            continue;
        };
        let n = used.entry(k).or_insert(0);
        let r = list[(*n).min(list.len() - 1)].clone();
        *n += 1;
        return Some(r);
    }
    None
}

async fn read_request(
    sock: &mut tokio::net::TcpStream,
) -> Option<(String, String, Vec<(String, String)>, Option<String>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = sock.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split(' ');
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = sock.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    let body = (len > 0 || !body.is_empty()).then(|| String::from_utf8_lossy(&body).into_owned());
    Some((method, target, headers, body))
}

impl Server {
    pub async fn start(script: Script) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let log: Arc<Mutex<Vec<Logged>>> = Arc::default();
        let script = Arc::new(script);
        let used: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
        let log2 = log.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let (script, used, log) = (script.clone(), used.clone(), log2.clone());
                tokio::spawn(async move {
                    let Some((method, target, headers, body)) = read_request(&mut sock).await
                    else {
                        return;
                    };
                    let h = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
                    log.lock().unwrap().push(Logged {
                        method: method.clone(),
                        target: target.clone(),
                        accept: h("accept"),
                        content_type: h("content-type"),
                        authorization: h("authorization"),
                        body: body.clone(),
                    });
                    let path = target.split('?').next().unwrap_or("").to_owned();
                    let resp = {
                        let mut u = used.lock().unwrap();
                        pick(&script, &mut u, &method, &path, body.as_deref())
                    };
                    let Some(r) = resp.filter(|r| !r.throw) else {
                        return; // dropped connection: a network error
                    };
                    if r.hang {
                        tokio::time::sleep(Duration::from_secs(120)).await;
                        return;
                    }
                    let (status, text) = r.render();
                    let mut out = format!("HTTP/1.1 {status} X\r\nConnection: close\r\n");
                    let mut has_len = false;
                    for (k, v) in &r.headers {
                        has_len |= k.eq_ignore_ascii_case("content-length");
                        out.push_str(&format!("{k}: {v}\r\n"));
                    }
                    if !has_len {
                        out.push_str(&format!(
                            "Content-Length: {}\r\n",
                            text.as_ref().map_or(0, String::len)
                        ));
                    }
                    out.push_str("\r\n");
                    let _ = sock.write_all(out.as_bytes()).await;
                    if let Some(t) = text {
                        let _ = sock.write_all(t.as_bytes()).await;
                    }
                    let _ = sock.shutdown().await;
                });
            }
        });
        Server { addr, log, task }
    }

    pub fn take_log(&self) -> Vec<Logged> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }
}

/// reqwest to the scripted server, with the URL's scheme and host rewritten so the client keeps
/// believing it talks to `https://tt.example.com`.
pub struct RewriteTransport {
    pub inner: ReqwestTransport,
    pub origin: String,
}

impl Transport for RewriteTransport {
    fn send(&self, mut req: TtRequest) -> BoxFut<'_, Result<TtResponse, String>> {
        let url = url::Url::parse(&req.url).unwrap();
        req.url = format!(
            "{}{}",
            self.origin,
            &req.url[url.origin().ascii_serialization().len()..]
        );
        self.inner.send(req)
    }
}

pub fn method_str(m: Method) -> &'static str {
    m.as_str()
}

/// A tray the host does or does not draw.
pub struct StubTray {
    pub host: bool,
}

impl pa_platform::Tray for StubTray {
    fn host_available(&self) -> bool {
        self.host
    }
    fn set_menu(&mut self, _: Vec<pa_platform::TrayItem>) {}
    fn set_unread(&mut self, _: u32) {}
    fn events(&mut self) -> Vec<pa_platform::TrayEvent> {
        Vec::new()
    }
}

pub fn platform_with_tray(host: bool) -> pa_platform::Platform {
    pa_platform::Platform {
        tray: Box::new(StubTray { host }),
        ..pa_platform::Platform::null()
    }
}
