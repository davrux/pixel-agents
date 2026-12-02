//! The real process path: a stand-in helper binary (`pa-arcade-fake-webhost`) speaks the helper's
//! half of the protocol over a real local socket, so spawning, the held-until-connected queue,
//! the frame codec, a helper that dies and one that never connects are all exercised for real.

mod common;

use common::*;
use pa_arcade::ipc::{HelperMsg, HostMsg};
use pa_arcade::{
    Arcade, ContentResult, HelperLink, Intent, Launcher, Webhost, WebhostHandle, WebhostKind,
    WebhostUnavailable,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const FAKE: &str = env!("CARGO_BIN_EXE_pa-arcade-fake-webhost");

fn log_file(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("pa-arcade-{}-{tag}.log", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

fn spawn(kind: WebhostKind, mode: &str, log: &std::path::Path) -> WebhostHandle {
    Webhost::spawn_binary(
        std::path::Path::new(FAKE),
        kind,
        &[],
        &[
            ("FAKE_WEBHOST_MODE", mode),
            ("FAKE_WEBHOST_LOG", log.to_str().unwrap()),
        ],
    )
    .expect("spawn the stand-in")
}

fn until(h: &mut WebhostHandle, mut done: impl FnMut(&[HelperMsg]) -> bool) -> Vec<HelperMsg> {
    let end = Instant::now() + Duration::from_secs(20);
    let mut all = Vec::new();
    while Instant::now() < end {
        all.extend(h.poll());
        if done(&all) {
            return all;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out; saw {all:?}");
}

fn logged(log: &PathBuf) -> Vec<serde_json::Value> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

#[cfg(target_os = "linux")]
fn alive(pid: u32) -> bool {
    // A reaped child has no /proc entry; a zombie would still have one.
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|s| !s.contains(") Z"))
        .unwrap_or(false)
}

#[test]
fn open_content_status_snapshot_and_close_cross_a_real_socket() {
    let log = log_file("flow");
    let mut h = spawn(WebhostKind::Cabinet, "normal", &log);
    let pid = h.id().unwrap();
    // Sent before the helper has connected: held, then flushed in order (Launch before Open).
    h.send(&HostMsg::Launch {
        launch: serde_json::json!({"host": true}),
    })
    .unwrap();
    h.send(&HostMsg::Open {
        kind: "cabinet".into(),
        target: r#"{"id":"keen","file":"keen.jsdos"}"#.into(),
        title: "Keen".into(),
    })
    .unwrap();
    let seen = until(&mut h, |m| {
        m.contains(&HelperMsg::ContentRequest {
            id: 2,
            path: "saves/keen".into(),
        })
    });
    assert_eq!(
        seen[0],
        HelperMsg::Status {
            text: "… loading".into()
        }
    );
    assert!(seen.contains(&HelperMsg::ContentRequest {
        id: 1,
        path: "games/keen.jsdos".into()
    }));
    for id in [1, 2] {
        h.send(&HostMsg::Content {
            id,
            path: "p".into(),
            status: 200,
            body_b64: String::new(),
            more: false,
        })
        .unwrap();
    }
    until(&mut h, |m| {
        m.contains(&HelperMsg::Status {
            text: "● running".into(),
        })
    });
    h.send(&HostMsg::SaveSnapshotRequest { id: 3 }).unwrap();
    until(&mut h, |m| {
        m.iter()
            .any(|x| matches!(x, HelperMsg::SaveSnapshot { id: 3, .. }))
    });
    h.send(&HostMsg::Close).unwrap();
    let seen = until(&mut h, |m| m.contains(&HelperMsg::Closed));
    assert!(
        seen.iter()
            .any(|x| matches!(x, HelperMsg::SaveSnapshot { id: 0, .. })),
        "the closing snapshot precedes Closed"
    );
    assert_eq!(seen.last(), Some(&HelperMsg::Closed));
    // One Closed, then nothing; the process is reaped.
    std::thread::sleep(Duration::from_millis(100));
    assert!(h.poll().is_empty());
    assert!(!h.is_alive());
    #[cfg(target_os = "linux")]
    assert!(!alive(pid));
    // What the helper received, in order.
    let types: Vec<String> = logged(&log)
        .iter()
        .filter_map(|v| v["type"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        types,
        [
            "launch",
            "open",
            "content",
            "content",
            "saveSnapshotRequest",
            "close"
        ]
    );
}

#[test]
fn a_helper_that_dies_without_a_word_is_reported_closed_and_reaped() {
    let log = log_file("die");
    let mut h = spawn(WebhostKind::Cabinet, "die", &log);
    let pid = h.id().unwrap();
    h.send(&HostMsg::Open {
        kind: "cabinet".into(),
        target: "{}".into(),
        title: "t".into(),
    })
    .unwrap();
    let seen = until(&mut h, |m| m.contains(&HelperMsg::Closed));
    assert_eq!(
        seen,
        vec![HelperMsg::Closed],
        "it connected, so there is no startup error"
    );
    assert!(!h.is_alive());
    #[cfg(target_os = "linux")]
    assert!(!alive(pid));
    assert!(
        h.send(&HostMsg::Close).is_err(),
        "a dead helper takes no more messages"
    );
}

#[test]
fn a_helper_that_cannot_open_a_display_says_why_before_closed() {
    let log = log_file("exit4");
    let mut h = spawn(WebhostKind::Cabinet, "exit4", &log);
    let seen = until(&mut h, |m| m.contains(&HelperMsg::Closed));
    assert_eq!(seen.len(), 2);
    assert!(
        matches!(&seen[0], HelperMsg::Error { message } if message.contains("no display")),
        "{seen:?}"
    );
}

#[test]
fn killing_a_stalled_helper_removes_the_process() {
    let log = log_file("stall");
    let mut h = spawn(WebhostKind::Cabinet, "stall", &log);
    let pid = h.id().unwrap();
    h.send(&HostMsg::Open {
        kind: "cabinet".into(),
        target: r#"{"id":"k","file":"k"}"#.into(),
        title: "t".into(),
    })
    .unwrap();
    until(&mut h, |m| {
        m.iter()
            .any(|x| matches!(x, HelperMsg::ContentRequest { .. }))
    });
    h.send(&HostMsg::Close).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(h.poll().is_empty(), "it ignores Close");
    h.kill();
    #[cfg(target_os = "linux")]
    assert!(!alive(pid));
}

#[test]
fn a_missing_binary_is_reported_as_such() {
    assert_eq!(
        Webhost::spawn_binary(
            std::path::Path::new("/nonexistent/pixel-webhost"),
            WebhostKind::Cabinet,
            &[],
            &[]
        )
        .err(),
        Some(WebhostUnavailable::Missing)
    );
    if std::env::var_os(pa_arcade::WEBHOST_ENV).is_none() {
        assert_eq!(
            Webhost::spawn(WebhostKind::Cabinet).err(),
            Some(WebhostUnavailable::Missing)
        );
    }
}

struct ProcLauncher {
    log: PathBuf,
    mode: &'static str,
}

impl Launcher for ProcLauncher {
    fn spawn(&mut self, kind: WebhostKind) -> Result<Box<dyn HelperLink>, WebhostUnavailable> {
        Webhost::spawn_binary(
            std::path::Path::new(FAKE),
            kind,
            &[],
            &[
                ("FAKE_WEBHOST_MODE", self.mode),
                ("FAKE_WEBHOST_LOG", self.log.to_str().unwrap()),
            ],
        )
        .map(|h| Box::new(h) as Box<dyn HelperLink>)
    }
}

#[test]
fn the_arcade_drives_a_real_helper_from_pick_to_closed() {
    let log = log_file("arcade");
    let mut a = Arcade::with_launcher(Box::new(ProcLauncher {
        log: log.clone(),
        mode: "normal",
    }));
    a.set_zone("uponu");
    let _ = open_picker(&mut a, 3, 4, vec![game("keen", false)], None);
    let mut h = app(a);
    click(&mut h, "Title keen");
    take(&mut h);
    let start = Instant::now();
    let mut intents = Vec::new();
    let mut fetched = false;
    let mut get_sent = false;
    // Drive: answer the game download and the save load as pa-app would.
    while start.elapsed() < Duration::from_secs(20) {
        let out = h.state_mut().a.poll(start.elapsed().as_secs_f64() * 1000.0);
        for i in &out {
            match i {
                Intent::FetchContent { id, path } => {
                    assert_eq!(path, "/arcade/content/keen.jsdos");
                    h.state_mut()
                        .a
                        .on_content(*id, ContentResult::ok(b"PK\x03\x04".to_vec()));
                    fetched = true;
                }
                Intent::Send(pa_wire::ClientMsg::ArcadeSaveGet(g)) => {
                    assert_eq!(g, "keen");
                    h.state_mut()
                        .a
                        .on_server_msg(&pa_wire::ServerMsg::ArcadeSaveData {
                            game: "keen".into(),
                            data: None,
                        });
                    get_sent = true;
                }
                _ => {}
            }
        }
        intents.extend(out);
        if h.state().a.cabinet_status() == Some("● running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        fetched && get_sent,
        "the helper asked for the file and for the save"
    );
    assert_eq!(h.state().a.cabinet_status(), Some("● running"));
    // Leave from the host: Close, the closing snapshot becomes a put, Closed reaps it.
    h.state_mut().a.close_all();
    let mut puts = 0;
    let mut kb_back = false;
    while start.elapsed() < Duration::from_secs(20) && h.state().a.helper_count() > 0 {
        for i in h.state_mut().a.poll(start.elapsed().as_secs_f64() * 1000.0) {
            match i {
                Intent::Send(pa_wire::ClientMsg::ArcadeSavePut { game, data }) => {
                    assert_eq!(game, "keen");
                    assert_eq!(data, b"PK\x03\x04");
                    puts += 1;
                }
                Intent::WorldKeyboard(true) => kb_back = true,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(puts, 1);
    assert_eq!(h.state().a.helper_count(), 0);
    let _ = kb_back;
    assert!(!h.state().a.keyboard_blocked());
}

#[test]
fn a_helper_that_cannot_start_shows_the_cannot_start_notice() {
    let log = log_file("nodisplay");
    let mut a = Arcade::with_launcher(Box::new(ProcLauncher { log, mode: "exit4" }));
    let _ = open_picker(&mut a, 3, 4, vec![game("keen", false)], None);
    let mut h = app(a);
    click(&mut h, "Title keen");
    let start = Instant::now();
    while !has(&h, "Could not start the game.") && start.elapsed() < Duration::from_secs(20) {
        h.state_mut().a.poll(start.elapsed().as_secs_f64() * 1000.0);
        h.run();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(has(&h, "Could not start the game."));
    assert!(has(
        &h,
        "no display or web view is available for the web helper"
    ));
    assert!(
        h.state().a.keyboard_blocked(),
        "held until the notice is closed"
    );
}

#[test]
fn the_socket_lives_in_a_private_directory_that_goes_with_the_helper() {
    let log = log_file("sockdir");
    let mut h = spawn(WebhostKind::Cabinet, "normal", &log);
    let dir = h.socket_dir().expect("a file socket on Unix").to_path_buf();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "only this user may enter the socket directory");
    }
    // The helper connects over the path (so the argument carries no guessable name).
    h.send(&HostMsg::Open {
        kind: "cabinet".into(),
        target: "keen".into(),
        title: "K".into(),
    })
    .unwrap();
    until(&mut h, |m| {
        m.iter().any(|x| matches!(x, HelperMsg::Status { .. }))
    });
    h.kill();
    assert!(!dir.exists(), "the directory is removed with the helper");
}

#[test]
fn a_helper_that_never_reads_does_not_block_the_sender() {
    let log = log_file("deaf");
    let mut h = spawn(WebhostKind::Cabinet, "deaf", &log);
    // Wait for the connect (poll accepts it).
    let end = Instant::now() + Duration::from_secs(10);
    while h.is_alive() && Instant::now() < end {
        h.poll();
        if !h.connecting() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let big = "A".repeat(10 * 1024 * 1024);
    let t = Instant::now();
    for _ in 0..8 {
        // 80 MiB into a socket nobody reads: far over any kernel buffer.
        h.send(&HostMsg::Content {
            id: 1,
            path: "p".into(),
            status: 200,
            body_b64: big.clone(),
            more: true,
        })
        .unwrap();
    }
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "send queues, it does not write on the caller: {:?}",
        t.elapsed()
    );
    h.kill();
}

#[test]
fn a_waker_fires_when_the_helper_speaks() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let log = log_file("waker");
    let mut h = spawn(WebhostKind::Cabinet, "normal", &log);
    let woke = std::sync::Arc::new(AtomicUsize::new(0));
    let w = woke.clone();
    h.set_waker(std::sync::Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    h.send(&HostMsg::Open {
        kind: "cabinet".into(),
        target: "keen".into(),
        title: "K".into(),
    })
    .unwrap();
    // Accept the helper, then stop polling: the waker must fire without further polls.
    let end = Instant::now() + Duration::from_secs(10);
    while h.connecting() && Instant::now() < end {
        h.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    let end = Instant::now() + Duration::from_secs(10);
    while woke.load(Ordering::SeqCst) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        woke.load(Ordering::SeqCst) > 0,
        "the reader thread woke the app"
    );
    h.kill();
}

#[test]
fn a_connecting_helper_asks_to_be_polled_soon_and_a_connected_one_does_not() {
    let log = log_file("deadline");
    let h = spawn(WebhostKind::Cabinet, "normal", &log);
    assert!(h.connecting());
    let mut h = h;
    let end = Instant::now() + Duration::from_secs(10);
    while h.connecting() && Instant::now() < end {
        h.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!h.connecting());
    h.kill();
}
