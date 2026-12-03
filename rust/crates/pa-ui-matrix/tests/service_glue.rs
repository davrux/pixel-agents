//! The panel's state machine ([`Chat`]) driven by the real service against matrix-sdk's mock
//! homeserver: sign in through the login form's command, see the room, open it through the
//! navigation stack, send from the composer and see the local echo.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;
use std::time::Duration;

use matrix_sdk::ruma::{device_id, event_id, room_id, user_id};
use matrix_sdk::test_utils::mocks::{LoginResponseTemplate200, MatrixMockServer};
use matrix_sdk_test::{JoinedRoomBuilder, event_factory::EventFactory};
use pa_matrix::model::RowKind;
use pa_matrix::platform::{MemorySecretStore, NullNotifier};
use pa_matrix::session::{LoginRequest, SessionServices, StorePaths};
use pa_matrix::{MatrixCommand, MatrixConfig, MatrixEvents, MatrixService, RoomKey};
use pa_ui_matrix::state::{Chat, Phase};

/// Feeds events into the chat until `done` holds; flushes the chat's commands each round.
async fn pump(
    svc: &MatrixService,
    events: &mut MatrixEvents,
    chat: &mut Chat,
    what: &str,
    done: impl Fn(&Chat) -> bool,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        for c in chat.out.drain(..) {
            svc.send(c);
        }
        if done(chat) {
            return;
        }
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(e)) => chat.apply(e),
            other => panic!("never reached {what}: {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_open_send() {
    let dir = std::env::temp_dir().join(format!("pa-ui-mx-glue-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let server = MatrixMockServer::new().await;
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .ok_with(LoginResponseTemplate200::new(
            "tok",
            device_id!("DEVS"),
            user_id!("@alice:localhost"),
        ))
        .mount()
        .await;
    server.mock_versions().ok().mount().await;
    server.mock_room_send().ok(event_id!("$sent:localhost")).mount().await;
    let room = room_id!("!glue:localhost");
    let f = EventFactory::new().room(room).sender(user_id!("@bob:localhost"));
    server
        .mock_sync()
        .ok(move |b| {
            b.add_joined_room(
                JoinedRoomBuilder::new(room).add_timeline_event(f.text_msg("hello").event_id(event_id!("$h1"))),
            );
        })
        .mount()
        .await;

    let mut config = MatrixConfig::new(
        "pa-alice",
        StorePaths {
            dir: dir.join("matrix"),
        },
    );
    config.services = SessionServices {
        secrets: Arc::new(MemorySecretStore::default()),
        notifier: Arc::new(NullNotifier),
        attention: Arc::new(|| {}),
    };
    let (svc, mut events) = MatrixService::spawn(config, Some(tokio::runtime::Handle::current())).unwrap();
    let mut chat = Chat::default();

    pump(&svc, &mut events, &mut chat, "the login form", |c| {
        c.phase == Phase::SignedOut
    })
    .await;
    chat.out.push(MatrixCommand::Login(LoginRequest {
        homeserver: server.uri(),
        user: "alice".into(),
        password: "pw".into(),
    }));
    chat.login.busy = true;
    pump(&svc, &mut events, &mut chat, "the room in the list", |c| {
        matches!(c.phase, Phase::Ready { .. }) && c.row(room.as_str()).is_some()
    })
    .await;
    assert!(!chat.login.busy, "LoggedIn clears the busy flag");
    assert_eq!(chat.own_user(), "@alice:localhost");

    chat.open_room(room.as_str());
    chat.sync_open();
    let key = RoomKey::room(room.as_str());
    assert_eq!(chat.open_key.as_ref(), Some(&key));
    pump(&svc, &mut events, &mut chat, "the message", |c| {
        c.timeline().is_some_and(|t| {
            t.rows
                .iter()
                .any(|r| matches!(&r.kind, RowKind::Message { body, .. } if body == "hello"))
        })
    })
    .await;

    chat.composer.text = "hi *there*".into();
    chat.submit();
    assert!(chat.composer.text.is_empty());
    pump(&svc, &mut events, &mut chat, "the local echo", |c| {
        c.timeline().is_some_and(|t| {
            t.rows.iter().any(|r| {
                r.sender == "@alice:localhost"
                    && matches!(&r.kind, RowKind::Message { body, .. } if body == "hi *there*")
            })
        })
    })
    .await;

    // Leaving the room closes the timeline in the service.
    chat.nav.go_root();
    chat.sync_open();
    assert!(chat.open_key.is_none());
    assert!(
        chat.out
            .iter()
            .any(|c| matches!(c, MatrixCommand::Close(k) if *k == key))
    );

    svc.send(MatrixCommand::Shutdown);
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(e) = events.recv().await {
            if matches!(e, pa_matrix::MatrixEvent::Stopped) {
                break;
            }
        }
    })
    .await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Signs in through the chat against `server` (whose sync is already mounted) and waits for `room`.
async fn signed_in(
    server: &MatrixMockServer,
    dir: &std::path::Path,
    room: &str,
) -> (MatrixService, MatrixEvents, Chat) {
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .ok_with(LoginResponseTemplate200::new(
            "tok",
            device_id!("DEVS"),
            user_id!("@alice:localhost"),
        ))
        .mount()
        .await;
    server.mock_versions().ok().mount().await;
    let mut config = MatrixConfig::new(
        "pa-alice",
        StorePaths {
            dir: dir.join("matrix"),
        },
    );
    config.services = SessionServices {
        secrets: Arc::new(MemorySecretStore::default()),
        notifier: Arc::new(NullNotifier),
        attention: Arc::new(|| {}),
    };
    let (svc, mut events) = MatrixService::spawn(config, Some(tokio::runtime::Handle::current())).unwrap();
    let mut chat = Chat::default();
    pump(&svc, &mut events, &mut chat, "the login form", |c| {
        c.phase == Phase::SignedOut
    })
    .await;
    chat.out.push(MatrixCommand::Login(LoginRequest {
        homeserver: server.uri(),
        user: "alice".into(),
        password: "pw".into(),
    }));
    pump(&svc, &mut events, &mut chat, "the room in the list", |c| {
        matches!(c.phase, Phase::Ready { .. }) && c.row(room).is_some()
    })
    .await;
    (svc, events, chat)
}

async fn stop(svc: MatrixService, mut events: MatrixEvents) {
    svc.send(MatrixCommand::Shutdown);
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(e) = events.recv().await {
            if matches!(e, pa_matrix::MatrixEvent::Stopped) {
                break;
            }
        }
    })
    .await;
}

/// MATRIX-40, MATRIX-01/87, MATRIX-84: accept an invitation from the list (the room opens), then
/// `/matrix @carol` with no chat to reuse creates one and opens it, and its members load.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accept_invitation_then_open_a_new_dm() {
    use matrix_sdk::ruma::events::AnyStrippedStateEvent;
    use matrix_sdk::ruma::serde::Raw;
    use matrix_sdk_test::InvitedRoomBuilder;
    use pa_ui_matrix::state::View;
    use wiremock::matchers::{method, path_regex};
    use wiremock::{Mock, ResponseTemplate};

    let dir = std::env::temp_dir().join(format!("pa-ui-mx-glue-manage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let server = MatrixMockServer::new().await;
    let joined = room_id!("!glue:localhost");
    let invited = room_id!("!inv:localhost");
    let stripped: Raw<AnyStrippedStateEvent> = serde_json::from_value(serde_json::json!({
        "type": "m.room.member",
        "state_key": "@alice:localhost",
        "sender": "@bob:localhost",
        "content": {"membership": "invite", "is_direct": true, "displayname": "Alice"}
    }))
    .unwrap();
    server
        .mock_sync()
        .ok(move |b| {
            b.add_joined_room(JoinedRoomBuilder::new(joined));
            b.add_invited_room(InvitedRoomBuilder::new(invited).add_state_event(stripped.clone()));
        })
        .mount()
        .await;
    server.mock_room_join(invited).ok().mount().await;
    // (`mock_create_room` insists on the mock's default access token; this session logged in.)
    Mock::given(method("POST"))
        .and(path_regex(r"/createRoom$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"room_id": "!room:example.org"})))
        .mount(server.server())
        .await;
    server.mock_get_members().ok(Vec::new()).mount().await;
    Mock::given(method("PUT"))
        .and(path_regex(r"/account_data/m\.direct$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .mount(server.server())
        .await;

    let (svc, mut events, mut chat) = signed_in(&server, &dir, invited.as_str()).await;
    let row = chat.row(invited.as_str()).cloned().unwrap();
    assert!(row.is_invite && row.invite_is_direct, "{row:?}");
    assert_eq!(row.inviter_id, "@bob:localhost");

    chat.accept_invite(&row);
    pump(&svc, &mut events, &mut chat, "the accepted room open", |c| {
        c.nav.top().room.as_deref() == Some(invited.as_str())
    })
    .await;
    assert!(chat.manage.invite_errors.is_empty());
    let joins = server.server().received_requests().await.unwrap_or_default();
    let direct = joins
        .iter()
        .rev()
        .find(|r| r.url.path().ends_with("/account_data/m.direct"))
        .expect("the direct invitation is recorded in m.direct");
    let body: serde_json::Value = serde_json::from_slice(&direct.body).unwrap();
    assert_eq!(body["@bob:localhost"], serde_json::json!(["!inv:localhost"]));

    chat.nav.go_root();
    chat.open_dm("@carol:localhost");
    pump(&svc, &mut events, &mut chat, "the answer to OpenDm", |c| {
        c.manage.opening_dm.is_none()
    })
    .await;
    assert_eq!(
        chat.nav.top().room.as_deref(),
        Some("!room:example.org"),
        "toast: {:?}",
        chat.toast
    );
    let reqs = server.server().received_requests().await.unwrap_or_default();
    let create = reqs
        .iter()
        .find(|r| r.url.path().ends_with("/createRoom"))
        .expect("a room was created");
    let body: serde_json::Value = serde_json::from_slice(&create.body).unwrap();
    assert_eq!(body["invite"], serde_json::json!(["@carol:localhost"]));
    assert_eq!(body["is_direct"], true);

    chat.open_members(joined.as_str());
    assert_eq!(chat.nav.top().view, View::Members);
    pump(&svc, &mut events, &mut chat, "the member snapshot", |c| {
        c.manage
            .members
            .get(joined.as_str())
            .is_some_and(|m| !m.loading && (m.list.is_some() || m.error.is_some()))
    })
    .await;
    let m = &chat.manage.members[joined.as_str()];
    assert!(m.error.is_none(), "{:?}", m.error);

    stop(svc, events).await;
    let _ = std::fs::remove_dir_all(&dir);
}
