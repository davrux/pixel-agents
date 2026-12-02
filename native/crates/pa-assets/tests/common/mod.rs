//! Test servers: a mock HTTP server answering from a closure, each answer with its own delay and
//! every request logged with its arrival time, a logging proxy, and the real pixel-agents server
//! on port 2724.
#![allow(dead_code, missing_docs)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pa_assets::{ArtEvent, ArtNet, ArtNotify, FetchConfig};
use pa_net::{FixedToken, Http, Origin, tls};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub fn repo() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

pub fn fixtures() -> PathBuf {
    repo().join("native/fixtures")
}

pub fn served(rel: &str) -> Vec<u8> {
    let p = fixtures().join("art/served").join(rel);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    /// When the request was read.
    pub at: Instant,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Held back before the answer is written.
    pub delay: Duration,
}

impl Reply {
    pub fn ok(body: Vec<u8>) -> Reply {
        Reply {
            status: 200,
            headers: Vec::new(),
            body,
            delay: Duration::ZERO,
        }
    }
    pub fn png(body: Vec<u8>) -> Reply {
        Reply::ok(body).header("content-type", "image/png")
    }
    pub fn json(body: &str) -> Reply {
        Reply::ok(body.as_bytes().to_vec()).header("content-type", "application/json")
    }
    pub fn status(status: u16) -> Reply {
        Reply {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            delay: Duration::ZERO,
        }
    }
    pub fn header(mut self, k: &str, v: &str) -> Reply {
        self.headers.push((k.to_owned(), v.to_owned()));
        self
    }
    pub fn after(mut self, d: Duration) -> Reply {
        self.delay = d;
        self
    }
}

pub struct MockHttp {
    pub port: u16,
    pub requests: Arc<Mutex<Vec<Req>>>,
    task: JoinHandle<()>,
}

impl Drop for MockHttp {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn read_head<S: tokio::io::AsyncRead + Unpin>(s: &mut S) -> std::io::Result<Option<Vec<u8>>> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).await? == 0 {
            return Ok(None);
        }
        head.push(b[0]);
        if head.len() > 64 * 1024 {
            return Ok(None);
        }
    }
    Ok(Some(head))
}

fn parse_head(head: &[u8]) -> (String, String, Vec<(String, String)>) {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split(' ');
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let headers = lines
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    (method, path, headers)
}

impl MockHttp {
    pub async fn start<F>(handler: F) -> MockHttp
    where
        F: Fn(&Req) -> Reply + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let handler = Arc::new(handler);
        let seen = requests.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut io, _)) = listener.accept().await else {
                    return;
                };
                let (handler, seen) = (handler.clone(), seen.clone());
                tokio::spawn(async move {
                    while let Ok(Some(head)) = read_head(&mut io).await {
                        let (method, path, headers) = parse_head(&head);
                        let req = Req {
                            method,
                            path,
                            headers,
                            at: Instant::now(),
                        };
                        seen.lock().unwrap().push(req.clone());
                        let r = handler(&req);
                        tokio::time::sleep(r.delay).await;
                        let mut out = format!(
                            "HTTP/1.1 {} X\r\ncontent-length: {}\r\n",
                            r.status,
                            r.body.len()
                        );
                        for (k, v) in &r.headers {
                            out.push_str(&format!("{k}: {v}\r\n"));
                        }
                        out.push_str("\r\n");
                        if io.write_all(out.as_bytes()).await.is_err()
                            || io.write_all(&r.body).await.is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        MockHttp {
            port,
            requests,
            task,
        }
    }

    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn requests(&self) -> Vec<Req> {
        self.requests.lock().unwrap().clone()
    }

    pub fn paths(&self) -> Vec<String> {
        self.requests().into_iter().map(|r| r.path).collect()
    }

    pub fn count(&self, path: &str) -> usize {
        self.requests().iter().filter(|r| r.path == path).count()
    }
}

/// A logging reverse proxy to `upstream` (HTTP/1.1, one request per connection): what the server
/// saw, in the order it saw it, independent of anything pa-assets reports about itself.
pub struct LogProxy {
    pub port: u16,
    pub requests: Arc<Mutex<Vec<Req>>>,
    /// `(path, status)` of every answer the upstream gave, in the order it gave them.
    pub responses: Arc<Mutex<Vec<(String, u16)>>>,
    task: JoinHandle<()>,
}

impl Drop for LogProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl LogProxy {
    pub async fn start(upstream_port: u16) -> LogProxy {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let responses = Arc::new(Mutex::new(Vec::new()));
        let (seen, answered) = (requests.clone(), responses.clone());
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut down, _)) = listener.accept().await else {
                    return;
                };
                let (seen, answered) = (seen.clone(), answered.clone());
                tokio::spawn(async move {
                    let Ok(Some(head)) = read_head(&mut down).await else {
                        return;
                    };
                    let (method, path, headers) = parse_head(&head);
                    seen.lock().unwrap().push(Req {
                        method,
                        path: path.clone(),
                        headers,
                        at: Instant::now(),
                    });
                    let Ok(mut up) =
                        tokio::net::TcpStream::connect(("127.0.0.1", upstream_port)).await
                    else {
                        return;
                    };
                    // One request per connection keeps the proxy a dozen lines.
                    let text = String::from_utf8_lossy(&head)
                        .replace("\r\n\r\n", "\r\nconnection: close\r\n\r\n");
                    if up.write_all(text.as_bytes()).await.is_err() {
                        return;
                    }
                    let Ok(Some(reply)) = read_head(&mut up).await else {
                        return;
                    };
                    let status = String::from_utf8_lossy(&reply)
                        .split(' ')
                        .nth(1)
                        .and_then(|s| s.parse::<u16>().ok())
                        .unwrap_or(0);
                    answered.lock().unwrap().push((path, status));
                    if down.write_all(&reply).await.is_err() {
                        return;
                    }
                    let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
                });
            }
        });
        LogProxy {
            port,
            requests,
            responses,
            task,
        }
    }

    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn requests(&self) -> Vec<Req> {
        self.requests.lock().unwrap().clone()
    }

    pub fn responses(&self) -> Vec<(String, u16)> {
        self.responses.lock().unwrap().clone()
    }
}

/// An `Http` for `origin` with a TOFU config over an empty store and the given bearer.
pub fn http_for(origin: &str, token: Option<&str>) -> Http {
    Http::new(
        Origin::parse(origin).unwrap(),
        tls::tofu_client_config(&tls::TrustStore::default()),
        Arc::new(FixedToken(token.map(str::to_owned))),
    )
}

/// Events collected with the time they were told.
#[derive(Clone, Default)]
pub struct Events(pub Arc<Mutex<Vec<(Instant, ArtEvent)>>>);

impl Events {
    pub fn notify(&self) -> ArtNotify {
        let me = self.0.clone();
        Arc::new(move |e| me.lock().unwrap().push((Instant::now(), e)))
    }
    pub fn all(&self) -> Vec<(Instant, ArtEvent)> {
        self.0.lock().unwrap().clone()
    }
    pub fn count(&self, e: ArtEvent) -> usize {
        self.all().iter().filter(|(_, x)| *x == e).count()
    }
}

pub fn net_for(http: &Http, events: &Events, cfg: FetchConfig) -> ArtNet {
    ArtNet {
        http: http.clone(),
        handle: tokio::runtime::Handle::current(),
        cfg,
        notify: events.notify(),
    }
}

// ---- the real server -------------------------------------------------------------------------------

pub const LIVE_PORT: u16 = 2724;
pub const ADMIN_TOKEN: &str = "nativetest12";

pub struct LiveServer {
    child: Option<std::process::Child>,
}

impl LiveServer {
    pub fn origin() -> String {
        format!("http://127.0.0.1:{LIVE_PORT}")
    }

    /// Starts a server on 2724 over a fresh data directory.
    pub async fn start() -> LiveServer {
        let repo = repo();
        let data_dir = repo.join(format!("native/target/test-data/{LIVE_PORT}"));
        let _ = std::fs::remove_dir_all(&data_dir);
        std::fs::create_dir_all(&data_dir).unwrap();
        let child = std::process::Command::new("node")
            .args(["--import", "tsx", "src/index.ts"])
            .current_dir(repo.join("server"))
            .env("PIXEL_STREAM_PORT", LIVE_PORT.to_string())
            .env("PIXEL_STREAM_HOST", "127.0.0.1")
            .env("PIXEL_STREAM_DATA_DIR", &data_dir)
            .env("PIXEL_ADMIN_TOKEN", ADMIN_TOKEN)
            .env("MOCK", "8")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start the server (node, tsx)");
        let mut s = LiveServer { child: Some(child) };
        s.wait_ready().await;
        s
    }

    async fn wait_ready(&mut self) {
        for _ in 0..600 {
            if let Ok(mut s) = tokio::net::TcpStream::connect(("127.0.0.1", LIVE_PORT)).await {
                let _ = s
                    .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                    .await;
                let mut buf = Vec::new();
                let _ = s.read_to_end(&mut buf).await;
                if String::from_utf8_lossy(&buf).starts_with("HTTP/1.1 200") {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the isolated server did not come up on {LIVE_PORT}");
    }

    /// Kills the child (the process that owns the port) and waits for it.
    pub fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for LiveServer {
    fn drop(&mut self) {
        self.kill();
    }
}
