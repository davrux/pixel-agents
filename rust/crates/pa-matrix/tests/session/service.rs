//! The command/event front door ([`pa_matrix::MatrixService`]) end to end against matrix-sdk's
//! `MatrixMockServer`: login, the room list, opening a timeline, shutdown. New in the Rust port.

use std::time::Duration;

use matrix_sdk::ruma::{device_id, event_id, room_id, user_id};
use matrix_sdk::test_utils::mocks::{LoginResponseTemplate200, MatrixMockServer};
use matrix_sdk_test::{JoinedRoomBuilder, event_factory::EventFactory};
use pa_matrix::model::RowKind;
use pa_matrix::session::{LoginRequest, SessionSignal};
use pa_matrix::{MatrixCommand, MatrixConfig, MatrixEvent, MatrixEvents, MatrixService, RoomKey};

use crate::common::Rig;

/// Waits for an event matching `pred`.
async fn wait_for(events: &mut MatrixEvents, what: &str, pred: impl Fn(&MatrixEvent) -> bool) -> MatrixEvent {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut seen = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(e)) if pred(&e) => return e,
            Ok(Some(e)) => seen.push(format!("{e:?}").chars().take(160).collect::<String>()),
            other => panic!("no {what}: {other:?}; seen {seen:#?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn service_logs_in_lists_rooms_and_opens_a_timeline() {
    let rig = Rig::new("service");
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
    let room = room_id!("!svc:localhost");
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

    let mut config = MatrixConfig::new("pa-alice", rig.paths());
    config.services = rig.services();
    let (svc, mut events) = MatrixService::spawn(config, Some(tokio::runtime::Handle::current())).unwrap();
    wait_for(&mut events, "SignedOut", |e| {
        matches!(e, MatrixEvent::Session(SessionSignal::SignedOut))
    })
    .await;

    assert!(svc.send(MatrixCommand::Login(LoginRequest {
        homeserver: server.uri(),
        user: "alice".into(),
        password: "pw".into(),
    })));
    wait_for(&mut events, "Ready", |e| {
        matches!(e, MatrixEvent::Session(SessionSignal::Ready { .. }))
    })
    .await;
    wait_for(
        &mut events,
        "the room in the list",
        |e| matches!(e, MatrixEvent::Rooms(rows) if rows.iter().any(|r| r.room_id == room.as_str())),
    )
    .await;

    let key = RoomKey::room(room.as_str());
    // A command to a room that is not open fails with a reason instead of vanishing.
    assert!(svc.send(MatrixCommand::MarkRead(RoomKey::room("!nope:localhost"))));
    wait_for(&mut events, "Failed for a closed room", |e| {
        matches!(
            e,
            MatrixEvent::Failed {
                command: "MarkRead",
                ..
            }
        )
    })
    .await;

    assert!(svc.send(MatrixCommand::Open(key.clone())));
    let mut rows = Vec::new();
    let saw_hello = |rows: &Vec<pa_matrix::model::EventVm>| {
        rows.iter()
            .any(|r| matches!(&r.kind, RowKind::Message { body, .. } if body == "hello"))
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !saw_hello(&rows) {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(MatrixEvent::Timeline { key: k, diffs })) if k == key => {
                for d in &diffs {
                    d.apply(&mut rows);
                }
            }
            Ok(Some(_)) => {}
            other => panic!("the timeline never showed the message: {other:?}"),
        }
    }

    assert!(svc.send(MatrixCommand::Shutdown));
    wait_for(&mut events, "Stopped", |e| matches!(e, MatrixEvent::Stopped)).await;
}
