//! The running session against a scripted homeserver: the strip's states and retries (MATRIX-22),
//! `/versions` and the thread switches (MATRIX-102), the deferred DM (MATRIX-17), incoming
//! verification requests (MATRIX-31) and the invite notification (MATRIX-92).
#![allow(missing_docs)]

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use matrix_sdk::ruma::{device_id, room_id, user_id};
use matrix_sdk::test_utils::mocks::{LoginResponseTemplate200, MatrixMockServer};
use matrix_sdk_test::{
    InvitedRoomBuilder, JoinedRoomBuilder, SyncResponseBuilder, event_factory::EventFactory,
};
use pa_matrix_session::{ConnStatus, LoginRequest, MatrixSession, SessionHandle, SessionSignal};
use serde_json::{Value, json};

struct Live {
    server: MatrixMockServer,
    sync: SyncScript,
    h: SessionHandle,
    rx: pa_matrix_session::EventRx<SessionSignal>,
    rig: Rig,
}

async fn start(name: &str, versions: Option<Value>) -> Live {
    let server = MatrixMockServer::new().await;
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .ok_with(LoginResponseTemplate200::new(
            "tok",
            device_id!("DEVL"),
            user_id!("@alice:localhost"),
        ))
        .mount()
        .await;
    match versions {
        // `Null`: the homeserver's first answer to /versions is an error, then it recovers.
        Some(Value::Null) => {
            server
                .mock_versions()
                .respond_with_code_and_json(500, json!({"errcode": "M_UNKNOWN", "error": "boot"}))
                .mock_once()
                .mount()
                .await;
            server.mock_versions().ok().mount().await;
        }
        Some(v) => {
            server
                .mock_versions()
                .respond_with_code_and_json(200, v)
                .mount()
                .await
        }
        None => server.mock_versions().ok().mount().await,
    }
    let sync = SyncScript::default();
    sync.mount(&server).await;
    let rig = Rig::new(name);
    let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h.set_backoff_for_tests(Some(Duration::from_millis(40)));
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    Live {
        server,
        sync,
        h,
        rx,
        rig,
    }
}

impl Live {
    async fn login(&mut self) {
        self.h
            .login(LoginRequest {
                homeserver: self.server.uri(),
                user: "alice".into(),
                password: "pw".into(),
            })
            .await
            .unwrap();
    }
    async fn connected(&mut self) {
        until(&mut self.rx, "Connected", |s| {
            matches!(
                s,
                SessionSignal::Connection {
                    status: ConnStatus::Connected,
                    ..
                }
            )
        })
        .await;
    }
}

fn room(msgs: &[(&str, &str)]) -> Value {
    let mut b = SyncResponseBuilder::new();
    let f = EventFactory::new().room(room_id!("!r:localhost"));
    let mut r = JoinedRoomBuilder::new(room_id!("!r:localhost"))
        .use_state_after()
        .add_state_event(f.member(user_id!("@alice:localhost")).display_name("Alice"))
        .add_state_event(f.member(user_id!("@bob:localhost")).display_name("Bob"));
    for (i, (_, text)) in msgs.iter().enumerate() {
        let id = matrix_sdk::ruma::EventId::parse(format!("$live-{i}-{}", text.len())).unwrap();
        let fb = EventFactory::new()
            .room(room_id!("!r:localhost"))
            .sender(user_id!("@bob:localhost"));
        r = r.add_timeline_event(fb.text_msg(*text).event_id(&id));
    }
    b.add_joined_room(r);
    b.build_json_sync_response()
}

/// MATRIX-22: before the first complete sync the strip says Syncing whatever happens; after it,
/// success is Connected and a failure Reconnecting; offline is Offline and coming back retries at
/// once; `Retry now` does not wait for the back-off.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_22_the_strip_follows_the_sync_and_the_network() {
    let mut l = start("strip", None).await;
    l.sync.push(room(&[]));
    l.login().await;
    let seen = until(&mut l.rx, "Connected", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;
    let statuses: Vec<ConnStatus> = seen
        .iter()
        .filter_map(|s| {
            if let SessionSignal::Connection { status, .. } = s {
                Some(*status)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        statuses,
        [
            ConnStatus::Connecting,
            ConnStatus::Syncing,
            ConnStatus::Connected
        ]
    );
    assert!(seen.iter().any(|s| matches!(
        s,
        SessionSignal::Connection {
            status: ConnStatus::Connected,
            online: true,
            ..
        }
    )));

    // A failing sync: Reconnecting, with a long back-off that Retry now cuts short.
    l.h.set_backoff_for_tests(Some(Duration::from_secs(120)));
    l.sync.fail.store(true, Ordering::SeqCst);
    until(&mut l.rx, "Reconnecting", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Reconnecting,
                ..
            }
        )
    })
    .await;
    assert!(ConnStatus::Reconnecting.offers_retry());
    l.sync.fail.store(false, Ordering::SeqCst);
    let before = l.sync.served.load(Ordering::SeqCst);
    l.h.retry_now();
    until(&mut l.rx, "Connected again", |s| {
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
        l.sync.served.load(Ordering::SeqCst) > before,
        "Retry now syncs at once, not after 120 s"
    );

    // The OS says offline: Offline, no sync traffic; online again retries.
    l.h.set_online(false);
    until(&mut l.rx, "Offline", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Offline,
                ..
            }
        )
    })
    .await;
    assert!(ConnStatus::Offline.offers_retry() && !ConnStatus::Connected.offers_retry());
    assert_eq!(l.h.status(), Some(ConnStatus::Offline));
    tokio::time::sleep(Duration::from_millis(400)).await;
    let quiet = l.sync.served.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        l.sync.served.load(Ordering::SeqCst),
        quiet,
        "no requests while offline"
    );
    l.h.set_online(true);
    until(&mut l.rx, "Connected after offline", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;
    l.h.shutdown().await;
}

/// MATRIX-21: the first sync of a run carries the timeline limit and lazy members inline; every
/// later one the stored filter id.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_21_only_the_first_sync_carries_the_inline_filter() {
    let mut l = start("filter", None).await;
    l.sync.push(room(&[]));
    l.login().await;
    l.connected().await;
    wait_for("a second sync", 5, || {
        l.sync.served.load(Ordering::SeqCst) >= 2
    })
    .await;
    let q = l.sync.queries.lock().unwrap().clone();
    assert!(
        q[0].contains("filter=%7B"),
        "inline definition first: {}",
        q[0]
    );
    assert!(!q[0].contains("since="), "{}", q[0]);
    assert!(q[1].contains("since="), "{}", q[1]);
    assert!(
        !q[1].contains("%7B"),
        "the later ones name the stored filter: {}",
        q[1]
    );
    assert!(q.iter().all(|q| q.contains("timeout=30000")), "{q:?}");
    l.h.shutdown().await;
}

/// MATRIX-102: `/versions` v1.4 or later switches all three thread features on and puts
/// `unread_thread_notifications` into the filter; an older server with only the unstable threads
/// flag gets exactly that one.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_102_the_thread_switches_come_from_versions() {
    let mut l = start("v14", Some(json!({"versions": ["v1.1", "v1.4", "v1.9"]}))).await;
    l.sync.push(room(&[]));
    l.login().await;
    l.connected().await;
    let f = l.h.server_features();
    assert!(
        f.threads && f.thread_list && f.thread_forward_pagination,
        "{f:?}"
    );
    let q = l.sync.queries.lock().unwrap()[0].clone();
    assert!(
        q.contains("unread_thread_notifications") && q.contains("true"),
        "{q}"
    );
    l.h.shutdown().await;

    let mut l = start(
        "v11",
        Some(
            json!({"versions": ["v1.1"], "unstable_features": {"org.matrix.msc3440.stable": true}}),
        ),
    )
    .await;
    l.sync.push(room(&[]));
    l.login().await;
    l.connected().await;
    let f = l.h.server_features();
    assert!(
        f.threads && !f.thread_list && !f.thread_forward_pagination,
        "{f:?}"
    );
    l.h.shutdown().await;

    // An old server that names no thread support at all: everything stays off.
    let mut l = start("v10", Some(json!({"versions": ["v1.1"]}))).await;
    l.sync.push(room(&[]));
    l.login().await;
    l.connected().await;
    assert_eq!(
        l.h.server_features(),
        pa_matrix_session::ServerFeatures::default()
    );
    let q = l.sync.queries.lock().unwrap()[0].clone();
    assert!(
        !q.contains("unread_thread_notifications"),
        "no thread filter for a server without threads: {q}"
    );
    l.h.shutdown().await;
}

/// MATRIX-17: a DM requested while signed out is remembered once.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_17_a_deferred_dm_is_taken_once() {
    let l = start("dm", None).await;
    assert_eq!(l.h.take_deferred_dm(), None);
    l.h.defer_dm("@bob:example.org");
    assert_eq!(l.h.take_deferred_dm().as_deref(), Some("@bob:example.org"));
    assert_eq!(l.h.take_deferred_dm(), None);
    l.h.shutdown().await;
}

/// MATRIX-31: an in-room verification request from somebody else is announced, never accepted: the
/// only request the homeserver sees is `/sync` and the housekeeping, not a `ready` or `done`.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_31_an_incoming_verification_request_is_announced_and_never_accepted() {
    let mut l = start("verify", None).await;
    l.sync.push(room(&[]));
    l.login().await;
    l.connected().await;
    let mut b = SyncResponseBuilder::new();
    let f = EventFactory::new()
        .room(room_id!("!r:localhost"))
        .sender(user_id!("@bob:localhost"));
    let req = f
        .event(matrix_sdk::ruma::events::room::message::RoomMessageEventContent::new(
            matrix_sdk::ruma::events::room::message::MessageType::VerificationRequest(
                matrix_sdk::ruma::events::room::message::KeyVerificationRequestEventContent::new(
                    "Please verify".into(),
                    vec![matrix_sdk::ruma::events::key::verification::VerificationMethod::SasV1],
                    device_id!("BOBDEV").to_owned(),
                    user_id!("@alice:localhost").to_owned(),
                ),
            ),
        ))
        .event_id(matrix_sdk::ruma::event_id!("$verif:localhost"));
    b.add_joined_room(JoinedRoomBuilder::new(room_id!("!r:localhost")).add_timeline_event(req));
    l.sync.push(b.build_json_sync_response());
    let seen = until(&mut l.rx, "VerificationRequest", |s| {
        matches!(s, SessionSignal::VerificationRequest { .. })
    })
    .await;
    assert!(
        matches!(seen.last(), Some(SessionSignal::VerificationRequest { from }) if from == "@bob:localhost")
    );
    assert_eq!(
        pa_matrix_session::texts::VERIFICATION_REQUESTED,
        "Another device asked to verify. This client can't do emoji verification yet — unlock with your recovery key instead."
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let reqs = l.server.received_requests().await.unwrap();
    assert!(
        !reqs.iter().any(|r| r.method.as_str() == "PUT"
            || (r.method.as_str() == "POST" && r.url.path().contains("sendToDevice"))),
        "nothing was sent in answer: {:?}",
        reqs.iter()
            .map(|r| format!("{} {}", r.method, r.url.path()))
            .collect::<Vec<_>>()
    );
    // It is not a chat notification either (not a message the reader should be told about twice).
    assert!(
        l.rig
            .notifier
            .sent
            .lock()
            .unwrap()
            .iter()
            .all(|(_, b)| !b.contains("Please verify"))
    );
    l.h.shutdown().await;
}

/// MATRIX-92: an invitation that arrives after the first sync is announced once; the first sync
/// announces nothing.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_92_an_invitation_after_the_first_sync_is_announced() {
    let mut l = start("invite", None).await;
    // The first sync already holds an invitation: replayed state, not news.
    let mut b = SyncResponseBuilder::new();
    let f = EventFactory::new()
        .room(room_id!("!old:localhost"))
        .sender(user_id!("@bob:localhost"));
    b.add_invited_room(
        InvitedRoomBuilder::new(room_id!("!old:localhost")).add_state_event(
            f.member(user_id!("@alice:localhost"))
                .membership(matrix_sdk::ruma::events::room::member::MembershipState::Invite)
                .sender(user_id!("@bob:localhost")),
        ),
    );
    l.sync.push(b.build_json_sync_response());
    l.login().await;
    l.connected().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        l.rig.notifier.sent.lock().unwrap().is_empty(),
        "the first sync announces nothing"
    );

    let mut b = SyncResponseBuilder::new();
    let f = EventFactory::new()
        .room(room_id!("!new:localhost"))
        .sender(user_id!("@carol:localhost"));
    b.add_invited_room(
        InvitedRoomBuilder::new(room_id!("!new:localhost"))
            .add_state_event(
                f.member(user_id!("@alice:localhost"))
                    .display_name("Alice")
                    .membership(matrix_sdk::ruma::events::room::member::MembershipState::Invite),
            )
            .add_state_event(f.room_name("Carol's room")),
    );
    l.sync.push(b.build_json_sync_response());
    wait_for("the invite notification", 10, || {
        !l.rig.notifier.sent.lock().unwrap().is_empty()
    })
    .await;
    let sent = l.rig.notifier.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(
        sent[0].0.contains("nvit") || sent[0].1.contains("nvit"),
        "an invitation wording: {sent:?}"
    );
    assert!(l.rig.attention.load(Ordering::SeqCst) >= 1);
    l.h.shutdown().await;
}

/// MATRIX-32 / MATRIX-33 with real Megolm: a message whose key has not arrived is parked, not
/// announced; when the key arrives (here by a key-file import, the same signal a backup or a
/// forwarded key raises) the event is decrypted and announced once, with no user action.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_32_33_a_message_waiting_for_its_key_notifies_when_the_key_arrives() {
    use matrix_sdk::encryption::vodozemac::{Curve25519PublicKey, megolm};
    if !node_ready() {
        return;
    }
    let mut l = start("late-key", None).await;
    l.sync.push(room(&[]));
    l.login().await;
    l.connected().await;

    // Bob's session and one message in it, index 0.
    let sender_key = Curve25519PublicKey::from_bytes([3u8; 32]).to_base64();
    let mut outbound = megolm::GroupSession::new(megolm::SessionConfig::version_1());
    let session_id = outbound.session_id();
    let plaintext = json!({
        "type": "m.room.message", "room_id": "!r:localhost",
        "content": {"msgtype": "m.text", "body": "a secret hello"},
    })
    .to_string();
    // The key as it stands before the first message (index 0), exported; then the message.
    let inbound = megolm::InboundGroupSession::new(
        &outbound.session_key(),
        megolm::SessionConfig::version_1(),
    );
    let ciphertext = outbound.encrypt(plaintext.as_bytes()).to_base64();
    let exported = json!([{
        "algorithm": "m.megolm.v1.aes-sha2", "room_id": "!r:localhost", "sender_key": sender_key,
        "session_id": session_id, "session_key": inbound.export_at_first_known_index().to_base64(),
        "sender_claimed_keys": {"ed25519": matrix_sdk::encryption::vodozemac::Ed25519SecretKey::new().public_key().to_base64()},
        "forwarding_curve25519_key_chain": [],
    }]);

    let mut b = SyncResponseBuilder::new();
    let enc: matrix_sdk::ruma::serde::Raw<matrix_sdk::ruma::events::AnySyncTimelineEvent> = matrix_sdk::ruma::serde::Raw::from_json_string(
        json!({
            "type": "m.room.encrypted", "event_id": "$enc1:localhost", "sender": "@bob:localhost", "origin_server_ts": 1,
            "content": {
                "algorithm": "m.megolm.v1.aes-sha2", "sender_key": sender_key, "session_id": session_id,
                "ciphertext": ciphertext, "device_id": "BOBDEV",
            },
        })
        .to_string(),
    )
    .unwrap();
    b.add_joined_room(JoinedRoomBuilder::new(room_id!("!r:localhost")).add_timeline_event(enc));
    l.sync.push(b.build_json_sync_response());
    wait_for("the encrypted event to be synced", 10, || {
        l.sync.served.load(Ordering::SeqCst) >= 3
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        l.rig.notifier.sent.lock().unwrap().is_empty(),
        "an event that cannot be read is not announced"
    );

    // The key arrives.
    let scratch = std::env::temp_dir().join(format!("pa-mxs-latekey-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let plain = scratch.join("keys.json");
    std::fs::write(&plain, exported.to_string()).unwrap();
    let file = ts(&[
        "encrypt",
        plain.to_str().unwrap(),
        "late passphrase",
        "1000",
    ])
    .await;
    let imported =
        l.h.import_keys(file.as_bytes(), "late passphrase")
            .await
            .unwrap();
    assert!(matches!(imported, pa_matrix_session::ImportOutcome::Imported(r) if r.imported == 1));
    wait_for("the late notification", 10, || {
        !l.rig.notifier.sent.lock().unwrap().is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let sent = l.rig.notifier.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "announced once: {sent:?}");
    assert!(
        !sent[0].1.contains("secret"),
        "message text is off by default: {sent:?}"
    );
    l.h.shutdown().await;
    let _ = std::fs::remove_dir_all(&scratch);
}
