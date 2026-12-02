//! The helper process: locating `pixel-webhost`, spawning it, the local socket to it and its
//! lifetime (ARCHITECTURE.md A2). The host LISTENS on a randomly named local socket and then
//! spawns the helper, which connects; frames are `[u32 LE length][JSON]`.
//!
//! Nothing here blocks the caller: the accept happens inside [`WebhostHandle::poll`], messages
//! sent before the helper has connected are held and flushed in order (so `Launch` still reaches
//! it before `Open`), and a helper that exits before it ever connected is reported as an `Error`
//! then `Closed` (its exit status says whether the display or WebKitGTK was the problem).

use crate::ipc::{self, HelperMsg, HostMsg, ReadError};
use interprocess::local_socket::{
    Listener, ListenerNonblockingMode, ListenerOptions, Stream, prelude::*,
};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Environment variable that points at the helper binary (tests and portable installs).
pub const WEBHOST_ENV: &str = "PIXEL_WEBHOST";

/// A helper that has not connected after this long is killed.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// Why the helper cannot start (DEV-12, DEV-13).
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WebhostUnavailable {
    /// `pixel-webhost` not next to the executable (nor at `PIXEL_WEBHOST`).
    #[error("the web helper is not installed")]
    Missing,
    /// WebKitGTK missing at runtime (Linux).
    #[error("WebKitGTK is not installed")]
    NoWebKit,
    /// Spawn failed.
    #[error("could not start the web helper: {0}")]
    Spawn(String),
}

/// Helper kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhostKind {
    /// Arcade cabinet.
    Cabinet,
    /// iframe page.
    Iframe,
}

impl WebhostKind {
    /// The `--kind` argument and the `Open.kind` string.
    pub fn as_str(self) -> &'static str {
        match self {
            WebhostKind::Cabinet => "cabinet",
            WebhostKind::Iframe => "iframe",
        }
    }
}

/// What the host needs of a running helper. The real one is [`WebhostHandle`]; tests script a fake.
pub trait HelperLink: Send {
    /// Sends a message (held until the helper is connected).
    fn send(&mut self, msg: &HostMsg) -> std::io::Result<()>;
    /// Drains received messages. A helper that died without saying `Closed` yields one.
    fn poll(&mut self) -> Vec<HelperMsg>;
    /// Kills the helper and reaps it. Idempotent.
    fn kill(&mut self);
    /// Registers a callback the link calls (from any thread) whenever a message arrives, so an
    /// app that renders on demand can sleep until [`poll`](Self::poll) has something to return.
    fn set_waker(&mut self, _waker: Waker) {}
    /// The helper has not connected yet: [`poll`](Self::poll) is what accepts it, so the app must
    /// keep polling (a short interval) until this is false.
    fn connecting(&self) -> bool {
        false
    }
}

/// A wake-up callback (see [`HelperLink::set_waker`]).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Starts helpers. The real implementation spawns the process; tests substitute a fake.
pub trait Launcher: Send {
    /// Starts one helper.
    fn spawn(&mut self, kind: WebhostKind) -> Result<Box<dyn HelperLink>, WebhostUnavailable>;
}

/// [`Launcher`] over [`Webhost::spawn`].
#[derive(Debug, Default, Clone, Copy)]
pub struct ProcessLauncher;

impl Launcher for ProcessLauncher {
    fn spawn(&mut self, kind: WebhostKind) -> Result<Box<dyn HelperLink>, WebhostUnavailable> {
        Webhost::spawn(kind).map(|h| Box::new(h) as Box<dyn HelperLink>)
    }
}

/// The helper binary.
pub struct Webhost;

/// The helper's file name on this platform.
fn binary_name() -> &'static str {
    if cfg!(windows) {
        "pixel-webhost.exe"
    } else {
        "pixel-webhost"
    }
}

impl Webhost {
    /// Where the helper is: `PIXEL_WEBHOST` when set, else next to the running executable.
    pub fn locate() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os(WEBHOST_ENV).filter(|p| !p.is_empty()) {
            let p = PathBuf::from(p);
            return p.is_file().then_some(p);
        }
        let exe = std::env::current_exe().ok()?;
        let p = exe.parent()?.join(binary_name());
        p.is_file().then_some(p)
    }

    /// Spawns `pixel-webhost --socket <name> --kind <kind>` and returns at once.
    pub fn spawn(kind: WebhostKind) -> Result<WebhostHandle, WebhostUnavailable> {
        let bin = Webhost::locate().ok_or(WebhostUnavailable::Missing)?;
        Webhost::spawn_binary(&bin, kind, &[], &[])
    }

    /// [`Webhost::spawn`] for a binary at a known path, with extra arguments and environment
    /// (tests drive a scripted stand-in this way).
    pub fn spawn_binary(
        bin: &std::path::Path,
        kind: WebhostKind,
        extra_args: &[&str],
        envs: &[(&str, &str)],
    ) -> Result<WebhostHandle, WebhostUnavailable> {
        let mut rnd = [0u8; 8];
        getrandom::fill(&mut rnd).map_err(|e| WebhostUnavailable::Spawn(e.to_string()))?;
        let hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
        let (listener, name, dir) = listen(&hex)?;
        listener
            .set_nonblocking(ListenerNonblockingMode::Accept)
            .map_err(|e| WebhostUnavailable::Spawn(e.to_string()))?;
        let child = Command::new(bin)
            .args(["--socket", &name, "--kind", kind.as_str()])
            .args(extra_args)
            .envs(envs.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                if let Some(d) = &dir {
                    let _ = std::fs::remove_dir_all(d);
                }
                match e.kind() {
                    std::io::ErrorKind::NotFound => WebhostUnavailable::Missing,
                    _ => WebhostUnavailable::Spawn(e.to_string()),
                }
            })?;
        Ok(WebhostHandle {
            child: Some(child),
            dir,
            waker: Arc::default(),
            state: Conn::Waiting {
                listener,
                since: Instant::now(),
            },
            held: Vec::new(),
            ended: false,
        })
    }
}

/// Creates the listening socket. On Unix it is a file inside a fresh directory only this user can
/// enter (mode 0700), so no other local account can connect before the helper does or learn a
/// name worth connecting to; elsewhere it is a namespaced name with 64 random bits.
#[cfg(unix)]
fn listen(hex: &str) -> Result<(Listener, String, Option<PathBuf>), WebhostUnavailable> {
    use interprocess::local_socket::GenericFilePath;
    use std::os::unix::fs::DirBuilderExt;
    let spawn_err = |e: std::io::Error| WebhostUnavailable::Spawn(e.to_string());
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!("pw-{hex}"));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(spawn_err)?;
    let sock = dir.join("s");
    let name = sock.to_string_lossy().into_owned();
    let made = (|| {
        let fs_name = name.as_str().to_fs_name::<GenericFilePath>()?;
        ListenerOptions::new().name(fs_name).create_sync()
    })();
    match made {
        Ok(l) => Ok((l, name, Some(dir))),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(spawn_err(e))
        }
    }
}

#[cfg(not(unix))]
fn listen(hex: &str) -> Result<(Listener, String, Option<PathBuf>), WebhostUnavailable> {
    use interprocess::local_socket::{GenericNamespaced, ToNsName};
    let name = format!("pixel-webhost-{}-{hex}", std::process::id());
    let l = ListenerOptions::new()
        .name(
            name.clone()
                .to_ns_name::<GenericNamespaced>()
                .map_err(|e| WebhostUnavailable::Spawn(e.to_string()))?,
        )
        .create_sync()
        .map_err(|e| WebhostUnavailable::Spawn(e.to_string()))?;
    Ok((l, name, None))
}

enum Conn {
    Waiting {
        listener: Listener,
        since: Instant,
    },
    Up {
        tx: Sender<Vec<u8>>,
        dead: Arc<AtomicBool>,
        rx: Receiver<Reader>,
    },
    Done,
}

/// What the reader thread reports.
enum Reader {
    Msg(HelperMsg),
    Ended,
}

/// A running helper process.
pub struct WebhostHandle {
    child: Option<Child>,
    /// The private directory holding the socket (Unix); removed when the helper is reaped.
    dir: Option<PathBuf>,
    waker: Arc<Mutex<Option<Waker>>>,
    state: Conn,
    held: Vec<HostMsg>,
    ended: bool,
}

fn exit_message(code: Option<i32>) -> String {
    match code {
        // The dynamic loader could not find WebKitGTK: the process never ran.
        Some(127) | Some(126) | None => "WebKitGTK is not installed".to_owned(),
        Some(2) => "the web helper was started with bad arguments".to_owned(),
        Some(3) => "the web helper could not reach the app".to_owned(),
        Some(4) => "no display or web view is available for the web helper".to_owned(),
        Some(c) => format!("the web helper exited with status {c}"),
    }
}

impl WebhostHandle {
    /// Starts the writer thread: frames are queued by [`send`](Self::send) and written here, so a
    /// stalled helper (a full socket buffer under a 16 MiB frame) never blocks the caller.
    fn start_writer(stream: Arc<Stream>) -> (Sender<Vec<u8>>, Arc<AtomicBool>) {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let dead = Arc::new(AtomicBool::new(false));
        let flag = dead.clone();
        let spawned = std::thread::Builder::new()
            .name("webhost-writer".into())
            .spawn(move || {
                use std::io::Write as _;
                for frame in rx {
                    if (&*stream)
                        .write_all(&frame)
                        .and_then(|()| (&*stream).flush())
                        .is_err()
                    {
                        break;
                    }
                }
                flag.store(true, Ordering::Release);
            });
        if spawned.is_err() {
            dead.store(true, Ordering::Release);
        }
        (tx, dead)
    }

    fn start_reader(stream: Arc<Stream>, waker: Arc<Mutex<Option<Waker>>>) -> Receiver<Reader> {
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = move || {
            let w = waker.lock().ok().and_then(|g| g.clone());
            if let Some(w) = w {
                w();
            }
        };
        std::thread::Builder::new()
            .name("webhost-reader".into())
            .spawn(move || {
                loop {
                    match ipc::read_frame::<HelperMsg, _>(&mut &*stream) {
                        Ok(Ok(m)) => {
                            if tx.send(Reader::Msg(m)).is_err() {
                                return;
                            }
                            wake();
                        }
                        // A whole frame that is not a message: the stream is still in step.
                        Ok(Err(_)) => {}
                        Err(ReadError::Closed | ReadError::TooLong(_) | ReadError::Io(_)) => {
                            let _ = tx.send(Reader::Ended);
                            wake();
                            return;
                        }
                    }
                }
            })
            .ok();
        rx
    }

    fn queue(tx: &Sender<Vec<u8>>, dead: &AtomicBool, msg: &HostMsg) -> std::io::Result<()> {
        if dead.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "the helper is gone",
            ));
        }
        let frame = ipc::frame_bytes(msg)?;
        tx.send(frame)
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the helper is gone"))
    }

    /// Sends a message. Before the helper has connected it is held and sent in order on connect.
    pub fn send(&mut self, msg: &HostMsg) -> std::io::Result<()> {
        match &self.state {
            Conn::Waiting { .. } => {
                self.held.push(msg.clone());
                Ok(())
            }
            Conn::Up { tx, dead, .. } => Self::queue(tx, dead, msg),
            Conn::Done => Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "the helper is gone",
            )),
        }
    }

    /// Drains received messages (a dead helper yields `Closed`, preceded by an `Error` when it
    /// never connected at all).
    pub fn poll(&mut self) -> Vec<HelperMsg> {
        let mut out = Vec::new();
        if let Conn::Waiting { listener, since } = &self.state {
            match listener.accept() {
                Ok(stream) => {
                    let stream = Arc::new(stream);
                    let (tx, dead) = Self::start_writer(stream.clone());
                    for m in std::mem::take(&mut self.held) {
                        if Self::queue(&tx, &dead, &m).is_err() {
                            break;
                        }
                    }
                    let rx = Self::start_reader(stream, self.waker.clone());
                    self.state = Conn::Up { tx, dead, rx };
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    let exited = self
                        .child
                        .as_mut()
                        .and_then(|c| c.try_wait().ok())
                        .flatten();
                    if let Some(status) = exited {
                        self.finish(&mut out, Some(exit_message(status.code())));
                    } else if since.elapsed() > CONNECT_TIMEOUT {
                        self.finish(
                            &mut out,
                            Some("the web helper did not start in time".to_owned()),
                        );
                    }
                }
                Err(e) => self.finish(&mut out, Some(format!("the helper socket failed: {e}"))),
            }
        }
        let mut ended = false;
        if let Conn::Up { rx, .. } = &self.state {
            loop {
                match rx.try_recv() {
                    Ok(Reader::Msg(m)) => {
                        if m == HelperMsg::Closed {
                            self.ended = true;
                        }
                        out.push(m);
                    }
                    Ok(Reader::Ended) | Err(TryRecvError::Disconnected) => {
                        ended = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
        }
        if ended {
            self.finish(&mut out, None);
        }
        out
    }

    fn finish(&mut self, out: &mut Vec<HelperMsg>, error: Option<String>) {
        if self.ended {
            // `Closed` was already delivered: just reap.
            self.reap();
            return;
        }
        self.ended = true;
        if let Some(message) = error {
            out.push(HelperMsg::Error { message });
        }
        out.push(HelperMsg::Closed);
        self.reap();
    }

    fn reap(&mut self) {
        self.state = Conn::Done;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(d) = self.dir.take() {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// The private directory holding the helper's socket (Unix), while the helper is alive.
    pub fn socket_dir(&self) -> Option<&std::path::Path> {
        self.dir.as_deref()
    }

    /// Kills the helper (close, app exit) and reaps it.
    pub fn kill(mut self) {
        self.reap();
    }

    /// The helper's process id while it is alive.
    pub fn id(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Whether the helper process is still believed alive.
    pub fn is_alive(&self) -> bool {
        !matches!(self.state, Conn::Done)
    }
}

impl HelperLink for WebhostHandle {
    fn send(&mut self, msg: &HostMsg) -> std::io::Result<()> {
        WebhostHandle::send(self, msg)
    }
    fn poll(&mut self) -> Vec<HelperMsg> {
        WebhostHandle::poll(self)
    }
    fn kill(&mut self) {
        self.reap();
    }
    fn set_waker(&mut self, waker: Waker) {
        if let Ok(mut w) = self.waker.lock() {
            *w = Some(waker);
        }
    }
    fn connecting(&self) -> bool {
        matches!(self.state, Conn::Waiting { .. })
    }
}

impl Drop for WebhostHandle {
    fn drop(&mut self) {
        self.reap();
    }
}
