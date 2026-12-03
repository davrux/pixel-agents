//! The desktop's way to run a web emulator: a loopback HTTP bridge plus a window to show it in.
//!
//! The emulators (js-dos, EmulatorJS) are web pages, and the desktop has no browser engine of its
//! own. So the client serves the cabinet's host page itself, on `127.0.0.1:<random port>` under a
//! per-session random token (`/s/<token>/`), and shows that URL in
//!
//! 1. `pixel-arcade-host` — a small wry/WebKit window (`crates/pa-ui-arcade/webhost`, its own
//!    workspace so WebKitGTK never enters this one's lock), found next to the client's executable
//!    or at `PIXEL_RS_ARCADE_HOST`; or, when that is absent or fails to start,
//! 2. the system browser.
//!
//! The page never sees a credential: the bridge proxies `content/…` to `/arcade/content/…` and the
//! engine files to `/jsdos/…` and `/emulatorjs/…` with the desktop bearer, and serves the engines
//! from a local directory instead when one has them (`PIXEL_RS_ARCADE_ENGINE_DIR`, the
//! `arcade-engine` directory next to the executable, the repository's `client/public` in a
//! checkout), chosen per engine: the hash-pinned EmulatorJS `scripts/rust-client.sh` fetches has
//! no js-dos beside it, and js-dos still comes from `client/public`. Only those three prefixes are proxied, only GET,
//! and only under a live token; anything else is a 404.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use pa_client_core::server_io::ServerAccess;
use serde_json::{Value, json};

const HOST_PAGE: &str = include_str!("../assets/host.html");
/// A request head larger than this is refused.
const MAX_HEAD: usize = 16 * 1024;
/// An event body: a base64 save of at most 4 MiB, plus slack.
const MAX_BODY: usize = 6 * 1024 * 1024;

#[derive(Default)]
struct Session {
    config: String,
    cmds: VecDeque<Value>,
    events: Vec<Value>,
}

#[derive(Default)]
struct Shared {
    sessions: HashMap<String, Session>,
}

/// The running bridge (one per process, started on first use).
pub struct Bridge {
    port: u16,
    shared: Arc<Mutex<Shared>>,
}

impl Bridge {
    pub fn start(access: ServerAccess) -> std::io::Result<Bridge> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let engines = Arc::new(Engines::find());
        let access = Arc::new(access);
        let sh = shared.clone();
        std::thread::Builder::new()
            .name("arcade-bridge".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let (sh, access, engines) = (sh.clone(), access.clone(), engines.clone());
                    let _ = std::thread::Builder::new()
                        .name("arcade-bridge-conn".into())
                        .spawn(move || serve(stream, &sh, &access, &engines));
                }
            })?;
        Ok(Bridge { port, shared })
    }

    /// Register a session; returns its token and the page URL.
    pub fn open(&self, config: &Value) -> (String, String) {
        let token = random_token();
        self.lock().sessions.insert(
            token.clone(),
            Session {
                config: config.to_string(),
                ..Session::default()
            },
        );
        let url = format!("http://127.0.0.1:{}/s/{token}/", self.port);
        (token, url)
    }

    /// Queue a command for the page (`{t:'close'}`, `{t:'focus'}`).
    pub fn command(&self, token: &str, cmd: Value) {
        if let Some(s) = self.lock().sessions.get_mut(token) {
            s.cmds.push_back(cmd);
        }
    }

    /// Everything the page reported since the last call.
    pub fn events(&self, token: &str) -> Vec<Value> {
        self.lock()
            .sessions
            .get_mut(token)
            .map(|s| std::mem::take(&mut s.events))
            .unwrap_or_default()
    }

    /// Forget a session: its page is told it is gone and every route stops answering.
    pub fn end(&self, token: &str) {
        self.lock().sessions.remove(token);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn random_token() -> String {
    let mut b = [0u8; 16];
    if getrandom::getrandom(&mut b).is_err() {
        // No entropy source at all is not something a desktop has; still never a fixed token.
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        b.copy_from_slice(&(t ^ ((std::process::id() as u128) << 64)).to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Where each engine's files live locally, if anywhere. A directory holds an engine when it has
/// `jsdos/js-dos.js` or `emulatorjs/data/loader.js` (the Phaser client's `client/public` layout);
/// each engine comes from the first directory that has it, whole, so one engine's files are never
/// mixed from two versions. A file a directory lacks is fetched from the server.
#[derive(Debug, Clone, Default, PartialEq)]
struct Engines {
    jsdos: Option<PathBuf>,
    emulatorjs: Option<PathBuf>,
}

/// Where a package puts `arcade-engine/`, relative to the executable's directory.
fn packaged_engine_dirs(exe_dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![exe_dir.join("arcade-engine")];
    if exe_dir.file_name().is_some_and(|n| n == "MacOS")
        && let Some(contents) = exe_dir.parent()
    {
        v.push(contents.join("Resources").join("arcade-engine"));
    }
    v
}

impl Engines {
    fn find() -> Engines {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(d) = std::env::var_os("PIXEL_RS_ARCADE_ENGINE_DIR") {
            candidates.push(PathBuf::from(d));
        }
        // Next to the executable: where a package puts the engine (the AppImage's usr/bin, the
        // Windows folder), and where nothing else would. A macOS bundle keeps data out of
        // Contents/MacOS (codesign treats everything there as code), so there it is
        // Contents/Resources/arcade-engine (scripts/rust-package.sh).
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            candidates.extend(packaged_engine_dirs(&exe_dir));
        }
        candidates.push(PathBuf::from("../client/public"));
        candidates.push(PathBuf::from("client/public"));
        Engines::among(&candidates)
    }

    fn among(candidates: &[PathBuf]) -> Engines {
        let first = |marker: &str| {
            candidates
                .iter()
                .find(|d| d.join(marker).is_file())
                .and_then(|d| d.canonicalize().ok())
        };
        Engines {
            jsdos: first("jsdos/js-dos.js"),
            emulatorjs: first("emulatorjs/data/loader.js"),
        }
    }

    /// The local file for a request under `jsdos/` or `emulatorjs/`, if that engine is local.
    fn local(&self, rest: &str) -> Option<PathBuf> {
        let dir = if rest.starts_with("jsdos/") {
            self.jsdos.as_ref()
        } else if rest.starts_with("emulatorjs/") {
            self.emulatorjs.as_ref()
        } else {
            None
        }?;
        Some(dir.join(rest.split('?').next().unwrap_or(rest)))
    }
}

struct Request {
    method: String,
    path: String,
    range: Option<String>,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut head = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = reader
            .by_ref()
            .take(MAX_HEAD as u64)
            .read_until(b'\n', &mut line)
            .ok()?;
        if n == 0 {
            return None;
        }
        head.extend_from_slice(&line);
        if head.len() > MAX_HEAD {
            return None;
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.lines();
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_owned();
    let path = first.next()?.to_owned();
    let mut len = 0usize;
    let mut range = None;
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.parse().ok()?,
            "range" => range = Some(v.to_owned()),
            _ => {}
        }
    }
    if len > MAX_BODY {
        return None;
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        range,
        body,
    })
}

fn respond(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn not_found(stream: &mut TcpStream) {
    respond(stream, "404 Not Found", "text/plain", b"not found");
}

/// A relative path under one of the proxied prefixes: no `..`, no backslash, no empty segment.
pub fn safe_rest(rest: &str) -> bool {
    let path = rest.split('?').next().unwrap_or("");
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains("%2e%2e")
        && !path.contains("%2E%2E")
        && path.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn serve(mut stream: TcpStream, shared: &Mutex<Shared>, access: &ServerAccess, engines: &Engines) {
    let Some(req) = read_request(&mut stream) else { return };
    let Some(after) = req.path.strip_prefix("/s/") else {
        return not_found(&mut stream);
    };
    let (token, rest) = after.split_once('/').unwrap_or((after, ""));
    let lock = || shared.lock().unwrap_or_else(|e| e.into_inner());
    let known = lock().sessions.contains_key(token);
    if rest == "cmd" && req.method == "GET" {
        // A page whose session ended is told so, and stops polling.
        let cmd = if known {
            lock()
                .sessions
                .get_mut(token)
                .and_then(|s| s.cmds.pop_front())
                .unwrap_or_else(|| json!({}))
        } else {
            json!({ "t": "gone" })
        };
        return respond(&mut stream, "200 OK", "application/json", cmd.to_string().as_bytes());
    }
    if !known {
        return not_found(&mut stream);
    }
    match (req.method.as_str(), rest) {
        ("GET", "" | "index.html") => respond(&mut stream, "200 OK", "text/html; charset=utf-8", HOST_PAGE.as_bytes()),
        ("GET", "config") => {
            let cfg = lock().sessions.get(token).map(|s| s.config.clone()).unwrap_or_default();
            respond(&mut stream, "200 OK", "application/json", cfg.as_bytes());
        }
        ("POST", "event") => {
            if let Ok(v) = serde_json::from_slice::<Value>(&req.body)
                && v.is_object()
                && let Some(s) = lock().sessions.get_mut(token)
            {
                s.events.push(v);
            }
            respond(&mut stream, "204 No Content", "text/plain", b"");
        }
        ("GET", r) => {
            if let Some(file) = r.strip_prefix("content/").filter(|f| safe_rest(f)) {
                proxy(
                    &mut stream,
                    access,
                    &format!("/arcade/content/{file}"),
                    req.range.as_deref(),
                );
            } else if (r.starts_with("jsdos/") || r.starts_with("emulatorjs/")) && safe_rest(r) {
                match engines.local(r).filter(|p| p.is_file()) {
                    Some(p) => match std::fs::read(&p) {
                        Ok(bytes) => respond(&mut stream, "200 OK", mime(&p), &bytes),
                        Err(_) => not_found(&mut stream),
                    },
                    None => proxy(&mut stream, access, &format!("/{r}"), req.range.as_deref()),
                }
            } else {
                not_found(&mut stream);
            }
        }
        _ => not_found(&mut stream),
    }
}

fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "js" | "mjs" => "text/javascript",
        "wasm" => "application/wasm",
        "css" => "text/css",
        "html" => "text/html; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

/// GET `path` on the server with the bearer and stream the answer through.
fn proxy(stream: &mut TcpStream, access: &ServerAccess, path: &str, range: Option<&str>) {
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut req = agent.get(&format!("{}{}", access.base, path)).header("Accept", "*/*");
    if let Some(b) = &access.bearer {
        req = req.header("Authorization", &format!("Bearer {b}"));
    }
    if let Some(r) = range {
        req = req.header("Range", r);
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(_) => return respond(stream, "502 Bad Gateway", "text/plain", b"server unreachable"),
    };
    let status = resp.status();
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        status.as_u16(),
        status.canonical_reason().unwrap_or("")
    );
    for name in ["content-type", "content-length", "content-range", "accept-ranges"] {
        if let Some(v) = resp.headers().get(name).and_then(|v| v.to_str().ok()) {
            head.push_str(&format!("{name}: {v}\r\n"));
        }
    }
    head.push_str("\r\n");
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let mut body = resp.into_body().into_reader();
    let _ = std::io::copy(&mut body, stream);
}

/// Where the page is shown.
pub enum Viewer {
    /// The `pixel-arcade-host` window: it says `close-requested` on stdout when its window is
    /// closed, and takes `quit` / `fullscreen` / `focus` lines on stdin.
    Helper {
        child: Child,
        stdin: Option<ChildStdin>,
        lines: Mutex<Receiver<String>>,
    },
    /// The system browser (or nothing could be opened at all).
    Browser,
}

/// The helper binary, if one is installed.
pub fn helper_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PIXEL_RS_ARCADE_HOST") {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let name = if cfg!(windows) {
        "pixel-arcade-host.exe"
    } else {
        "pixel-arcade-host"
    };
    let p = exe.parent()?.join(name);
    p.is_file().then_some(p)
}

impl Viewer {
    /// Start the helper on `url`; `None` when there is no helper or it cannot start.
    pub fn helper(url: &str, title: &str) -> Option<Viewer> {
        let path = helper_path()?;
        let mut child = Command::new(path)
            .arg("--url")
            .arg(url)
            .arg("--title")
            .arg(title)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take()?;
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new()
            .name("arcade-host-out".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        Some(Viewer::Helper {
            child,
            stdin,
            lines: Mutex::new(rx),
        })
    }

    /// Send a line to the helper (ignored for the browser).
    pub fn send(&mut self, line: &str) {
        if let Viewer::Helper { stdin: Some(s), .. } = self {
            let _ = writeln!(s, "{line}");
            let _ = s.flush();
        }
    }

    /// What the helper said since last asked, and whether it has exited.
    pub fn poll(&mut self) -> (Vec<String>, bool) {
        match self {
            Viewer::Helper { child, lines, .. } => {
                let said: Vec<String> = lines.get_mut().map(|l| l.try_iter().collect()).unwrap_or_default();
                let exited = matches!(child.try_wait(), Ok(Some(_)) | Err(_));
                (said, exited)
            }
            Viewer::Browser => (Vec::new(), false),
        }
    }

    /// End it: the helper is asked to quit, then killed and reaped if it does not.
    pub fn shut(self) {
        if let Viewer::Helper { mut child, stdin, .. } = self {
            if let Some(mut s) = stdin {
                let _ = writeln!(s, "quit");
            }
            let _ = std::thread::Builder::new()
                .name("arcade-host-reap".into())
                .spawn(move || {
                    for _ in 0..30 {
                        if let Ok(Some(_)) = child.try_wait() {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_keeps_the_engine_beside_the_binary_or_in_the_bundles_resources() {
        assert_eq!(
            packaged_engine_dirs(Path::new("/opt/pa/usr/bin")),
            vec![PathBuf::from("/opt/pa/usr/bin/arcade-engine")]
        );
        assert_eq!(
            packaged_engine_dirs(Path::new("/Applications/Pixel Agents.app/Contents/MacOS")),
            vec![
                PathBuf::from("/Applications/Pixel Agents.app/Contents/MacOS/arcade-engine"),
                PathBuf::from("/Applications/Pixel Agents.app/Contents/Resources/arcade-engine"),
            ]
        );
    }

    /// Each engine from the first directory that has it: a pinned EmulatorJS beside the binary
    /// and js-dos from the checkout's `client/public`.
    #[test]
    fn each_engine_comes_from_the_first_directory_that_has_it() {
        let root = std::env::temp_dir().join(format!("pa-arcade-engines-{}", std::process::id()));
        let (pinned, public) = (root.join("pinned"), root.join("public"));
        for (dir, file) in [
            (&pinned, "emulatorjs/data/loader.js"),
            (&public, "emulatorjs/data/loader.js"),
            (&public, "jsdos/js-dos.js"),
        ] {
            let f = dir.join(file);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, b"x").unwrap();
        }
        let e = Engines::among(&[root.join("missing"), pinned.clone(), public.clone()]);
        assert_eq!(e.emulatorjs, pinned.canonicalize().ok());
        assert_eq!(e.jsdos, public.canonicalize().ok());
        assert_eq!(
            e.local("emulatorjs/data/loader.js?v=1"),
            Some(pinned.canonicalize().unwrap().join("emulatorjs/data/loader.js"))
        );
        assert!(e.local("content/x").is_none());
        assert_eq!(Engines::among(&[root.join("missing")]), Engines::default());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rest_paths_are_confined() {
        assert!(safe_rest("doom.jsdos?v=abc"));
        assert!(safe_rest("jsdos/emulators/wdosbox.wasm"));
        assert!(!safe_rest("../secret"));
        assert!(!safe_rest("a/../../b"));
        assert!(!safe_rest("a//b"));
        assert!(!safe_rest("a\\b"));
        assert!(!safe_rest("%2e%2e/x"));
        assert!(!safe_rest(""));
    }

    #[test]
    fn bridge_serves_only_live_tokens() {
        let bridge = Bridge::start(ServerAccess {
            base: "http://127.0.0.1:9".into(),
            bearer: None,
        })
        .unwrap();
        let (token, url) = bridge.open(&json!({ "hello": 1 }));
        let get = |path: &str| -> String {
            let mut s = TcpStream::connect(("127.0.0.1", bridge.port)).unwrap();
            write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        assert!(url.ends_with(&format!("/s/{token}/")));
        assert!(get(&format!("/s/{token}/config")).ends_with("{\"hello\":1}"));
        assert!(get(&format!("/s/{token}/")).contains("PA_MODE"));
        assert!(get("/s/nope/config").starts_with("HTTP/1.1 404"));
        assert!(get(&format!("/s/{token}/content/../x")).starts_with("HTTP/1.1 404"));
        bridge.command(&token, json!({ "t": "close" }));
        assert!(get(&format!("/s/{token}/cmd")).ends_with("{\"t\":\"close\"}"));
        assert!(get(&format!("/s/{token}/cmd")).ends_with("{}"));
        let mut s = TcpStream::connect(("127.0.0.1", bridge.port)).unwrap();
        let body = "{\"t\":\"running\"}";
        write!(
            s,
            "POST /s/{token}/event HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert_eq!(bridge.events(&token), vec![json!({ "t": "running" })]);
        bridge.end(&token);
        assert!(get(&format!("/s/{token}/cmd")).ends_with("{\"t\":\"gone\"}"));
        assert!(get(&format!("/s/{token}/config")).starts_with("HTTP/1.1 404"));
    }
}
