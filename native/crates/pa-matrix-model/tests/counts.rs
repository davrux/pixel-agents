//! The counters of the room list (MATRIX-45, MATRIX-83), the rows' order, the cost of a sync that
//! changes nothing (MATRIX-36..42), the own avatar (MATRIX-44) and the threads list's filters
//! (MATRIX-82), against a mock homeserver.
#![allow(missing_docs)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::Rig;
use matrix_sdk::deserialized_responses::{
    AlgorithmInfo, DecryptedRoomEvent, EncryptionInfo, TimelineEvent, VerificationLevel,
    VerificationState,
};
use matrix_sdk::ruma::events::AnyTimelineEvent;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::sync::{JoinedRoomUpdate, RoomUpdates, Timeline};
use pa_matrix_model::room_list::{UpdateEffect, classify_update, sort_rows};
use pa_matrix_model::{CountsHub, Membership, OwnAvatar, RoomList, RoomRowVm};
use pa_matrix_session::ServerFeatures;
use serde_json::{Value, json};

const ME: &str = "@me:hs.test";
const ROOM: &str = "!enc:hs.test";

fn features() -> ServerFeatures {
    ServerFeatures {
        threads: true,
        thread_list: true,
        thread_forward_pagination: true,
    }
}

fn member(user: &str, name: &str, avatar: Option<&str>) -> Value {
    let mut content = json!({"membership": "join", "displayname": name});
    if let Some(a) = avatar {
        content["avatar_url"] = json!(a);
    }
    json!({"type": "m.room.member", "state_key": user, "sender": user, "event_id": format!("$m{user}"),
           "origin_server_ts": 2, "content": content})
}

/// A room with two members, optionally encrypted, and the server's counters.
fn sync_body(encrypted: bool, total: u64, highlight: u64, threads: Value) -> Value {
    let mut state = vec![
        json!({"type": "m.room.create", "state_key": "", "sender": "@bob:hs.test", "event_id": "$c",
               "origin_server_ts": 1, "content": {"creator": "@bob:hs.test", "room_version": "10"}}),
        member(ME, "Me", Some("mxc://hs.test/me-in-room")),
        member("@bob:hs.test", "Bob", None),
    ];
    if encrypted {
        state.push(
            json!({"type": "m.room.encryption", "state_key": "", "sender": "@bob:hs.test",
                          "event_id": "$e", "origin_server_ts": 3,
                          "content": {"algorithm": "m.megolm.v1.aes-sha2"}}),
        );
    }
    // The three default rules the cases below need, as Synapse sends them.
    let push_rules = json!({"type": "m.push_rules", "content": {"global": {
        "override": [{"rule_id": ".m.rule.suppress_notices", "default": true, "enabled": true,
            "conditions": [{"kind": "event_match", "key": "content.msgtype", "pattern": "m.notice"}],
            "actions": []}],
        "content": [{"rule_id": ".m.rule.contains_user_name", "default": true, "enabled": true,
            "pattern": "me",
            "actions": ["notify", {"set_tweak": "sound", "value": "default"}, {"set_tweak": "highlight"}]}],
        "underride": [{"rule_id": ".m.rule.message", "default": true, "enabled": true,
            "conditions": [{"kind": "event_match", "key": "type", "pattern": "m.room.message"}],
            "actions": ["notify"]}],
    }}});
    json!({"next_batch": "s1", "account_data": {"events": [push_rules]}, "rooms": {"join": {ROOM: {
        "state": {"events": state},
        "timeline": {"events": [], "limited": false},
        "unread_notifications": {"notification_count": total, "highlight_count": highlight},
        "unread_thread_notifications": threads,
    }}}})
}

fn message(id: &str, sender: &str, ts: u64, msgtype: &str, body: &str) -> Value {
    json!({"type": "m.room.message", "event_id": id, "sender": sender, "origin_server_ts": ts,
           "room_id": ROOM, "content": {"msgtype": msgtype, "body": body}})
}

/// An event the SDK decrypted (it arrived as `m.room.encrypted`).
fn decrypted(ev: Value) -> TimelineEvent {
    let sender = ev["sender"].as_str().unwrap().parse().unwrap();
    let raw: Raw<AnyTimelineEvent> = serde_json::from_value(ev).unwrap();
    TimelineEvent::from_decrypted(
        DecryptedRoomEvent {
            event: raw,
            encryption_info: Arc::new(EncryptionInfo {
                sender,
                sender_device: None,
                forwarder: None,
                algorithm_info: AlgorithmInfo::MegolmV1AesSha2 {
                    curve25519_key: "k".into(),
                    sender_claimed_keys: Default::default(),
                    session_id: Some("s".into()),
                },
                verification_state: VerificationState::Unverified(
                    VerificationLevel::UnsignedDevice,
                ),
            }),
            unsigned_encryption_info: None,
        },
        None,
    )
}

/// Puts decrypted events into the room's event cache, the way a decryption leaves them.
async fn inject(rig: &Rig, events: Vec<Value>) {
    let ec = rig.client.sdk().event_cache().expect("event cache");
    let mut updates = RoomUpdates::default();
    let joined = JoinedRoomUpdate {
        timeline: Timeline {
            limited: false,
            prev_batch: None,
            events: events.into_iter().map(decrypted).collect(),
        },
        ..Default::default()
    };
    updates.joined.insert(ROOM.try_into().unwrap(), joined);
    ec.handle_room_updates(updates).await.expect("room updates");
}

async fn the_row(rig: &Rig, hub: &CountsHub) -> RoomRowVm {
    RoomList::snapshot_with(&rig.client, hub)
        .await
        .into_iter()
        .find(|r| r.room_id == ROOM)
        .expect("row")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_encrypted_room_recounts_what_decrypted_and_keeps_a_mention() {
    let sync = sync_body(
        true,
        5,
        0,
        json!({"$root": {"notification_count": 2, "highlight_count": 1}}),
    );
    let rig = Rig::from_sync(&sync, ME).await;
    let hub = CountsHub::new(features());
    hub.refresh(rig.client.sdk(), &[]).await.unwrap();
    // Nothing decrypted yet: the server's five encrypted events do not count, its highlight does.
    let before = the_row(&rig, &hub).await;
    assert!(before.encrypted);
    assert_eq!((before.unread, before.highlight), (0, 1), "{before:?}");
    inject(
        &rig,
        vec![
            // Our own message never counts (and, as the newest event, it would read the whole room).
            message("$d", ME, 9, "m.text", "ok"),
            message("$a", "@bob:hs.test", 10, "m.text", "hello"),
            message("$b", "@bob:hs.test", 11, "m.text", "hi me, are you there"),
            // A push rule ignores notices: the server counted this one all the same.
            message("$c2", "@bob:hs.test", 12, "m.notice", "bot output"),
        ],
    )
    .await;
    let row = the_row(&rig, &hub).await;
    // Two messages notify, one of them mentions us; the thread keeps the server's highlight (the
    // thread has no decrypted reply, so its local count is zero) and a total of zero.
    assert_eq!(row.unread, 2, "{row:?}");
    assert_eq!(row.highlight, 2, "{row:?}");
    // A server total of zero means read elsewhere: the recount is dropped.
    let sync0 = sync_body(true, 0, 0, json!({}));
    let rig0 = Rig::from_sync(&sync0, ME).await;
    inject(
        &rig0,
        vec![message("$a", "@bob:hs.test", 10, "m.text", "hello")],
    )
    .await;
    let hub0 = CountsHub::new(features());
    hub0.refresh(rig0.client.sdk(), &[]).await.unwrap();
    let row0 = the_row(&rig0, &hub0).await;
    assert_eq!((row0.unread, row0.highlight), (0, 0), "{row0:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unencrypted_room_shows_the_servers_thread_counts_even_when_the_replies_are_not_loaded()
{
    let sync = sync_body(
        false,
        1,
        0,
        json!({"$unloaded": {"notification_count": 4, "highlight_count": 2}}),
    );
    let rig = Rig::from_sync(&sync, ME).await;
    // Without the hub's fetch the thread is invisible (the loaded events say nothing about it).
    let local = the_row(&rig, &CountsHub::local_only()).await;
    assert_eq!((local.unread, local.highlight), (1, 0));
    let hub = CountsHub::new(features());
    hub.refresh(rig.client.sdk(), &[]).await.unwrap();
    let row = the_row(&rig, &hub).await;
    assert_eq!((row.unread, row.highlight), (5, 2), "{row:?}");
    // The request carried nothing but the counters and asked for the thread ones.
    let syncs: Vec<_> = rig
        .seen_matching("/sync")
        .await
        .into_iter()
        .filter(|s| !s.query.contains("since="))
        .collect();
    let q = syncs.last().expect("a /sync without since");
    assert!(
        q.query.contains("unread_thread_notifications"),
        "{}",
        q.query
    );
    assert!(
        q.query.contains("%22limit%22%3A0") || q.query.contains("\"limit\":0"),
        "{}",
        q.query
    );
    assert!(q.query.contains("set_presence=offline"), "{}", q.query);
    // A server without thread support is never asked.
    let off = CountsHub::new(ServerFeatures::default());
    let n = rig.seen().await.len();
    off.refresh(rig.client.sdk(), &[]).await.unwrap();
    assert_eq!(rig.seen().await.len(), n);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_accepted_receipt_zeroes_the_count_until_a_newer_event_arrives() {
    let sync = sync_body(
        false,
        3,
        1,
        json!({"$t": {"notification_count": 2, "highlight_count": 0}}),
    );
    let rig = Rig::from_sync(&sync, ME).await;
    let hub = CountsHub::new(features());
    hub.refresh(rig.client.sdk(), &[]).await.unwrap();
    assert_eq!(the_row(&rig, &hub).await.unread, 5);
    // The room's newest event, from the event cache's point of view.
    inject(
        &rig,
        vec![message("$n1", "@bob:hs.test", 20, "m.text", "newest")],
    )
    .await;
    hub.record_read(ROOM, ROOM, "$n1");
    let row = the_row(&rig, &hub).await;
    // The room's own count is zero, the thread's stays: reading the room does not read a thread.
    assert_eq!((row.unread, row.highlight), (2, 0), "{row:?}");
    // A newer event makes the receipt stale: the server's count shows again.
    inject(
        &rig,
        vec![message("$n2", "@bob:hs.test", 21, "m.text", "newer")],
    )
    .await;
    let row = the_row(&rig, &hub).await;
    assert_eq!((row.unread, row.highlight), (5, 1), "{row:?}");
    assert_eq!(hub.cleared_target(ROOM, ROOM).as_deref(), Some("$n1"));
    hub.forget_room(ROOM);
    assert_eq!(hub.cleared_target(ROOM, ROOM), None);
    assert_eq!(hub.known_rooms(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_live_list_asks_for_thread_counts_once_and_shows_them() {
    let sync = sync_body(
        false,
        0,
        0,
        json!({"$t": {"notification_count": 3, "highlight_count": 1}}),
    );
    let rig = Rig::from_sync(&sync, ME).await;
    let hub = CountsHub::new(features());
    let mut rx = RoomList::subscribe_with(&rig.client, hub.clone());
    let mut seen_badge = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        let Ok(Some(list)) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await else {
            break;
        };
        if let Some(r) = list.iter().find(|r| r.room_id == ROOM)
            && r.unread > 0
        {
            seen_badge = Some((r.unread, r.highlight, r.membership));
            break;
        }
    }
    assert_eq!(seen_badge, Some((3, 1, Membership::Join)));
    let initial: Vec<_> = rig
        .seen_matching("/sync")
        .await
        .into_iter()
        .filter(|s| !s.query.contains("since="))
        .collect();
    // The setup's own sync carries no `since` either; ours is the one with a filter.
    assert!(
        initial
            .iter()
            .filter(|s| s.query.contains("filter="))
            .count()
            == 1,
        "{initial:?}"
    );
}

fn joined_update(
    total: u64,
    highlight: u64,
    ephemeral: Vec<Value>,
    events: Vec<Value>,
) -> JoinedRoomUpdate {
    let mut u = JoinedRoomUpdate::default();
    u.unread_notifications.notification_count = total;
    u.unread_notifications.highlight_count = highlight;
    u.ephemeral = ephemeral
        .into_iter()
        .map(|e| serde_json::from_value(e).unwrap())
        .collect();
    u.timeline.events = events
        .into_iter()
        .map(|e| TimelineEvent::from_plaintext(serde_json::from_value(e).unwrap()))
        .collect();
    u
}

#[test]
fn a_sync_that_changes_nothing_in_a_room_does_not_recompute_its_row() {
    let typing = json!({"type": "m.typing", "content": {"user_ids": ["@bob:hs.test"]}});
    let receipt = json!({"type": "m.receipt", "content": {"$e": {"m.read": {ME: {"ts": 1}}}}});
    // Typing only, counters as before: nothing to recompute.
    let fx = classify_update(
        &joined_update(2, 1, vec![typing.clone()], vec![]),
        ME,
        Some((2, 1)),
    );
    assert_eq!(fx, UpdateEffect::default());
    // The first sight of a room, a changed counter, a receipt, an event: each recomputes.
    assert!(classify_update(&joined_update(2, 1, vec![typing.clone()], vec![]), ME, None).row);
    assert!(classify_update(&joined_update(3, 1, vec![typing], vec![]), ME, Some((2, 1))).row);
    let fx = classify_update(
        &joined_update(2, 1, vec![receipt], vec![]),
        ME,
        Some((2, 1)),
    );
    assert!(fx.row && fx.own_receipt);
    let thread_reply = json!({"type": "m.room.message", "event_id": "$r", "sender": "@bob:hs.test",
        "origin_server_ts": 5, "content": {"msgtype": "m.text", "body": "x",
        "m.relates_to": {"rel_type": "m.thread", "event_id": "$root"}}});
    let fx = classify_update(
        &joined_update(2, 1, vec![], vec![thread_reply]),
        ME,
        Some((2, 1)),
    );
    assert!(fx.row && fx.thread_event && fx.foreign_events);
    let own = json!({"type": "m.room.message", "event_id": "$o", "sender": ME,
        "origin_server_ts": 5, "content": {"msgtype": "m.text", "body": "x"}});
    let fx = classify_update(&joined_update(2, 1, vec![], vec![own]), ME, Some((2, 1)));
    assert!(fx.row && !fx.foreign_events && !fx.thread_event);
}

fn row(id: &str, unread: u32, ts: u64) -> RoomRowVm {
    RoomRowVm {
        room_id: id.into(),
        membership: Membership::Join,
        name: id.into(),
        is_dm: false,
        is_invite: false,
        encrypted: false,
        joined_count: 3,
        invited_count: 0,
        unread,
        highlight: 0,
        preview: String::new(),
        last_ts: ts,
        inviter_id: String::new(),
        inviter_name: String::new(),
        invite_is_direct: false,
        avatar_mxc: None,
    }
}

#[test]
fn rooms_with_the_same_timestamp_keep_one_order() {
    let ids = ["!d", "!b", "!a", "!c", "!e"];
    let mut first: Vec<_> = ids.iter().map(|i| row(i, 0, 100)).collect();
    sort_rows(&mut first);
    let order: Vec<_> = first.iter().map(|r| r.room_id.as_str()).collect();
    assert_eq!(order, ["!a", "!b", "!c", "!d", "!e"]);
    // Whatever order the map yields them in, the list is the same.
    for rot in 0..ids.len() {
        let mut v: Vec<_> = ids
            .iter()
            .cycle()
            .skip(rot)
            .take(ids.len())
            .map(|i| row(i, 0, 100))
            .collect();
        v.reverse();
        sort_rows(&mut v);
        assert_eq!(
            v.iter().map(|r| r.room_id.as_str()).collect::<Vec<_>>(),
            order
        );
    }
    // Unread first, then newest, rooms without a timestamp last.
    let mut mixed = vec![
        row("!z", 0, 0),
        row("!y", 0, 50),
        row("!x", 2, 10),
        row("!w", 0, 90),
    ];
    sort_rows(&mut mixed);
    assert_eq!(
        mixed.iter().map(|r| r.room_id.as_str()).collect::<Vec<_>>(),
        ["!x", "!w", "!y", "!z"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_own_avatar_is_the_one_just_set_then_presence_then_a_room_member() {
    // No presence in this sync: the first room with our avatar answers.
    let rig = Rig::from_sync(&sync_body(false, 0, 0, json!({})), ME).await;
    let own = OwnAvatar::new();
    assert_eq!(
        own.resolve(&rig.client).await.as_deref(),
        Some("mxc://hs.test/me-in-room")
    );
    // What was just set wins at once, before the profile round-trips through /sync.
    own.set("mxc://hs.test/just-set");
    assert_eq!(
        own.resolve(&rig.client).await.as_deref(),
        Some("mxc://hs.test/just-set")
    );
    own.clear();
    assert_eq!(
        own.resolve(&rig.client).await.as_deref(),
        Some("mxc://hs.test/me-in-room")
    );
    // The presence event of our own user comes before any room.
    let mut sync = sync_body(false, 0, 0, json!({}));
    sync["presence"] = json!({"events": [{"type": "m.presence", "sender": ME,
        "content": {"presence": "online", "avatar_url": "mxc://hs.test/from-presence"}}]});
    let rig = Rig::from_sync(&sync, ME).await;
    assert_eq!(
        OwnAvatar::new().resolve(&rig.client).await.as_deref(),
        Some("mxc://hs.test/from-presence")
    );
    // Nobody has one.
    let mut sync = sync_body(false, 0, 0, json!({}));
    sync["rooms"]["join"][ROOM]["state"]["events"][1] = member(ME, "Me", None);
    let rig = Rig::from_sync(&sync, ME).await;
    assert_eq!(OwnAvatar::new().resolve(&rig.client).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_receipt_the_room_sent_is_remembered_by_the_hub_once_the_server_accepted_it() {
    let f = common::fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let room = f["room"].as_str().unwrap();
    let vm = pa_matrix_model::RoomVm::open(&rig.client, room)
        .await
        .unwrap();
    let hub = CountsHub::new(features());
    vm.set_counts(hub.clone());
    assert_eq!(hub.cleared_target(room, room), None);
    vm.send_read_now(room).await;
    let (target, _) = vm.read_target().await.expect("a newest event");
    assert_eq!(hub.cleared_target(room, room), Some(target));
    assert!(hub.take_dirty().contains(room));
}
