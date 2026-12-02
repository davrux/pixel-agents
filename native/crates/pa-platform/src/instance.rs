//! Single instance per user (SHELL-03).
//!
//! The lock is `std::fs::File::try_lock` on a file in the native data directory (amendment A9, no
//! fs4); the kernel releases it when the process dies, so a crash never leaves a stale lock. A
//! second launch finds the lock taken, connects to the first instance's local socket
//! (`interprocess`), sends one `reveal` line and exits. Nothing else is forwarded: the handler of
//! the Electron client ignores argv and cwd too (E1).
//!
//! The socket name derives from the lock file's path, so two users (or two test directories) never
//! collide. On Linux and Windows it lives in the abstract/pipe namespace, on macOS next to the
//! lock file. If the first instance cannot bind it (a squatter owns the name) it still holds the
//! lock and is `Primary`; only reveal forwarding is lost.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use interprocess::local_socket::traits::{ListenerExt as _, Stream as _};
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Name, NameType, Stream, ToFsName, ToNsName,
};
use sha1::{Digest, Sha1};

use crate::paths::AppPaths;
use crate::{PlatformError, Result};

/// The only message of the protocol.
const REVEAL: &str = "reveal";
/// The most a client may send before it is dropped (the protocol is one short line).
const MAX_LINE: u64 = 64;
/// Concurrent client handlers; the rest are dropped.
const MAX_CLIENTS: usize = 8;

/// Outcome of acquiring the single-instance lock.
pub enum SingleInstance {
    /// We are the first instance; keep the guard alive for the process lifetime.
    Primary(InstanceGuard),
    /// Another instance holds the lock; it was asked to reveal itself.
    Secondary,
}

impl std::fmt::Debug for SingleInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            SingleInstance::Primary(_) => "Primary",
            SingleInstance::Secondary => "Secondary",
        })
    }
}

/// Holds the lock file and the reveal socket.
pub struct InstanceGuard {
    _file: std::fs::File,
    reveal: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    name_source: Option<String>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl InstanceGuard {
    /// Whether a second launch asked us to reveal since the last call.
    pub fn take_reveal_request(&self) -> bool {
        self.reveal.swap(false, Ordering::AcqRel)
    }

    /// Whether the reveal socket is bound (forwarding works).
    pub fn forwarding(&self) -> bool {
        self.thread.is_some()
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let (Some(src), Some(t)) = (self.name_source.take(), self.thread.take()) {
            // Wake the blocking accept so the thread can see the flag.
            if let Ok(name) = socket_name(&src) {
                let _ = Stream::connect(name);
            }
            let _ = t.join();
        }
    }
}

fn short_hash(s: &str) -> String {
    let d = Sha1::digest(s.as_bytes());
    d[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// The socket name for a lock-file path. `src` is the lock path as text.
fn socket_name(src: &str) -> std::io::Result<Name<'static>> {
    let id = format!("{}.{}", crate::identity::APP_ID, short_hash(src));
    if GenericNamespaced::is_supported() {
        return id.to_ns_name::<GenericNamespaced>();
    }
    // macOS: a file socket. The path limit (104) is respected by falling back to the temp dir.
    let beside = std::path::PathBuf::from(format!("{src}.sock"));
    let path = if beside.as_os_str().len() < 100 {
        beside
    } else {
        std::env::temp_dir().join(format!("{id}.sock"))
    };
    path.to_fs_name::<GenericFilePath>()
}

fn serve(
    listener: interprocess::local_socket::Listener,
    reveal: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let busy = Arc::new(AtomicUsize::new(0));
    for conn in listener.incoming() {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let Ok(conn) = conn else { continue };
        // One short line from one client at a time; a stalled client must not hold the loop
        // forever, but interprocess sockets have no portable read timeout, so a client that
        // connects and sends nothing is handled on its own short-lived thread.
        if busy.fetch_add(1, Ordering::AcqRel) >= MAX_CLIENTS {
            busy.fetch_sub(1, Ordering::AcqRel);
            continue; // dropped: nobody legitimate needs more than a few at once
        }
        let (reveal, busy) = (reveal.clone(), busy.clone());
        std::thread::spawn(move || {
            let mut line = String::new();
            let mut r = BufReader::new(std::io::Read::take(conn, MAX_LINE));
            if r.read_line(&mut line).is_ok() && line.trim_end() == REVEAL {
                reveal.store(true, Ordering::Release);
            }
            busy.fetch_sub(1, Ordering::AcqRel);
        });
    }
}

fn forward_reveal(src: &str) -> bool {
    let Ok(name) = socket_name(src) else {
        return false;
    };
    // The first instance may have taken the lock but not bound the socket yet.
    for _ in 0..40 {
        if let Ok(mut s) = Stream::connect(name.clone()) {
            return s.write_all(format!("{REVEAL}\n").as_bytes()).is_ok() && s.flush().is_ok();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn lock_path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl SingleInstance {
    /// `std::fs::File::try_lock` on the lock file, plus the interprocess socket (A9). Creates the
    /// directory of the lock file when it is missing.
    pub fn acquire(paths: &AppPaths) -> Result<SingleInstance> {
        if let Some(parent) = paths.lock_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&paths.lock_file)?;
        let src = lock_path_text(&paths.lock_file);
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                forward_reveal(&src);
                return Ok(SingleInstance::Secondary);
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(PlatformError::Io(e)),
        }
        let reveal = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let mut opts = ListenerOptions::new();
        if let Ok(name) = socket_name(&src) {
            // We hold the lock, so a socket file at this name is stale by definition.
            opts = opts.name(name).try_overwrite(true);
        }
        let (thread, name_source) = match opts.create_sync() {
            Ok(listener) => {
                let (r, s) = (reveal.clone(), stop.clone());
                let t = std::thread::Builder::new()
                    .name("pa-instance".into())
                    .spawn(move || serve(listener, r, s))?;
                (Some(t), Some(src))
            }
            Err(_) => (None, None),
        };
        Ok(SingleInstance::Primary(InstanceGuard {
            _file: file,
            reveal,
            stop,
            name_source,
            thread,
        }))
    }
}
