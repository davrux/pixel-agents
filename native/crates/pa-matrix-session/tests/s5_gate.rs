//! Gate S5 (D18, A7): classic `/sync` v2 feeds a matrix-sdk-ui `Timeline`.
//!
//! The architecture rests on the claim that the Timeline is built on the event cache and not on
//! sliding sync, so it works against any homeserver. Until this test the claim was read from the
//! source. MatrixMockServer serves a plain `/sync` with a timeline of three events and the
//! Timeline must yield them, then a second incremental `/sync` must extend it.

use futures_util::StreamExt;
use matrix_sdk::ruma::{room_id, user_id};
use matrix_sdk::test_utils::mocks::MatrixMockServer;
use matrix_sdk_test::{JoinedRoomBuilder, event_factory::EventFactory};
use matrix_sdk_ui::timeline::{TimelineBuilder, TimelineItemContent};

fn texts(items: &[std::sync::Arc<matrix_sdk_ui::timeline::TimelineItem>]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| i.as_event())
        .filter_map(|e| match e.content() {
            TimelineItemContent::MsgLike(m) => match &m.kind {
                matrix_sdk_ui::timeline::MsgLikeKind::Message(msg) => Some(msg.body().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn s5_classic_sync_feeds_a_timeline() {
    let server = MatrixMockServer::new().await;
    let client = server.client_builder().build().await;
    let room_id = room_id!("!s5:localhost");
    let alice = user_id!("@alice:localhost");
    let f = EventFactory::new().room(room_id).sender(alice);

    server
        .mock_sync()
        .ok_and_run(&client, |b| {
            b.add_joined_room(
                JoinedRoomBuilder::new(room_id)
                    .add_timeline_event(
                        f.text_msg("one")
                            .event_id(matrix_sdk::ruma::event_id!("$1")),
                    )
                    .add_timeline_event(
                        f.text_msg("two")
                            .event_id(matrix_sdk::ruma::event_id!("$2")),
                    )
                    .add_timeline_event(
                        f.text_msg("three")
                            .event_id(matrix_sdk::ruma::event_id!("$3")),
                    ),
            );
        })
        .await;

    let room = client.get_room(room_id).expect("room after sync");
    let timeline = TimelineBuilder::new(&room).build().await.expect("timeline");
    let (items, mut stream) = timeline.subscribe().await;
    let items: Vec<_> = items.iter().cloned().collect();
    assert_eq!(texts(&items), vec!["one", "two", "three"]);

    // An incremental classic sync extends the same timeline live.
    server
        .mock_sync()
        .ok_and_run(&client, |b| {
            b.add_joined_room(
                JoinedRoomBuilder::new(room_id).add_timeline_event(
                    f.text_msg("four")
                        .event_id(matrix_sdk::ruma::event_id!("$4")),
                ),
            );
        })
        .await;
    let mut saw_four = false;
    for _ in 0..8 {
        match tokio::time::timeout(std::time::Duration::from_secs(5), stream.next()).await {
            Ok(Some(_diffs)) => {
                let now: Vec<_> = timeline.items().await.iter().cloned().collect();
                if texts(&now).last().map(String::as_str) == Some("four") {
                    saw_four = true;
                    break;
                }
            }
            _ => break,
        }
    }
    assert!(saw_four, "the second /sync must reach the live Timeline");
}
