//! A second start of the application: the store on disk is opened again and a room that was read
//! before is opened. Its messages are there (MATRIX-51).
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use std::time::Duration;

use common::Rig;
use pa_matrix_model::RoomVm;
use serde_json::json;

const ME: &str = "@me:hs.test";
const ROOM: &str = "!re:hs.test";

fn sync(batch: &str, events: serde_json::Value, limited: bool) -> serde_json::Value {
    let mem = |u: &str| json!({"type": "m.room.member", "state_key": u, "sender": u, "event_id": format!("$m{u}"), "origin_server_ts": 1, "content": {"membership": "join", "displayname": u}});
    json!({
        "next_batch": batch,
        "rooms": {"join": {ROOM: {
            "summary": {"m.joined_member_count": 2, "m.invited_member_count": 0},
            "state": {"events": [mem(ME), mem("@alice:hs.test")]},
            "timeline": {"events": events, "limited": limited, "prev_batch": "p0"},
            "ephemeral": {"events": []},
            "account_data": {"events": []},
            "unread_notifications": {"notification_count": 0, "highlight_count": 0},
        }}},
        "account_data": {"events": []}, "to_device": {"events": []}, "device_lists": {"changed": [], "left": []}, "device_one_time_keys_count": {},
    })
}

fn msg(id: &str, ts: u64, body: &str) -> serde_json::Value {
    json!({"type": "m.room.message", "event_id": id, "sender": "@alice:hs.test", "origin_server_ts": ts, "content": {"msgtype": "m.text", "body": body}})
}

fn ids(vm: &RoomVm) -> Vec<String> {
    vm.rows()
        .iter()
        .filter_map(|r| r.event_id.clone())
        .collect()
}

async fn wait_for(vm: &RoomVm, what: &str, done: impl Fn(&RoomVm) -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while !done(vm) {
        assert!(
            std::time::Instant::now() < end,
            "{what}: rows {:?}",
            ids(vm)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The order the application runs in at a restart: the room that was open is opened again from
/// the store at once, and the first `/sync` answers later. That sync is limited (the client was
/// away), which empties the timeline of the open room. One page has to come back by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_room_emptied_by_the_first_sync_after_a_restart_loads_a_page_again() {
    let dir = std::env::temp_dir().join(format!("pa-mxm-reopen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // First run: three messages arrive, the room is read, the application is closed.
    {
        let first = sync(
            "s1",
            json!([
                msg("$1", 10, "one"),
                msg("$2", 11, "two"),
                msg("$3", 12, "three")
            ]),
            true,
        );
        let rig = Rig::from_sync_stored(&first, ME, None, Some(&dir), true).await;
        let vm = RoomVm::open(&rig.client, ROOM).await.unwrap();
        wait_for(&vm, "the first run shows its messages", |v| {
            ids(v).len() == 3
        })
        .await;
        vm.close().await;
    }

    // Second run. Nothing has been synced yet: the room opens with what the store holds.
    let second = sync("s2", json!([]), true);
    let rig = Rig::from_sync_stored(&second, ME, None, Some(&dir), false).await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/rooms/[^/]+/messages$"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "chunk": [msg("$3", 12, "three"), msg("$2", 11, "two"), msg("$1", 10, "one")],
            "start": "p0", "end": "p-older"
        })))
        .with_priority(1)
        .mount(rig.server.server())
        .await;
    let vm = RoomVm::open(&rig.client, ROOM).await.unwrap();
    assert_eq!(
        ids(&vm),
        ["$1", "$2", "$3"],
        "from the store, before any sync"
    );
    // What the host does on opening: nothing to load, the room is not short.
    vm.load_first_page_if_short().await;
    assert!(rig.seen_matching("/messages").await.is_empty());

    // The first sync of this run: limited, and nothing new in it.
    rig.client
        .sdk()
        .sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .unwrap();
    // The messages are back without anybody pressing `Load earlier messages`: a page is asked
    // for (first, so that the rows counted below are the new ones and not the ones on their way
    // out), and it lands.
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while rig.seen_matching("/messages").await.is_empty() {
        assert!(
            std::time::Instant::now() < end,
            "no page was asked for: rows {:?}",
            ids(&vm)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    wait_for(&vm, "the page lands", |v| ids(v).len() == 3).await;
    assert_eq!(ids(&vm), ["$1", "$2", "$3"]);
    assert_eq!(
        rig.seen_matching("/messages").await.len(),
        1,
        "one page, once"
    );
    let (loading, at_start, error) = vm.pagination();
    assert!(!loading && !at_start && error.is_empty(), "{error}");

    vm.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}
