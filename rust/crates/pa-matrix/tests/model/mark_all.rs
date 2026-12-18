//! "Mark all read": one unthreaded receipt per unread joined room, on the room's newest event
//! (a thread reply included), the fully-read marker on the main timeline's newest, nothing for rooms
//! without unread messages and for invitations, and a refused room counted and left unread.
#![allow(missing_docs)]

use crate::common::Rig;
use pa_matrix::model::mark_all::{ReadTargets, mark_all_read, read_targets};
use pa_matrix::model::{CountsHub, RoomList};
use pa_matrix::session::ServerFeatures;
use serde_json::{Value, json};
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, ResponseTemplate};

const ME: &str = "@me:hs.test";
const BOB: &str = "@bob:hs.test";

fn msg(id: &str, ts: u64, thread_root: Option<&str>) -> Value {
    let mut content = json!({"msgtype": "m.text", "body": id});
    if let Some(root) = thread_root {
        content["m.relates_to"] = json!({"rel_type": "m.thread", "event_id": root,
            "is_falling_back": true, "m.in_reply_to": {"event_id": root}});
    }
    json!({"type": "m.room.message", "event_id": id, "sender": BOB, "origin_server_ts": ts, "content": content})
}

fn joined(unread: u64, timeline: Vec<Value>) -> Value {
    let state = vec![
        json!({"type": "m.room.create", "state_key": "", "sender": BOB, "event_id": "$c",
               "origin_server_ts": 1, "content": {"creator": BOB, "room_version": "10"}}),
        json!({"type": "m.room.member", "state_key": ME, "sender": ME, "event_id": "$m1",
               "origin_server_ts": 2, "content": {"membership": "join", "displayname": "Me"}}),
        json!({"type": "m.room.member", "state_key": BOB, "sender": BOB, "event_id": "$m2",
               "origin_server_ts": 2, "content": {"membership": "join", "displayname": "Bob"}}),
    ];
    json!({"state": {"events": state}, "timeline": {"events": timeline, "limited": false},
           "unread_notifications": {"notification_count": unread, "highlight_count": 0}})
}

fn features() -> ServerFeatures {
    ServerFeatures {
        threads: true,
        thread_list: true,
        thread_forward_pagination: true,
    }
}

#[test]
fn the_targets_are_the_newest_event_overall_and_the_newest_of_the_main_timeline() {
    let evs = [
        msg("$root", 10, None),
        msg("$main2", 20, None),
        msg("$reply", 30, Some("$root")),
    ];
    let t = read_targets(&evs).expect("targets");
    assert_eq!(
        t,
        ReadTargets {
            newest: "$reply".into(),
            main: Some("$main2".into()),
            threads: [("$root".to_owned(), "$reply".to_owned())].into(),
        }
    );
    assert_eq!(read_targets(&[]), None);
}

#[test]
fn a_thread_whose_root_is_outside_the_window_still_counts() {
    // The root `$old` is older than the loaded window; only its reply is here, and it is the
    // newest event of the room. The receipt must point at it, or that thread stays unread.
    let evs = [msg("$main1", 10, None), msg("$reply", 30, Some("$old"))];
    let t = read_targets(&evs).expect("targets");
    assert_eq!(t.newest, "$reply");
    assert_eq!(t.main.as_deref(), Some("$main1"));
    assert_eq!(t.threads.get("$old").map(String::as_str), Some("$reply"));
}

#[tokio::test(flavor = "multi_thread")]
async fn one_unthreaded_receipt_per_unread_joined_room_and_a_refused_room_stays_unread() {
    let sync = json!({"next_batch": "s1", "rooms": {
        "join": {
            // Unread, with a thread whose newest reply is newer than the main timeline's.
            "!a:hs.test": joined(3, vec![msg("$a1", 10, None), msg("$a2", 20, None), msg("$a3", 30, Some("$a1"))]),
            // Unread, but the homeserver refuses its receipt.
            "!bad:hs.test": joined(2, vec![msg("$b1", 10, None)]),
            // Nothing unread.
            "!quiet:hs.test": joined(0, vec![msg("$q1", 10, None)]),
        },
        "invite": {"!inv:hs.test": {"invite_state": {"events": [
            {"type": "m.room.member", "state_key": ME, "sender": BOB, "content": {"membership": "invite"}}]}}},
    }});
    let rig = Rig::from_sync(&sync, ME).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/rooms/[^/]+bad[^/]*/receipt/"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"errcode": "M_FORBIDDEN", "error": "no"})))
        .with_priority(1)
        .mount(rig.server.server())
        .await;

    let hub = CountsHub::new(features());
    let before = RoomList::snapshot_with(&rig.client, &hub).await;
    let unread = |rows: &[pa_matrix::model::RoomRowVm], id: &str| rows.iter().find(|r| r.room_id == id).unwrap().unread;
    assert_eq!(unread(&before, "!a:hs.test"), 3);
    assert_eq!(unread(&before, "!bad:hs.test"), 2);
    // What the service would pass: the list's own unread joined rooms.
    let pending: Vec<String> = before
        .iter()
        .filter(|r| !r.is_invite && (r.unread > 0 || r.highlight > 0))
        .map(|r| r.room_id.clone())
        .collect();
    assert_eq!(pending.len(), 2, "{pending:?}");

    let out = mark_all_read(rig.client.sdk(), Some(&hub), &pending).await;
    assert_eq!((out.marked, out.failed), (1, 1));

    let seen = rig.seen_matching("/receipt/").await;
    let on = |room: &str| seen.iter().filter(|s| s.path.contains(room)).collect::<Vec<_>>();
    // One request for room A: an m.read receipt on the thread reply, without a thread id.
    let a = on("!a:hs.test");
    assert_eq!(a.len(), 1, "{seen:#?}");
    assert!(a[0].path.ends_with("/receipt/m.read/$a3"), "{}", a[0].path);
    assert!(a[0].body.get("thread_id").is_none(), "{}", a[0].body);
    // The refused room was tried once, the quiet room and the invitation not at all.
    assert_eq!(on("!bad:hs.test").len(), 1);
    assert!(on("!quiet:hs.test").is_empty() && on("!inv:hs.test").is_empty(), "{seen:#?}");
    // The fully-read marker went to the main timeline's newest ($a2, not the thread reply).
    let markers: Vec<_> = rig.seen_matching("/read_markers").await;
    let marker_a: Vec<_> = markers.iter().filter(|s| s.path.contains("!a:hs.test")).collect();
    assert_eq!(marker_a.len(), 1, "{markers:#?}");
    assert_eq!(marker_a[0].body["m.fully_read"], "$a2");

    // The badge went away where the receipt landed and stayed where it did not.
    let after = RoomList::snapshot_with(&rig.client, &hub).await;
    assert_eq!(unread(&after, "!a:hs.test"), 0);
    assert_eq!(unread(&after, "!bad:hs.test"), 2);
}
