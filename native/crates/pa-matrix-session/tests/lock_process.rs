//! MATRIX-18 across PROCESSES: a second process that opens the same store is refused with the
//! locked-out line while the first runs, and may start once the first has shut down (MATRIX-07).
//!
//! The test binary runs itself: `matrix_18_child` does nothing unless `PA_MXS_CHILD` names a data
//! directory, in which case it plays "another window of the app" over that directory and a
//! file-backed secret store, and reports on stdout.
#![allow(missing_docs)]

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::time::Duration;

use common::*;
use matrix_sdk::ruma::{device_id, user_id};
use matrix_sdk::test_utils::mocks::{LoginResponseTemplate200, MatrixMockServer};
use pa_matrix_session::{
    BootRefusal, ConnStatus, LoginRequest, MatrixSession, SessionServices, SessionSignal,
    StorePaths,
};

fn services(secrets: &std::path::Path) -> SessionServices {
    let a = Arc::new(AtomicU32::new(0));
    SessionServices {
        secrets: Arc::new(FileSecrets(secrets.to_path_buf())),
        notifier: Arc::new(RecNotifier::default()),
        attention: Arc::new(move || {
            a.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }),
    }
}

/// The other process. Prints `LOCKED_OUT` or `STARTED` (or `OTHER <signal>`).
#[tokio::test(flavor = "multi_thread")]
async fn matrix_18_child() {
    let Ok(base) = std::env::var("PA_MXS_CHILD") else {
        return;
    };
    let base = std::path::PathBuf::from(base);
    let paths = StorePaths {
        dir: base.join("matrix"),
    };
    let (h, mut rx) =
        MatrixSession::start("pa-alice", paths, &http(), services(&base.join("secrets")));
    h.set_backoff_for_tests(Some(Duration::from_millis(30)));
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(SessionSignal::Refused(BootRefusal::LockedOut))) => {
                println!("RESULT LOCKED_OUT {}", BootRefusal::LockedOut.message());
                break;
            }
            Ok(Some(SessionSignal::Ready { .. })) => {
                println!("RESULT STARTED");
                break;
            }
            Ok(Some(s)) => seen.push(format!("{s:?}")),
            _ => {
                println!("RESULT TIMEOUT {seen:?}");
                break;
            }
        }
    }
    h.shutdown().await;
}

async fn child(base: &std::path::Path) -> String {
    let out = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "matrix_18_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("PA_MXS_CHILD", base)
        .output()
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    text.lines()
        .find_map(|l| l.split_once("RESULT ").map(|(_, r)| r.to_owned()))
        .unwrap_or_else(|| {
            panic!(
                "the child printed no result: {text}\n{}",
                String::from_utf8_lossy(&out.stderr)
            )
        })
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_18_a_second_process_on_the_same_store_is_locked_out() {
    if std::env::var("PA_MXS_CHILD").is_ok() {
        return;
    }
    let base = std::env::temp_dir().join(format!("pa-mxs-proc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();

    let server = MatrixMockServer::new().await;
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .ok_with(LoginResponseTemplate200::new(
            "tok",
            device_id!("DEVP"),
            user_id!("@alice:localhost"),
        ))
        .mount()
        .await;
    server.mock_versions().ok().mount().await;
    server.mock_sync().ok(|_| {}).mount().await;
    let (h, mut rx) = MatrixSession::start(
        "pa-alice",
        StorePaths {
            dir: base.join("matrix"),
        },
        &http(),
        services(&base.join("secrets")),
    );
    h.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    h.login(LoginRequest {
        homeserver: server.uri(),
        user: "alice".into(),
        password: "pw".into(),
    })
    .await
    .unwrap();
    until(&mut rx, "Connected", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;

    let result = child(&base).await;
    assert!(
        result.starts_with("LOCKED_OUT Matrix is already open in another window of this app."),
        "another process must be refused while this one holds the store: {result}"
    );

    // MATRIX-07: shut down releases the lock; a crash would too (the kernel drops it).
    h.shutdown().await;
    let result = child(&base).await;
    assert_eq!(
        result, "STARTED",
        "after teardown the other process may use the store"
    );
    let _ = std::fs::remove_dir_all(&base);
}
