//! Shared test support: in-memory secrets, a recording notifier, a minimal HTTP server for the
//! first-party requests, and helpers to wait for session signals.
#![allow(dead_code, missing_docs)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pa_matrix_session::{EventRx, SessionServices, SessionSignal};
use pa_platform::{Notifier, SecretStore};

#[derive(Default)]
pub struct MemSecrets {
    map: Mutex<HashMap<String, String>>,
    pub refuse_writes: AtomicBool,
}

impl MemSecrets {
    pub fn keys(&self) -> Vec<String> {
        let mut k: Vec<String> = self.map.lock().unwrap().keys().cloned().collect();
        k.sort();
        k
    }
}

impl SecretStore for MemSecrets {
    fn available(&self) -> bool {
        !self.refuse_writes.load(Ordering::Relaxed)
    }
    fn get(&self, key: &str) -> pa_platform::Result<Option<String>> {
        Ok(self.map.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> pa_platform::Result<()> {
        if self.refuse_writes.load(Ordering::Relaxed) {
            return Err(pa_platform::PlatformError::Unavailable(
                "test: no secret service".into(),
            ));
        }
        self.map
            .lock()
            .unwrap()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }
    fn delete(&self, key: &str) -> pa_platform::Result<()> {
        self.map.lock().unwrap().remove(key);
        Ok(())
    }
}

/// A secret store on disk (one file per key), so two PROCESSES can share it.
pub struct FileSecrets(pub PathBuf);

impl FileSecrets {
    fn path(&self, key: &str) -> PathBuf {
        let safe: String = key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.0.join(safe)
    }
}

impl SecretStore for FileSecrets {
    fn available(&self) -> bool {
        true
    }
    fn get(&self, key: &str) -> pa_platform::Result<Option<String>> {
        Ok(std::fs::read_to_string(self.path(key)).ok())
    }
    fn set(&self, key: &str, value: &str) -> pa_platform::Result<()> {
        std::fs::create_dir_all(&self.0)
            .map_err(|e| pa_platform::PlatformError::Unavailable(e.to_string()))?;
        std::fs::write(self.path(key), value)
            .map_err(|e| pa_platform::PlatformError::Unavailable(e.to_string()))
    }
    fn delete(&self, key: &str) -> pa_platform::Result<()> {
        let _ = std::fs::remove_file(self.path(key));
        Ok(())
    }
}

#[derive(Default)]
pub struct RecNotifier {
    pub sent: Mutex<Vec<(String, String)>>,
}

impl Notifier for RecNotifier {
    fn notify_ext(
        &self,
        title: &str,
        body: &str,
        _tag: Option<&str>,
        _silent: bool,
    ) -> pa_platform::Result<()> {
        self.sent
            .lock()
            .unwrap()
            .push((title.to_owned(), body.to_owned()));
        Ok(())
    }
    fn take_clicked(&self) -> bool {
        false
    }
}

pub struct Rig {
    pub secrets: Arc<MemSecrets>,
    pub notifier: Arc<RecNotifier>,
    pub attention: Arc<AtomicU32>,
    pub dir: PathBuf,
}

impl Rig {
    pub fn new(name: &str) -> Rig {
        let dir =
            std::env::temp_dir().join(format!("pa-mxs-{name}-{}-{}", std::process::id(), unique()));
        let _ = std::fs::remove_dir_all(&dir);
        Rig {
            secrets: Arc::new(MemSecrets::default()),
            notifier: Arc::new(RecNotifier::default()),
            attention: Arc::new(AtomicU32::new(0)),
            dir,
        }
    }

    pub fn services(&self) -> SessionServices {
        let a = self.attention.clone();
        SessionServices {
            secrets: self.secrets.clone(),
            notifier: self.notifier.clone(),
            attention: Arc::new(move || {
                a.fetch_add(1, Ordering::SeqCst);
            }),
        }
    }

    pub fn paths(&self) -> pa_matrix_session::StorePaths {
        pa_matrix_session::StorePaths {
            dir: self.dir.join("matrix"),
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn unique() -> u64 {
    use std::sync::atomic::AtomicU64;
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::SeqCst)
}

/// A `pa_net::Http` with the TOFU config (the pixel-agents server is never contacted).
pub fn http() -> pa_net::Http {
    let tls = pa_net::tls::tofu_client_config(&pa_net::tls::TrustStore::default());
    pa_net::Http::new(
        pa_net::Origin::parse("http://127.0.0.1:1").unwrap(),
        tls,
        Arc::new(pa_net::FixedToken(None)),
    )
}

/// Waits for a signal matching `pred`, returning everything seen up to and including it.
pub async fn until(
    rx: &mut EventRx<SessionSignal>,
    what: &str,
    pred: impl Fn(&SessionSignal) -> bool,
) -> Vec<SessionSignal> {
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(s)) => {
                let hit = pred(&s);
                seen.push(s);
                if hit {
                    return seen;
                }
            }
            _ => panic!("timed out waiting for {what}; saw {seen:#?}"),
        }
    }
}

/// A recorded request of the minimal server.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

/// One scripted answer.
pub struct Answer {
    pub status: u16,
    pub reason: &'static str,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Answer {
    pub fn json(status: u16, v: serde_json::Value) -> Answer {
        Answer {
            status,
            reason: "",
            headers: vec![("Content-Type", "application/json".into())],
            body: v.to_string(),
        }
    }
}

pub struct MiniServer {
    pub port: u16,
    pub requests: Arc<Mutex<Vec<Recorded>>>,
}

/// Serves `handler` on loopback until the process ends (one thread per connection).
pub fn mini_server(handler: impl Fn(&Recorded) -> Answer + Send + Sync + 'static) -> MiniServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let handler = Arc::new(handler);
    let reqs = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let handler = handler.clone();
            let reqs = reqs.clone();
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let head_end;
                loop {
                    let n = stream.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        head_end = i + 4;
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let mut lines = head.split("\r\n");
                let first = lines.next().unwrap_or("");
                let mut it = first.split(' ');
                let method = it.next().unwrap_or("").to_owned();
                let path = it.next().unwrap_or("").to_owned();
                let mut headers = HashMap::new();
                for l in lines {
                    if let Some((k, v)) = l.split_once(':') {
                        headers.insert(k.trim().to_lowercase(), v.trim().to_owned());
                    }
                }
                let len: usize = headers
                    .get("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                while buf.len() < head_end + len {
                    let n = stream.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let body = String::from_utf8_lossy(
                    &buf[head_end..head_end + len.min(buf.len() - head_end)],
                )
                .to_string();
                let rec = Recorded {
                    method,
                    path,
                    headers,
                    body,
                };
                let a = handler(&rec);
                reqs.lock().unwrap().push(rec);
                let mut out = format!(
                    "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    a.status,
                    a.reason,
                    a.body.len()
                );
                for (k, v) in &a.headers {
                    out.push_str(&format!("{k}: {v}\r\n"));
                }
                out.push_str("\r\n");
                out.push_str(&a.body);
                let _ = stream.write_all(out.as_bytes());
            });
        }
    });
    MiniServer { port, requests }
}

/// A scripted `/sync`: each request takes the next queued response; with nothing queued the
/// homeserver "long-polls" (answers an empty sync after a short delay). `fail` makes every request
/// answer 500 until cleared.
#[derive(Clone, Default)]
pub struct SyncScript {
    queue: Arc<Mutex<std::collections::VecDeque<serde_json::Value>>>,
    pub fail: Arc<AtomicBool>,
    pub served: Arc<AtomicU32>,
    pub queries: Arc<Mutex<Vec<String>>>,
}

impl SyncScript {
    /// Queues a response. Its `next_batch` is replaced by a fresh token: the SDK drops a response
    /// whose token equals the one it already holds, and every `SyncResponseBuilder` starts at the
    /// same one.
    pub fn push(&self, mut v: serde_json::Value) {
        static N: AtomicU32 = AtomicU32::new(0);
        v["next_batch"] = serde_json::json!(format!("script-{}", N.fetch_add(1, Ordering::SeqCst)));
        self.queue.lock().unwrap().push_back(v);
    }

    pub async fn mount(&self, server: &matrix_sdk::test_utils::mocks::MatrixMockServer) {
        use matrix_sdk::test_utils::wiremock::matchers::{method, path_regex};
        use matrix_sdk::test_utils::wiremock::{Mock, Request, ResponseTemplate};
        let me = self.clone();
        Mock::given(method("GET"))
            .and(path_regex(r"^/_matrix/client/v3/sync"))
            .respond_with(move |req: &Request| {
                me.served.fetch_add(1, Ordering::SeqCst);
                me.queries
                    .lock()
                    .unwrap()
                    .push(req.url.query().unwrap_or("").to_owned());
                if me.fail.load(Ordering::SeqCst) {
                    return ResponseTemplate::new(500).set_body_json(
                        serde_json::json!({"errcode": "M_UNKNOWN", "error": "down"}),
                    );
                }
                match me.queue.lock().unwrap().pop_front() {
                    Some(v) => ResponseTemplate::new(200).set_body_json(v),
                    None => {
                        let n = me.served.load(Ordering::SeqCst);
                        ResponseTemplate::new(200)
                            .set_body_json(serde_json::json!({"next_batch": format!("idle-{n}")}))
                            .set_delay(Duration::from_millis(250))
                    }
                }
            })
            .mount(server.server())
            .await;
    }
}

/// Polls `cond` for up to `secs` seconds.
pub async fn wait_for(what: &str, secs: u64, mut cond: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    while !cond() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// ------------------------------------------------------------------------- the TypeScript codec

pub fn repo() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

/// Node and tsx are there (the key-file oracle needs both); says so on stderr when not.
pub fn node_ready() -> bool {
    let ok = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
        && repo().join("server/node_modules/.bin/tsx").exists();
    if !ok {
        #[allow(clippy::print_stderr)]
        {
            eprintln!("skipping: node or server/node_modules/tsx is not available");
        }
    }
    ok
}

/// Runs the TypeScript key-file codec (`native/oracle/pa-matrix-session/keyfile-interop.mts`) from
/// `server/`, where tsx lives.
pub async fn ts(args: &[&str]) -> String {
    let out = tokio::process::Command::new("node")
        .current_dir(repo().join("server"))
        .args(["--import", "tsx"])
        .arg(repo().join("native/oracle/pa-matrix-session/keyfile-interop.mts"))
        .args(args)
        .output()
        .await
        .expect("node starts");
    assert!(
        out.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
