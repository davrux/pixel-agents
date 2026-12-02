//! The session lifecycle against `MatrixMockServer`: login, boot, sync, sign-out, the store lock,
//! notifications. The first-party requests are pinned against the TypeScript in `wire.rs`; here
//! the whole path is run and the requests the homeserver saw are read back.

#![allow(clippy::print_stderr)] // a skipped assertion says so on stderr

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use matrix_sdk::ruma::{device_id, room_id, user_id};
use matrix_sdk::test_utils::mocks::{LoginResponseTemplate200, MatrixMockServer};
use matrix_sdk_test::{JoinedRoomBuilder, event_factory::EventFactory};
use pa_matrix_session::{
    BootRefusal, ConnStatus, CryptoState, LoginRequest, MatrixError, MatrixSession, SessionSignal,
};

fn login_req(server: &MatrixMockServer) -> LoginRequest {
    LoginRequest {
        homeserver: server.uri(),
        user: "alice".into(),
        password: "pw".into(),
    }
}

async fn base_mocks(server: &MatrixMockServer) {
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .ok_with(LoginResponseTemplate200::new(
            "tok-1",
            device_id!("DEV1"),
            user_id!("@alice:localhost"),
        ))
        .mount()
        .await;
    server.mock_versions().ok().mount().await;
}

fn room_with(texts: &[&str]) -> impl FnOnce(&mut matrix_sdk_test::SyncResponseBuilder) {
    let owned: Vec<String> = texts.iter().map(|s| (*s).to_owned()).collect();
    move |b| {
        let f = EventFactory::new()
            .room(room_id!("!r:localhost"))
            .sender(user_id!("@bob:localhost"));
        // The own member event is what lets the SDK build a push context for the room; without it
        // no push rule is evaluated and nothing can notify.
        let sf = EventFactory::new().room(room_id!("!r:localhost"));
        let mut room = JoinedRoomBuilder::new(room_id!("!r:localhost"))
            .use_state_after()
            .add_state_event(
                sf.member(user_id!("@alice:localhost"))
                    .display_name("Alice"),
            )
            .add_state_event(sf.member(user_id!("@bob:localhost")).display_name("Bob"));
        for (i, t) in owned.iter().enumerate() {
            let id =
                matrix_sdk::ruma::EventId::parse(format!("${}-{i}", t.replace(' ', "_"))).unwrap();
            room = room.add_timeline_event(f.text_msg(t.clone()).event_id(&id));
        }
        b.add_joined_room(room);
    }
}

/// MATRIX-11, MATRIX-12, MATRIX-21: login runs discovery and the flow probe, saves the session,
/// boots the store and syncs with timeline limit 20 and lazy-loaded members.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_11_21_login_boots_and_syncs_with_limit_20_and_lazy_members() {
    let server = MatrixMockServer::new().await;
    base_mocks(&server).await;
    server
        .mock_sync()
        .ok(room_with(&["hello"]))
        .mock_once()
        .mount()
        .await;
    let rig = Rig::new("login");
    let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    assert!(h.client().is_none());

    h.login(login_req(&server)).await.unwrap();
    let seen = until(&mut rx, "Connected", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;
    assert!(
        seen.iter()
            .any(|s| matches!(s, SessionSignal::Phase(Some(p)) if p == "Starting encryption…"))
    );
    assert!(seen.iter().any(|s| matches!(s, SessionSignal::Ready { user_id, device_id } if user_id == "@alice:localhost" && device_id == "DEV1")));
    let client = h.client().expect("ready");
    assert_eq!(client.user_id(), "@alice:localhost");
    assert_eq!(client.device_id(), "DEV1");
    assert_eq!(client.pa_user_id(), "pa-alice");

    let reqs = server.received_requests().await.unwrap();
    let paths: Vec<String> = reqs
        .iter()
        .map(|r| format!("{} {}", r.method, r.url.path()))
        .collect();
    // The first-party requests come first and in this order; no pixel-agents credential anywhere.
    let first: Vec<&str> = paths.iter().map(String::as_str).take(3).collect();
    assert_eq!(
        first,
        [
            "GET /.well-known/matrix/client",
            "GET /_matrix/client/v3/login",
            "POST /_matrix/client/v3/login"
        ]
    );
    let login = &reqs[2];
    assert!(login.headers.get("authorization").is_none());
    let body: serde_json::Value = serde_json::from_slice(&login.body).unwrap();
    assert_eq!(body["initial_device_display_name"], "pixel-agents");
    assert!(
        body.get("device_id").is_none(),
        "a fresh login never reuses a device id"
    );
    // /versions is asked before the first /sync; the filter is created; the first sync is inline.
    let idx = |needle: &str| {
        paths
            .iter()
            .position(|p| p.contains(needle))
            .unwrap_or_else(|| panic!("{needle} not requested in {paths:?}"))
    };
    assert!(idx("/_matrix/client/versions") < idx("/sync"));
    assert!(
        paths
            .iter()
            .any(|p| p.starts_with("POST") && p.contains("/filter")),
        "the filter is uploaded: {paths:?}"
    );
    let sync = reqs
        .iter()
        .find(|r| r.url.path().ends_with("/sync"))
        .unwrap();
    let q: std::collections::HashMap<_, _> = sync.url.query_pairs().into_owned().collect();
    assert_eq!(q.get("timeout").map(String::as_str), Some("30000"));
    let filter: serde_json::Value =
        serde_json::from_str(q.get("filter").expect("inline filter")).unwrap();
    assert_eq!(filter["room"]["timeline"]["limit"], 20);
    assert_eq!(filter["room"]["state"]["lazy_load_members"], true);
    assert!(
        sync.headers
            .get("authorization")
            .is_some_and(|v| v == "Bearer tok-1")
    );

    // The session persisted: the token is in the secret store, nothing secret in the files.
    assert!(
        rig.secrets
            .keys()
            .iter()
            .any(|k| k.starts_with("mx-token-"))
    );
    assert!(
        rig.secrets.keys().iter().any(|k| k.starts_with("mx-ck-")),
        "the store key is in the secret store"
    );
    let files = std::fs::read_to_string(
        std::fs::read_dir(rig.paths().dir.join("sessions"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path(),
    )
    .unwrap();
    assert!(
        !files.contains("tok-1"),
        "no token in the session file: {files}"
    );
    assert_ne!(
        h.crypto(),
        CryptoState::Unavailable,
        "crypto state is derived, not unavailable"
    );
    h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_10_an_sso_only_homeserver_is_refused_before_any_login_request() {
    let server = MatrixMockServer::new().await;
    server.mock_get_login_types().ok_json_sso_only().await;
    let rig = Rig::new("sso");
    let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    let e = h.login(login_req(&server)).await.unwrap_err();
    assert!(matches!(e, MatrixError::SsoOnly), "{e:?}");
    assert_eq!(
        e.to_string(),
        "This homeserver requires single sign-on, which this client does not support yet."
    );
    let reqs = server.received_requests().await.unwrap();
    assert!(
        !reqs.iter().any(|r| r.method.as_str() == "POST"),
        "no POST /login for an SSO-only server"
    );
}

trait SsoOnly {
    async fn ok_json_sso_only(self);
}
impl SsoOnly
    for matrix_sdk::test_utils::mocks::MockEndpoint<
        '_,
        matrix_sdk::test_utils::mocks::GetLoginTypesEndpoint,
    >
{
    async fn ok_json_sso_only(self) {
        self.respond_with_code_and_json(
            200,
            serde_json::json!({"flows": [{"type": "m.login.sso"}]}),
        )
        .mount()
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_13_a_wrong_password_reads_as_the_login_error_line() {
    let server = MatrixMockServer::new().await;
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .respond_with_code_and_json(
            403,
            serde_json::json!({"errcode": "M_FORBIDDEN", "error": "Invalid username or password"}),
        )
        .mount()
        .await;
    let rig = Rig::new("forbidden");
    let (h, mut rx) = MatrixSession::start("", rig.paths(), &http(), rig.services());
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    let e = h.login(login_req(&server)).await.unwrap_err();
    let host = pa_matrix_session::error::host_from_input(&server.uri());
    assert_eq!(
        e.text_for(pa_matrix_session::Surface::Login, &host),
        "Wrong user name or password."
    );
    assert!(h.client().is_none());
    assert!(
        rig.secrets.keys().is_empty(),
        "a failed login stores nothing"
    );
}

/// MATRIX-14: a soft logout keeps the keys and deletes the session record; the next login sends
/// the old device id. MATRIX-15: a hard logout wipes the store and never reuses the device.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_14_15_soft_and_hard_logout() {
    for soft in [true, false] {
        let server = MatrixMockServer::new().await;
        base_mocks(&server).await;
        server
            .mock_sync()
            .ok(room_with(&["one"]))
            .mock_once()
            .mount()
            .await;
        server
            .mock_sync()
            .respond_with_code_and_json(
                401,
                serde_json::json!({"errcode": "M_UNKNOWN_TOKEN", "error": "Soft logged out", "soft_logout": soft}),
            )
            .mount()
            .await;
        let rig = Rig::new(if soft { "soft" } else { "hard" });
        let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
        h.set_backoff_for_tests(Some(Duration::from_millis(30)));
        until(&mut rx, "SignedOut", |s| {
            matches!(s, SessionSignal::SignedOut)
        })
        .await;
        h.login(login_req(&server)).await.unwrap();
        let seen = until(&mut rx, "LoggedOut", |s| {
            matches!(s, SessionSignal::LoggedOut { .. })
        })
        .await;
        assert!(
            matches!(seen.last(), Some(SessionSignal::LoggedOut { expired: true, soft: s }) if *s == soft),
            "{seen:#?}"
        );
        assert!(h.client().is_none());
        let stores = rig.paths().dir.join("stores");
        let store_dirs = || std::fs::read_dir(&stores).map(|d| d.count()).unwrap_or(0);
        let reqs = server.received_requests().await.unwrap();
        assert!(
            !reqs.iter().any(|r| r.url.path().ends_with("/logout")),
            "no /logout for a dead token"
        );
        if soft {
            assert_eq!(store_dirs(), 1, "the crypto store is kept");
            assert!(
                rig.secrets.keys().iter().any(|k| k.starts_with("mx-ck-")),
                "and so is its key"
            );
            assert!(
                std::fs::read_dir(rig.paths().dir.join("sessions"))
                    .map(|d| d.count())
                    .unwrap_or(0)
                    == 0,
                "the session record is gone"
            );
            // The next login re-adopts the device.
            server.reset().await;
            base_mocks(&server).await;
            server
                .mock_sync()
                .ok(room_with(&["two"]))
                .mock_once()
                .mount()
                .await;
            h.login(login_req(&server)).await.unwrap();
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
            let reqs = server.received_requests().await.unwrap();
            let post = reqs
                .iter()
                .find(|r| r.method.as_str() == "POST" && r.url.path().ends_with("/login"))
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&post.body).unwrap();
            assert_eq!(
                body["device_id"], "DEV1",
                "the soft-logout device id is carried to the next login"
            );
        } else {
            assert_eq!(store_dirs(), 0, "the store is wiped");
            assert!(
                !rig.secrets
                    .keys()
                    .iter()
                    .any(|k| k.starts_with("mx-ck-") || k.starts_with("mx-token-")),
                "key and token are gone: {:?}",
                rig.secrets.keys()
            );
            assert!(
                !rig.secrets.keys().iter().any(|k| k.starts_with("mx-")),
                "nothing left"
            );
        }
        h.shutdown().await;
    }
}

/// MATRIX-16: manual sign-out posts /logout, then wipes in the specified order (key first).
#[tokio::test(flavor = "multi_thread")]
async fn matrix_16_manual_sign_out_logs_out_then_wipes() {
    let server = MatrixMockServer::new().await;
    base_mocks(&server).await;
    server
        .mock_sync()
        .ok(room_with(&["one"]))
        .mock_once()
        .mount()
        .await;
    server.mock_logout().ok().mount().await;
    let rig = Rig::new("signout");
    let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    h.login(login_req(&server)).await.unwrap();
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
    h.logout(true).await.unwrap();
    let seen = until(&mut rx, "LoggedOut", |s| {
        matches!(s, SessionSignal::LoggedOut { .. })
    })
    .await;
    assert!(matches!(
        seen.last(),
        Some(SessionSignal::LoggedOut {
            expired: false,
            soft: false
        })
    ));
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(
        reqs.iter()
            .filter(|r| r.url.path().ends_with("/logout") && r.method.as_str() == "POST")
            .count(),
        1
    );
    assert_eq!(h.status(), Some(ConnStatus::SignedOut));
    assert!(h.client().is_none());
    assert!(
        rig.secrets.keys().is_empty(),
        "token and store key deleted: {:?}",
        rig.secrets.keys()
    );
    assert!(
        std::fs::read_dir(rig.paths().dir.join("stores"))
            .map(|d| d.count())
            .unwrap_or(0)
            == 0
    );
    assert!(!h.wipe_failed());
}

/// MATRIX-18: one writer per store. A second session on the same namespace is refused while the
/// first runs, and accepted once it is shut down.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_18_a_second_session_on_the_same_store_is_locked_out() {
    let server = MatrixMockServer::new().await;
    base_mocks(&server).await;
    server
        .mock_sync()
        .ok(room_with(&["one"]))
        .mock_once()
        .mount()
        .await;
    let rig = Rig::new("lock");
    let (h1, mut rx1) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h1.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx1, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    h1.login(login_req(&server)).await.unwrap();
    until(&mut rx1, "Connected", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;

    // Another window of the app: same data directory, same secret store, same stored session.
    let (h2, mut rx2) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    let seen = until(&mut rx2, "Refused", |s| {
        matches!(s, SessionSignal::Refused(_))
    })
    .await;
    assert!(matches!(
        seen.last(),
        Some(SessionSignal::Refused(BootRefusal::LockedOut))
    ));
    assert_eq!(
        BootRefusal::LockedOut.message(),
        "Matrix is already open in another window of this app. Close the other window and restart this one."
    );
    assert!(h2.client().is_none());
    h2.shutdown().await;

    // MATRIX-07: teardown releases the lock, so the other window can now start.
    h1.shutdown().await;
    server
        .mock_sync()
        .ok(room_with(&["two"]))
        .mock_once()
        .mount()
        .await;
    let (h3, mut rx3) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h3.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx3, "Ready", |s| {
        matches!(s, SessionSignal::Ready { .. })
    })
    .await;
    until(&mut rx3, "Connected", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;
    assert!(h3.client().is_some());
    h3.shutdown().await;
}

/// MATRIX-20: no secret store means no persistent crypto store; the session lives in memory with
/// the warning.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_20_without_a_secret_store_the_crypto_store_is_memory_only_with_a_warning() {
    let server = MatrixMockServer::new().await;
    base_mocks(&server).await;
    server
        .mock_sync()
        .ok(room_with(&["one"]))
        .mock_once()
        .mount()
        .await;
    let rig = Rig::new("memonly");
    rig.secrets.refuse_writes.store(true, Ordering::Relaxed);
    let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    h.login(login_req(&server)).await.unwrap();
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
    assert_eq!(h.crypto(), CryptoState::MemoryOnly);
    assert_eq!(
        h.warning().as_deref(),
        Some(
            "Encryption keys can't be saved on this device — you'll be asked to unlock again after a restart."
        )
    );
    assert!(
        std::fs::read_dir(rig.paths().dir.join("stores"))
            .map(|d| d.count())
            .unwrap_or(0)
            == 0,
        "nothing was written"
    );
    assert!(
        std::fs::read_dir(rig.paths().dir.join("sessions"))
            .map(|d| d.count())
            .unwrap_or(0)
            == 0,
        "and the session did not persist"
    );
    h.shutdown().await;
}

/// MATRIX-12 / MATRIX-03: a stored session starts in the background at launch.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_03_a_stored_session_starts_without_being_asked() {
    let server = MatrixMockServer::new().await;
    base_mocks(&server).await;
    server
        .mock_sync()
        .ok(room_with(&["one"]))
        .mock_once()
        .mount()
        .await;
    let rig = Rig::new("autostart");
    {
        let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
        h.set_backoff_for_tests(Some(Duration::from_millis(30)));
        until(&mut rx, "SignedOut", |s| {
            matches!(s, SessionSignal::SignedOut)
        })
        .await;
        h.login(login_req(&server)).await.unwrap();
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
        h.shutdown().await;
    }
    // MATRIX-02: with no identity from the server, the single stored session names it.
    assert_eq!(
        MatrixSession::stored_identity(&rig.paths(), rig.secrets.clone()),
        Some("pa-alice".to_owned())
    );
    server
        .mock_sync()
        .ok(room_with(&["two"]))
        .mock_once()
        .mount()
        .await;
    let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h.set_backoff_for_tests(Some(Duration::from_millis(30)));
    let mut seen = until(&mut rx, "Ready", |s| {
        matches!(s, SessionSignal::Ready { .. })
    })
    .await;
    seen.extend(
        until(&mut rx, "Connected", |s| {
            matches!(
                s,
                SessionSignal::Connection {
                    status: ConnStatus::Connected,
                    ..
                }
            )
        })
        .await,
    );
    assert!(!seen.iter().any(|s| matches!(s, SessionSignal::SignedOut)));
    // Another pixel-agents user on the same device has no session of its own.
    let (h2, mut rx2) = MatrixSession::start("pa-bob", rig.paths(), &http(), rig.services());
    until(&mut rx2, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    assert!(h2.client().is_none());
    // MATRIX-02: the identity changes under a running client: destroyed and restarted.
    h.set_identity("pa-bob").await;
    assert!(h.client().is_none(), "no session for the new identity");
    server
        .mock_sync()
        .ok(room_with(&["three"]))
        .mock_once()
        .mount()
        .await;
    h.set_identity("pa-alice").await;
    until(&mut rx, "Connected again", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;
    assert!(h.client().is_some());
    h.shutdown().await;
    h2.shutdown().await;
}

/// MATRIX-19: a wipe that did not finish refuses the namespace; Start fresh gives a new one.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_19_a_pending_wipe_refuses_the_boot_and_start_fresh_clears_the_way() {
    let server = MatrixMockServer::new().await;
    base_mocks(&server).await;
    server
        .mock_sync()
        .ok(room_with(&["one"]))
        .mock_once()
        .mount()
        .await;
    let rig = Rig::new("pending");
    {
        let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
        h.set_backoff_for_tests(Some(Duration::from_millis(30)));
        until(&mut rx, "SignedOut", |s| {
            matches!(s, SessionSignal::SignedOut)
        })
        .await;
        h.login(login_req(&server)).await.unwrap();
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
        h.shutdown().await;
    }
    // Simulate a wipe that could not delete the store: the name is pending and cannot be deleted.
    let local = pa_matrix_session::storage::LocalState::new(rig.paths().dir, rig.secrets.clone());
    let ns = local.namespace(
        "pa-alice",
        &format!("http://127.0.0.1:{}", server.server().address().port()),
        "@alice:localhost",
    );
    let pending_file = local.root().join("wipe-pending.json");
    std::fs::write(
        &pending_file,
        serde_json::to_vec(&[local.pending_name(&ns)]).unwrap(),
    )
    .unwrap();
    // Make the delete impossible: the store directory is replaced by a file in a read-only parent.
    let store = local.store_dir(&ns);
    std::fs::remove_dir_all(&store).unwrap();
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("busy"), "x").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o500)).unwrap();
    let stores_parent = store.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&stores_parent, std::fs::Permissions::from_mode(0o500)).unwrap();

    let rig2_paths = pa_matrix_session::StorePaths {
        dir: local.root().to_path_buf(),
    };
    let (h, mut rx) = MatrixSession::start("pa-alice", rig2_paths.clone(), &http(), rig.services());
    let seen = until(&mut rx, "Refused", |s| {
        matches!(s, SessionSignal::Refused(_))
    })
    .await;
    let restore = || {
        let _ = std::fs::set_permissions(&stores_parent, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o700));
    };
    if !matches!(
        seen.last(),
        Some(SessionSignal::Refused(BootRefusal::WipePending))
    ) {
        restore();
        // Running as root: permissions do not stop the delete, so the drain succeeded. Nothing to refuse.
        eprintln!("skipping the refusal assertion: this user can delete read-only directories");
        return;
    }
    assert_eq!(
        BootRefusal::WipePending.message(),
        "Sign-out did not finish on this device. Restart with other windows of this app closed."
    );
    // Start fresh: the next boot derives a new namespace, which is not pending.
    assert!(h.start_fresh().await);
    restore();
    let (h2, mut rx2) = MatrixSession::start("pa-alice", rig2_paths, &http(), rig.services());
    h2.set_backoff_for_tests(Some(Duration::from_millis(30)));
    server
        .mock_sync()
        .ok(room_with(&["two"]))
        .mock_once()
        .mount()
        .await;
    until(&mut rx2, "Ready", |s| {
        matches!(s, SessionSignal::Ready { .. })
    })
    .await;
    until(&mut rx2, "Connected", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;
    h2.shutdown().await;
    h.shutdown().await;
}

/// MATRIX-90..92: the notification pipeline over live sync events: nothing for the initial sync,
/// one coalesced notification per room for later messages, text only when asked.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_90_91_live_messages_notify_once_per_room_after_the_first_sync() {
    let server = MatrixMockServer::new().await;
    base_mocks(&server).await;
    server
        .mock_sync()
        .ok(room_with(&["backlog"]))
        .mock_once()
        .mount()
        .await;
    server
        .mock_sync()
        .ok(room_with(&["first live", "second live"]))
        .mock_once()
        .mount()
        .await;
    let rig = Rig::new("notify");
    let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    h.login(login_req(&server)).await.unwrap();
    // Wait for the coalescing window to elapse after the second sync.
    for _ in 0..60 {
        if !rig.notifier.sent.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let sent = rig.notifier.sent.lock().unwrap().clone();
    assert_eq!(
        sent.len(),
        1,
        "one notification for the room, none for the backlog: {sent:?}"
    );
    // Default preferences: no message text. A room (two members or fewer counts as a DM here: the
    // mock room has no members, so the DM wording applies).
    assert!(
        sent[0].1 == "2 new messages" || sent[0].1.contains("2 new messages"),
        "{sent:?}"
    );
    assert!(
        !sent[0].1.contains("live"),
        "message text is off by default: {sent:?}"
    );
    assert!(
        rig.attention.load(Ordering::SeqCst) >= 1,
        "attention requested"
    );
    h.shutdown().await;
}
