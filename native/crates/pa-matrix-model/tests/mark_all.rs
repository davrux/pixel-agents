//! "Mark all read" (MATRIX-104) against a mock homeserver: one unthreaded receipt per unread joined
//! room, on the newest event of the room's main timeline and threads.
#![allow(missing_docs)]

mod common;

use common::Rig;
use pa_matrix_model::mark_all::{MarkAllRead, mark_all_read};
use pa_matrix_model::{CountsHub, Membership, RoomList};
use serde_json::{Value, json};

const ME: &str = "@me:hs.test";
const BOB: &str = "@bob:hs.test";

fn member(user: &str, name: &str) -> Value {
    json!({"type": "m.room.member", "state_key": user, "sender": user, "event_id": format!("$m{user}"),
           "origin_server_ts": 2, "content": {"membership": "join", "displayname": name}})
}

fn msg(id: &str, ts: u64, thread: Option<&str>) -> Value {
    let mut content = json!({"msgtype": "m.text", "body": id});
    if let Some(root) = thread {
        content["m.relates_to"] = json!({"rel_type": "m.thread", "event_id": root});
    }
    json!({"type": "m.room.message", "event_id": id, "sender": BOB, "origin_server_ts": ts, "content": content})
}

fn room(name: &str, unread: u64, events: Vec<Value>) -> Value {
    json!({
        "summary": {"m.joined_member_count": 2, "m.invited_member_count": 0, "m.heroes": [BOB]},
        "state": {"events": [member(ME, "Me"), member(BOB, name)]},
        "timeline": {"events": events, "limited": false},
        "unread_notifications": {"notification_count": unread, "highlight_count": 0},
    })
}

fn sync() -> Value {
    json!({
        "next_batch": "s1",
        "rooms": {
            "join": {
                // Unread; a thread reply is newer than the main timeline's last event.
                "!rooma:hs.test": room("Alice", 2, vec![
                    msg("$a1", 10, None), msg("$a2", 20, None), msg("$a3", 30, Some("$a1"))]),
                // Nothing unread.
                "!roomb:hs.test": room("Barb", 0, vec![msg("$b1", 10, None)]),
                // Unread, but the homeserver refuses the receipt.
                "!roomc:hs.test": room("Carl", 1, vec![msg("$c1", 10, None)]),
            },
            "invite": {
                "!roomd:hs.test": {"invite_state": {"events": [
                    {"type": "m.room.member", "state_key": ME, "sender": BOB,
                     "content": {"membership": "invite"}}]}}
            }
        },
        "account_data": {"events": []}, "to_device": {"events": []},
        "device_lists": {"changed": [], "left": []}, "device_one_time_keys_count": {},
    })
}

async fn receipts(rig: &Rig) -> Vec<common::Seen> {
    rig.seen_matching("/receipt/").await
}

#[tokio::test(flavor = "multi_thread")]
async fn one_unthreaded_receipt_per_unread_joined_room_and_a_refusal_stays_unread() {
    let rig = Rig::from_sync(&sync(), ME).await;
    rig.route_delayed(
        "POST",
        r"roomc.*/receipt/",
        500,
        json!({"errcode": "M_UNKNOWN", "error": "boom"}),
        std::time::Duration::ZERO,
    )
    .await;
    let hub = CountsHub::local_only();
    let before = RoomList::snapshot_with(&rig.client, &hub).await;
    assert!(before.iter().any(|r| r.membership == Membership::Invite));

    let out = mark_all_read(&rig.client, &hub).await;
    assert_eq!(
        out,
        MarkAllRead {
            marked: 1,
            failed: 1
        }
    );

    let seen = receipts(&rig).await;
    // Room A: exactly one receipt, on the newest event (the thread reply), no thread id.
    let a: Vec<_> = seen.iter().filter(|s| s.path.contains("rooma")).collect();
    assert_eq!(a.len(), 1, "{a:?}");
    assert!(a[0].path.ends_with("/receipt/m.read/$a3"), "{}", a[0].path);
    assert!(a[0].body.get("thread_id").is_none(), "{}", a[0].body);
    // Room C was tried once and refused. B and the invitation were not touched.
    assert_eq!(seen.iter().filter(|s| s.path.contains("roomc")).count(), 1);
    assert!(seen.iter().all(|s| !s.path.contains("roomb")));
    assert!(
        rig.seen()
            .await
            .iter()
            .all(|s| !s.path.contains("roomb") && !s.path.contains("roomd")
                || s.path.contains("/sync"))
    );

    // The fully-read marker goes to the MAIN timeline's newest event.
    let markers: Vec<_> = rig
        .seen_matching("/read_markers")
        .await
        .into_iter()
        .filter(|s| s.path.contains("rooma"))
        .collect();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].body["m.fully_read"], "$a2", "{}", markers[0].body);

    // Room A is read locally; C stays unread.
    let after = RoomList::snapshot_with(&rig.client, &hub).await;
    let row = |id: &str| after.iter().find(|r| r.room_id == id).unwrap();
    assert_eq!(row("!rooma:hs.test").unread, 0);
    assert_eq!(row("!roomc:hs.test").unread, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_unread_sends_nothing() {
    let mut s = sync();
    for id in ["!rooma:hs.test", "!roomc:hs.test"] {
        s["rooms"]["join"][id]["unread_notifications"]["notification_count"] = json!(0);
    }
    let rig = Rig::from_sync(&s, ME).await;
    let hub = CountsHub::local_only();
    assert_eq!(
        mark_all_read(&rig.client, &hub).await,
        MarkAllRead::default()
    );
    assert!(receipts(&rig).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_whose_root_is_outside_the_window_still_counts() {
    // Only room A is unread, and its newest event is a reply to `$old`, a root older than the
    // loaded window. The receipt must point at that reply, or the thread stays unread.
    let mut s = sync();
    s["rooms"]["join"]["!rooma:hs.test"]["timeline"]["events"] =
        json!([msg("$a1", 10, None), msg("$a9", 40, Some("$old"))]);
    for id in ["!roomb:hs.test", "!roomc:hs.test"] {
        s["rooms"]["join"][id]["unread_notifications"]["notification_count"] = json!(0);
    }
    let rig = Rig::from_sync(&s, ME).await;
    let hub = CountsHub::local_only();
    let out = mark_all_read(&rig.client, &hub).await;
    assert_eq!(out.marked, 1, "{out:?}");
    let seen = receipts(&rig).await;
    let a: Vec<_> = seen.iter().filter(|r| r.path.contains("/receipt/m.read/")).collect();
    assert_eq!(a.len(), 1, "{a:?}");
    assert!(a[0].path.ends_with("/receipt/m.read/$a9"), "{}", a[0].path);
}
