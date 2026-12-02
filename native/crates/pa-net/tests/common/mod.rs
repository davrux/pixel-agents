//! Test servers: an HTTP(S) server answering from a closure, a WebSocket server handing each
//! upgraded socket to a closure, and the real pixel-agents server started on port 2720.
#![allow(dead_code, missing_docs)]

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use pa_net::{FixedToken, Http, Origin, tls};
use sha1::Digest as _;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type BoxIo = Box<dyn Io>;

#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    /// Path with query.
    pub path: String,
    /// Names lower-cased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn json(status: u16, body: &str) -> Resp {
        Resp {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: body.as_bytes().to_vec(),
        }
    }
    pub fn empty(status: u16) -> Resp {
        Resp {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
}

async fn read_head<S: AsyncRead + Unpin>(s: &mut S) -> std::io::Result<Option<Vec<u8>>> {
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

pub struct FakeHttp {
    pub port: u16,
    pub requests: Arc<Mutex<Vec<Req>>>,
    task: JoinHandle<()>,
}

impl Drop for FakeHttp {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeHttp {
    pub async fn start<F>(handler: F) -> FakeHttp
    where
        F: Fn(&Req) -> Resp + Send + Sync + 'static,
    {
        FakeHttp::start_inner(handler, None).await
    }

    pub async fn start_tls<F>(handler: F, tls: Arc<rustls::ServerConfig>) -> FakeHttp
    where
        F: Fn(&Req) -> Resp + Send + Sync + 'static,
    {
        FakeHttp::start_inner(handler, Some(tls)).await
    }

    async fn start_inner<F>(handler: F, tls: Option<Arc<rustls::ServerConfig>>) -> FakeHttp
    where
        F: Fn(&Req) -> Resp + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let handler = Arc::new(handler);
        let seen = requests.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let handler = handler.clone();
                let seen = seen.clone();
                let tls = tls.clone();
                tokio::spawn(async move {
                    let mut io: BoxIo = match tls {
                        Some(cfg) => match tokio_rustls::TlsAcceptor::from(cfg).accept(tcp).await {
                            Ok(s) => Box::new(s),
                            Err(_) => return,
                        },
                        None => Box::new(tcp),
                    };
                    while let Ok(Some(head)) = read_head(&mut io).await {
                        let (method, path, headers) = parse_head(&head);
                        let len = headers
                            .iter()
                            .find(|(k, _)| k == "content-length")
                            .and_then(|(_, v)| v.parse::<usize>().ok())
                            .unwrap_or(0);
                        let mut body = vec![0u8; len];
                        if io.read_exact(&mut body).await.is_err() {
                            return;
                        }
                        let req = Req {
                            method,
                            path,
                            headers,
                            body,
                        };
                        seen.lock().unwrap().push(req.clone());
                        let r = handler(&req);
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
        FakeHttp {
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
}

/// An `Http` for `origin` with a TOFU config over an empty store and the given bearer.
pub fn http_for(origin: &str, token: Option<&str>) -> Http {
    let store = tls::TrustStore::default();
    Http::new(
        Origin::parse(origin).unwrap(),
        tls::tofu_client_config(&store),
        Arc::new(FixedToken(token.map(str::to_owned))),
    )
}

// ---- a WebSocket server --------------------------------------------------------------------------

pub type WsServerSocket = yawc::WebSocket<BoxIo>;
pub type WsHandler =
    Arc<dyn Fn(WsServerSocket, String) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

pub struct FakeWs {
    pub port: u16,
    /// Path (with query) of every upgrade request, in order.
    pub upgrades: Arc<Mutex<Vec<String>>>,
    /// The `Sec-WebSocket-Extensions` header of every upgrade request.
    pub extensions: Arc<Mutex<Vec<Option<String>>>>,
    /// Every header (names lower-cased) of every upgrade request.
    pub headers: Arc<Mutex<Vec<Vec<(String, String)>>>>,
    task: JoinHandle<()>,
}

impl Drop for FakeWs {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeWs {
    pub async fn start(handler: WsHandler) -> FakeWs {
        FakeWs::start_with(handler, None).await
    }

    pub async fn start_tls(handler: WsHandler, tls: Arc<rustls::ServerConfig>) -> FakeWs {
        FakeWs::start_with(handler, Some(tls)).await
    }

    async fn start_with(handler: WsHandler, tls: Option<Arc<rustls::ServerConfig>>) -> FakeWs {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let upgrades = Arc::new(Mutex::new(Vec::new()));
        let extensions = Arc::new(Mutex::new(Vec::new()));
        let all_headers = Arc::new(Mutex::new(Vec::new()));
        let (u2, e2, h2) = (upgrades.clone(), extensions.clone(), all_headers.clone());
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let (handler, tls, u2, e2, h2) = (
                    handler.clone(),
                    tls.clone(),
                    u2.clone(),
                    e2.clone(),
                    h2.clone(),
                );
                tokio::spawn(async move {
                    let mut io: BoxIo = match tls {
                        Some(cfg) => match tokio_rustls::TlsAcceptor::from(cfg).accept(tcp).await {
                            Ok(s) => Box::new(s),
                            Err(_) => return,
                        },
                        None => Box::new(tcp),
                    };
                    let Ok(Some(head)) = read_head(&mut io).await else {
                        return;
                    };
                    let (_, path, headers) = parse_head(&head);
                    let Some(key) = headers
                        .iter()
                        .find(|(k, _)| k == "sec-websocket-key")
                        .map(|(_, v)| v.clone())
                    else {
                        let _ = io
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok")
                            .await;
                        return;
                    };
                    u2.lock().unwrap().push(path.clone());
                    h2.lock().unwrap().push(headers.clone());
                    e2.lock().unwrap().push(
                        headers
                            .iter()
                            .find(|(k, _)| k == "sec-websocket-extensions")
                            .map(|(_, v)| v.clone()),
                    );
                    let mut sha = sha1::Sha1::new();
                    sha.update(key.as_bytes());
                    sha.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
                    let accept = base64::engine::general_purpose::STANDARD.encode(sha.finalize());
                    let resp = format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    );
                    if io.write_all(resp.as_bytes()).await.is_err() {
                        return;
                    }
                    let ws = yawc::WebSocket::from_stream(
                        io,
                        yawc::Role::Server,
                        yawc::Options::default().with_max_payload_read(64 << 20),
                    )
                    .unwrap();
                    handler(ws, path).await;
                });
            }
        });
        FakeWs {
            port,
            upgrades,
            extensions,
            headers: all_headers,
            task,
        }
    }

    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

// ---- certificates ----------------------------------------------------------------------------------

pub struct Cert {
    pub der: rustls::pki_types::CertificateDer<'static>,
    pub key_der: Vec<u8>,
    pub params_key: rcgen::KeyPair,
}

/// A self-signed leaf for `names`.
pub fn self_signed(names: &[&str]) -> Cert {
    let key = rcgen::KeyPair::generate().unwrap();
    let params =
        rcgen::CertificateParams::new(names.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
            .unwrap();
    let cert = params.self_signed(&key).unwrap();
    Cert {
        der: cert.der().clone(),
        key_der: key.serialize_der(),
        params_key: key,
    }
}

pub fn server_config(cert: &Cert) -> Arc<rustls::ServerConfig> {
    let key = rustls::pki_types::PrivateKeyDer::try_from(cert.key_der.clone()).unwrap();
    Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der.clone()], key)
        .unwrap(),
    )
}

pub fn tofu_http(origin: &str, handle: &tls::TrustHandle, token: Option<&str>) -> Http {
    Http::new(
        Origin::parse(origin).unwrap(),
        tls::tofu_client_config_for(handle),
        Arc::new(FixedToken(token.map(str::to_owned))),
    )
}

// ---- the real server -----------------------------------------------------------------------------

pub const LIVE_PORT: u16 = 2720;
pub const ADMIN_TOKEN: &str = "nativetest12";

pub struct LiveServer {
    child: Option<std::process::Child>,
    data_dir: std::path::PathBuf,
}

fn repo() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

impl LiveServer {
    pub fn origin() -> String {
        format!("http://127.0.0.1:{LIVE_PORT}")
    }

    /// Starts a server on 2720 over a fresh data directory (or the existing one, with `fresh` false).
    pub async fn start(fresh: bool) -> LiveServer {
        let repo = repo();
        let data_dir = repo.join(format!("native/target/test-data/{LIVE_PORT}"));
        if fresh {
            let _ = std::fs::remove_dir_all(&data_dir);
        }
        std::fs::create_dir_all(&data_dir).unwrap();
        let mut s = LiveServer {
            child: None,
            data_dir,
        };
        s.spawn();
        s.wait_ready().await;
        s
    }

    fn spawn(&mut self) {
        let child = std::process::Command::new("node")
            .args(["--import", "tsx", "src/index.ts"])
            .current_dir(repo().join("server"))
            .env("PIXEL_STREAM_PORT", LIVE_PORT.to_string())
            .env("PIXEL_STREAM_HOST", "127.0.0.1")
            .env("PIXEL_STREAM_DATA_DIR", &self.data_dir)
            .env("PIXEL_ADMIN_TOKEN", ADMIN_TOKEN)
            .env("MOCK", "8")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start the server (node, tsx)");
        self.child = Some(child);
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
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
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

    /// Starts it again over the same data directory.
    pub async fn restart(&mut self) {
        self.kill();
        self.spawn();
        self.wait_ready().await;
    }
}

impl Drop for LiveServer {
    fn drop(&mut self) {
        self.kill();
    }
}

// ---- TOTP (RFC 6238, SHA-1, 30 s, 6 digits) ------------------------------------------------------

fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..20].copy_from_slice(&sha1::Sha1::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = sha1::Sha1::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let ih = inner.finalize();
    let mut outer = sha1::Sha1::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(ih);
    outer.finalize().into()
}

fn base32_decode(s: &str) -> Vec<u8> {
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::new();
    for c in s.bytes().filter(|c| *c != b'=' && *c != b' ') {
        let v = match c.to_ascii_uppercase() {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'2'..=b'7' => c - b'2' + 26,
            _ => continue,
        };
        bits = (bits << 5) | u32::from(v);
        n += 5;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
            bits &= (1 << n) - 1;
        }
    }
    out
}

pub fn totp_code(secret_base32: &str, unix_seconds: u64) -> String {
    let key = base32_decode(secret_base32);
    let step = unix_seconds / 30;
    let h = hmac_sha1(&key, &step.to_be_bytes());
    let o = usize::from(h[19] & 0xf);
    let v = u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]) % 1_000_000;
    format!("{v:06}")
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn totp_matches_rfc_6238_vectors() {
    // RFC 6238 appendix B, SHA-1, secret "12345678901234567890" (base32 GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ)
    let s = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
    assert_eq!(totp_code(s, 59), "287082");
    assert_eq!(totp_code(s, 1111111109), "081804");
    assert_eq!(totp_code(s, 20000000000), "353130");
}

// ---- a private CA ----------------------------------------------------------------------------------

pub struct Ca {
    pub der: rustls::pki_types::CertificateDer<'static>,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
}

pub fn ca() -> Ca {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "Test Root");
    params.key_usages = vec![
        rcgen::KeyUsagePurpose::KeyCertSign,
        rcgen::KeyUsagePurpose::CrlSign,
    ];
    let cert = params.self_signed(&key).unwrap();
    Ca {
        der: cert.der().clone(),
        issuer: rcgen::Issuer::new(params, key),
    }
}

/// A leaf signed by `ca` for `names`; `expired` puts its validity in the past.
pub fn leaf(ca: &Ca, names: &[&str], cn: &str, expired: bool) -> Cert {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params =
        rcgen::CertificateParams::new(names.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
            .unwrap();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, cn);
    if expired {
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(2021, 1, 1);
    }
    let cert = params.signed_by(&key, &ca.issuer).unwrap();
    Cert {
        der: cert.der().clone(),
        key_der: key.serialize_der(),
        params_key: key,
    }
}

/// A server config presenting `cert`'s certificate but signing with `key_from`'s key.
pub fn server_config_wrong_key(cert: &Cert, key_from: &Cert) -> Arc<rustls::ServerConfig> {
    #[derive(Debug)]
    struct Fixed(Arc<rustls::sign::CertifiedKey>);
    impl rustls::server::ResolvesServerCert for Fixed {
        fn resolve(
            &self,
            _: rustls::server::ClientHello<'_>,
        ) -> Option<Arc<rustls::sign::CertifiedKey>> {
            Some(self.0.clone())
        }
    }
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let key = rustls::pki_types::PrivateKeyDer::try_from(key_from.key_der.clone()).unwrap();
    let signing = provider.key_provider.load_private_key(key).unwrap();
    let certified = rustls::sign::CertifiedKey::new(vec![cert.der.clone()], signing);
    Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Fixed(Arc::new(certified)))),
    )
}

// ---- the recorded Electron fixtures --------------------------------------------------------------

pub fn fixtures_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn load_fixture(rel: &str) -> serde_json::Value {
    let p = fixtures_dir().join(rel);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}

/// A recorded request/response body: inline text or a file under `fixtures/http/`.
pub fn body_bytes(body: &serde_json::Value) -> Vec<u8> {
    match body.get("kind").and_then(|k| k.as_str()) {
        Some("inline") => body["text"]
            .as_str()
            .unwrap_or_default()
            .as_bytes()
            .to_vec(),
        Some("file") => std::fs::read(
            fixtures_dir()
                .join("http")
                .join(body["file"].as_str().unwrap()),
        )
        .unwrap(),
        _ => Vec::new(),
    }
}

pub fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

// ---- the recorded join --------------------------------------------------------------------------

/// The server-to-client frames of the recorded `join-uponu` session: JOIN_ROOM first, then the
/// state and the patches.
pub fn recorded_join_frames() -> Vec<Vec<u8>> {
    let text =
        std::fs::read_to_string(fixtures_dir().join("wire/join-uponu/frames.jsonl")).unwrap();
    text.lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|v| v["dir"] == "s2c")
        .map(|v| {
            base64::engine::general_purpose::STANDARD
                .decode(v["b64"].as_str().unwrap())
                .unwrap()
        })
        .collect()
}
