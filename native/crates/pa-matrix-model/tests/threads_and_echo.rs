//! The threads list requests (MATRIX-82), local echo failure and retry (MATRIX-55), the typing strip
//! (MATRIX-54) and the live room list (MATRIX-36, coalescing), against a mock homeserver.
#![allow(missing_docs)]

mod common;

use std::time::Duration;

use common::{Rig, fixture};
use matrix_sdk::ruma::room_id;
use matrix_sdk_test::{JoinedRoomBuilder, event_factory::EventFactory};
use pa_matrix_model::{RoomList, RoomVm, SendState, ThreadsVm};
use pa_matrix_session::ServerFeatures;
use serde_json::json;
use wiremock::matchers::{method, path_regex, query_param};
use wiremock::{Mock, ResponseTemplate};

const ME: &str = "@me:hs.test";

fn threads_body() -> serde_json::Value {
    json!({"chunk": [
        {"type": "m.room.message", "event_id": "$old", "sender": "@alice:hs.test", "origin_server_ts": 1000,
         "content": {"msgtype": "m.text", "body": "older root"},
         "unsigned": {"m.relations": {"m.thread": {"count": 2, "current_user_participated": false,
            "latest_event": {"type": "m.room.message", "event_id": "$oldr", "sender": "@alice:hs.test", "origin_server_ts": 2000, "content": {"msgtype": "m.text", "body": "old reply"}}}}}},
        {"type": "m.room.message", "event_id": "$new", "sender": "@Bob:hs.test", "origin_server_ts": 3000,
         "content": {"msgtype": "m.text", "body": "newer root"},
         "unsigned": {"m.relations": {"m.thread": {"count": 5, "current_user_participated": true,
            "latest_event": {"type": "m.room.message", "event_id": "$newr", "sender": "@me:hs.test", "origin_server_ts": 4000, "content": {"msgtype": "m.text", "body": "new reply"}}}}}}
    ]})
}

#[tokio::test(flavor = "multi_thread")]
async fn the_threads_list_asks_once_per_room_and_orders_newest_first() {
    let f = fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let room = f["room"].as_str().unwrap();
    // The two parallel requests answer with the same page for `all`; `participated` has only ours.
    let mine = json!({"chunk": [threads_body()["chunk"][1].clone()]});
    Mock::given(method("GET"))
        .and(path_regex(r"/threads$"))
        .and(query_param("include", "participated"))
        .respond_with(ResponseTemplate::new(200).set_body_json(mine))
        .mount(rig.server.server())
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"/threads$"))
        .and(query_param("include", "all"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_body()))
        .mount(rig.server.server())
        .await;
    let base = rig.server.server().uri();
    let client = pa_matrix_session::MatrixClient::from_parts(
        rig.client.sdk().clone(),
        "tester",
        &base,
        std::sync::Arc::new(pa_matrix_session::SdkNames),
    );
    let t = ThreadsVm::new(
        &client,
        reqwest::Client::new(),
        ServerFeatures {
            threads: true,
            thread_list: true,
            thread_forward_pagination: true,
        },
    );
    t.load(room).await.unwrap();
    let n = rig.seen_matching("/threads").await.len();
    assert_eq!(n, 2, "two requests in parallel");
    // Reopening the list (and another room's list in between) asks nothing more.
    t.load(room).await.unwrap();
    t.load("!other:hs.test").await.unwrap_or(());
    assert_eq!(rig.seen_matching(&format!("{room}/threads")).await.len(), 2);
    let sdk_room = rig
        .client
        .sdk()
        .get_room(<&matrix_sdk::ruma::RoomId>::try_from(room).unwrap())
        .unwrap();
    let list = t.threads(&sdk_room).await;
    let ids: Vec<&str> = list.iter().map(|x| x.root_id.as_str()).collect();
    // The loaded root (activity in 2023) and both fetched ones, newest activity first.
    assert_eq!(ids, vec![f["root"].as_str().unwrap(), "$new", "$old"]);
    let new = &list[1];
    assert_eq!(new.count, 5);
    assert_eq!(new.root_preview, "newer root");
    assert_eq!(new.last_preview, "new reply");
    assert!(new.participated);
    assert_eq!(new.root_sender_name, "Bob");
    assert_eq!(list[2].last_ts, 2000);
    assert!(!list[2].participated);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_threads_fetch_is_retried_and_no_support_means_no_request() {
    let f = fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let room = f["room"].as_str().unwrap();
    Mock::given(method("GET"))
        .and(path_regex(r"/threads$"))
        .respond_with(
            ResponseTemplate::new(500)
                .set_body_json(json!({"errcode": "M_UNKNOWN", "error": "kaput"})),
        )
        .up_to_n_times(2)
        .mount(rig.server.server())
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"/threads$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"chunk": []})))
        .mount(rig.server.server())
        .await;
    let base = rig.server.server().uri();
    let client = pa_matrix_session::MatrixClient::from_parts(
        rig.client.sdk().clone(),
        "tester",
        &base,
        std::sync::Arc::new(pa_matrix_session::SdkNames),
    );
    let t = ThreadsVm::new(
        &client,
        reqwest::Client::new(),
        ServerFeatures {
            threads: true,
            thread_list: true,
            thread_forward_pagination: true,
        },
    );
    assert_eq!(t.load(room).await.unwrap_err().0, "kaput");
    assert_eq!(t.status().1, "kaput");
    // The next opening asks again, and succeeds (the route's two refusals are used up).
    assert!(t.load(room).await.is_ok());
    assert!(t.status().1.is_empty());
    // And then no more requests for this room, this run.
    let n = rig.seen_matching("/threads").await.len();
    t.load(room).await.unwrap();
    assert_eq!(rig.seen_matching("/threads").await.len(), n);
    // Without thread support nothing is asked.
    let before = rig.seen().await.len();
    let none = ThreadsVm::new(&client, reqwest::Client::new(), ServerFeatures::default());
    none.load("!r:hs.test").await.unwrap();
    assert_eq!(rig.seen().await.len(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_list_support_a_filter_and_one_messages_sweep_are_sent() {
    let f = fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let room = f["room"].as_str().unwrap();
    Mock::given(method("POST"))
        .and(path_regex(r"/filter$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"filter_id": "77"})))
        .mount(rig.server.server())
        .await;
    let base = rig.server.server().uri();
    let client = pa_matrix_session::MatrixClient::from_parts(
        rig.client.sdk().clone(),
        "tester",
        &base,
        std::sync::Arc::new(pa_matrix_session::SdkNames),
    );
    let t = ThreadsVm::new(
        &client,
        reqwest::Client::new(),
        ServerFeatures {
            threads: true,
            thread_list: false,
            thread_forward_pagination: false,
        },
    );
    t.load(room).await.unwrap();
    let seen = rig.seen().await;
    // `All` and `My`, one `POST /user/{me}/filter` each (room.js:399), the way the SDK creates both
    // when it enables threads.
    let filters: Vec<_> = seen
        .iter()
        .filter(|s| {
            s.path.ends_with("/filter") && s.method == "POST" && s.body.get("room").is_some()
        })
        .collect();
    assert_eq!(filters.len(), 2, "{filters:?}");
    assert!(
        filters.iter().any(
            |f| f.body == json!({"room": {"timeline": {"related_by_rel_types": ["m.thread"]}}})
        )
    );
    assert!(filters.iter().any(|f| f.body
        == json!({"room": {"timeline": {"related_by_rel_types": ["m.thread"],
                                         "related_by_senders": [ME]}}})));
    let msgs = seen
        .iter()
        .find(|s| s.path.ends_with("/messages") && s.query.contains("filter=77"))
        .expect("messages sweep");
    assert!(msgs.query.contains("limit=9007199254740991") && msgs.query.contains("dir=b"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_send_is_a_failed_echo_and_retry_sends_the_same_transaction() {
    let rig = Rig::new().await;
    Mock::given(method("PUT"))
        .and(path_regex(r"/send/m\.room\.message/"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"errcode": "M_FORBIDDEN", "error": "no"})),
        )
        .up_to_n_times(1)
        .mount(rig.server.server())
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(r"/send/m\.room\.message/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"event_id": "$ok"})))
        .mount(rig.server.server())
        .await;
    let vm = RoomVm::open(&rig.client, rig.room_id.as_str())
        .await
        .unwrap();
    vm.send_text("will fail once", None, &[]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let rows = vm.rows();
    let echo = rows.last().unwrap();
    assert!(matches!(echo.echo, SendState::Failed(_)), "{:?}", echo.echo);
    let txn = echo.txn_id.clone().unwrap();
    vm.retry(&txn).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let sends = rig.seen_matching("/send/m.room.message/").await;
    assert_eq!(sends.len(), 2);
    assert_eq!(sends[0].path, sends[1].path, "the same transaction id");
    let rows = vm.rows();
    assert!(rows.iter().any(|r| r.event_id.as_deref() == Some("$ok")
        || matches!(r.echo, SendState::Sending | SendState::Sent)));
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_names_are_the_others_with_disambiguated_names() {
    let f = fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let vm = RoomVm::open(&rig.client, f["room"].as_str().unwrap())
        .await
        .unwrap();
    let users: Vec<matrix_sdk::ruma::OwnedUserId> =
        ["@me:hs.test", "@Bob:hs.test", "@alice:hs.test"]
            .iter()
            .map(|u| u.parse().unwrap())
            .collect();
    assert_eq!(
        vm.typing_names(&users).await,
        vec!["Bob".to_owned(), "Alice".to_owned()]
    );
    use pa_matrix_model::content::typing_line;
    assert_eq!(typing_line(&[]), None);
    assert_eq!(typing_line(&["A".into()]).as_deref(), Some("A is typing…"));
    assert_eq!(
        typing_line(&["A".into(), "B".into()]).as_deref(),
        Some("A and B are typing…")
    );
    assert_eq!(
        typing_line(&["A".into(), "B".into(), "C".into()]).as_deref(),
        Some("3 people are typing…")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_live_room_list_updates_once_per_tick() {
    let rig = Rig::new().await;
    let mut rx = RoomList::subscribe(&rig.client);
    let first = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].preview, "");
    let f = EventFactory::new()
        .room(room_id!("!room:localhost"))
        .sender(matrix_sdk::ruma::user_id!("@alice:localhost"));
    rig.server
        .mock_sync()
        .ok_and_run(&rig.client.sdk().clone(), |b| {
            b.add_joined_room(
                JoinedRoomBuilder::new(room_id!("!room:localhost"))
                    .add_timeline_event(
                        f.text_msg("first")
                            .event_id(matrix_sdk::ruma::event_id!("$m1")),
                    )
                    .add_timeline_event(
                        f.text_msg("second")
                            .event_id(matrix_sdk::ruma::event_id!("$m2")),
                    ),
            );
        })
        .await;
    // One list for the whole sync, with the newest message previewed.
    let mut last = None;
    let mut lists = 0;
    while let Ok(Some(l)) = tokio::time::timeout(Duration::from_millis(600), rx.recv()).await {
        lists += 1;
        last = Some(l);
    }
    let last = last.expect("a list after the sync");
    assert_eq!(last[0].preview, "second");
    assert!(lists <= 2, "{lists} lists for one sync");
}

#[tokio::test(flavor = "multi_thread")]
async fn thread_unread_is_recounted_from_receipts_and_push_rules_into_the_badge() {
    // matrix-sdk 0.20 drops `unread_thread_notifications` (DEV-MXM-05): a thread's unread count is
    // recounted from the loaded events, our receipts and the account's push rules.
    let room = "!tu:hs.test";
    let ev = |id: &str, sender: &str, ts: u64, content: serde_json::Value| json!({"type": "m.room.message", "event_id": id, "sender": sender, "origin_server_ts": ts, "content": content});
    let mem = |u: &str, name: &str| json!({"type": "m.room.member", "state_key": u, "sender": u, "event_id": format!("$m{u}"), "origin_server_ts": 1, "content": {"membership": "join", "displayname": name}});
    let sync = json!({
        "next_batch": "s1",
        "rooms": {"join": {room: {
            "summary": {"m.joined_member_count": 3, "m.invited_member_count": 0, "m.heroes": ["@alice:hs.test", "@bob:hs.test"]},
            "state": {"events": [mem(ME, "Me"), mem("@alice:hs.test", "Alice"), mem("@bob:hs.test", "Bob")]},
            "timeline": {"events": [
                ev("$root", "@alice:hs.test", 10, json!({"msgtype": "m.text", "body": "root"})),
                ev("$r1", "@alice:hs.test", 11, json!({"msgtype": "m.text", "body": "one", "m.relates_to": {"rel_type": "m.thread", "event_id": "$root"}})),
                ev("$r2", "@bob:hs.test", 12, json!({"msgtype": "m.text", "body": "two for me", "m.mentions": {"user_ids": [ME]}, "m.relates_to": {"rel_type": "m.thread", "event_id": "$root"}})),
                ev("$r3", "@bob:hs.test", 13, json!({"msgtype": "m.text", "body": "three", "m.relates_to": {"rel_type": "m.thread", "event_id": "$root"}})),
            ], "limited": false},
            "ephemeral": {"events": [{"type": "m.receipt", "content": {"$r1": {"m.read": {ME: {"ts": 5, "thread_id": "$root"}}}}}]},
            "account_data": {"events": []},
            "unread_notifications": {"notification_count": 0, "highlight_count": 0},
        }}},
        "account_data": {"events": []}, "to_device": {"events": []}, "device_lists": {"changed": [], "left": []}, "device_one_time_keys_count": {},
    });
    let rig = Rig::from_sync(&sync, ME).await;
    let rows = RoomList::snapshot(&rig.client).await;
    let r = rows.iter().find(|r| r.room_id == room).unwrap();
    // Two replies after our receipt, both notify; the first mentions us.
    assert_eq!(r.unread, 2, "{r:?}");
    assert_eq!(r.highlight, 1, "{r:?}");
    assert_eq!(r.preview, "🧵 three");
    let threads = ThreadsVm::new(
        &rig.client,
        reqwest::Client::new(),
        ServerFeatures::default(),
    );
    let sdk_room = rig
        .client
        .sdk()
        .get_room(<&matrix_sdk::ruma::RoomId>::try_from(room).unwrap())
        .unwrap();
    let list = threads.threads(&sdk_room).await;
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].unread, list[0].highlight, list[0].count),
        (2, 1, 3)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_encrypted_upload_decrypts_with_the_key_in_the_event() {
    use pa_matrix_model::attach::{self, EncryptedFile};
    let f = fixture("actions.json");
    let enc_room = f["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "upload-picture-encrypted")
        .unwrap();
    let rig = Rig::from_sync(&enc_room["sync"], ME).await;
    let vm = RoomVm::open(&rig.client, enc_room["room"].as_str().unwrap())
        .await
        .unwrap();
    let png: Vec<u8> = [
        &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13][..],
        b"IHDR",
        &[0, 0, 0, 7, 0, 0, 0, 9],
        &[0u8; 9],
    ]
    .concat();
    let seen_progress = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u32>::new()));
    let sp = seen_progress.clone();
    vm.upload(
        "secret.png",
        "image/png",
        png.clone(),
        Some(std::sync::Arc::new(move |p| sp.lock().unwrap().push(p))),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    // The upload carried ciphertext of the same length, as octet-stream, without a filename.
    let up = rig.seen_matching("/media/v3/upload").await.pop().unwrap();
    assert_eq!(up.content_type.as_deref(), Some("application/octet-stream"));
    assert!(!up.query.contains("filename"));
    assert_ne!(up.raw, png);
    // The local echo is an `m.image` whose `file` opens that ciphertext.
    let rows = vm.rows();
    let image = rows
        .iter()
        .rev()
        .find_map(|r| match &r.kind {
            pa_matrix_model::RowKind::Message { image: Some(i), .. } => Some(i.clone()),
            _ => None,
        })
        .expect("the echo of the picture");
    let file: EncryptedFile = image
        .file
        .clone()
        .expect("an encrypted picture has a `file`");
    assert!(image.url.is_none());
    assert_eq!(file.url, "mxc://hs.test/uploaded");
    assert_eq!(file.v, "v2");
    assert_eq!(attach::decrypt_attachment(&up.raw, &file).unwrap(), png);
    assert_eq!((image.w, image.h), (Some(7.0), Some(9.0)));
    // The progress callback is wired to the transport's counter; a small body may finish in one step.
    assert!(seen_progress.lock().unwrap().iter().all(|p| *p <= 100));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_filter_the_server_refuses_fails_the_load_instead_of_sweeping_with_an_empty_id() {
    let f = fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let room = f["room"].as_str().unwrap();
    Mock::given(method("POST"))
        .and(path_regex(r"/filter$"))
        .respond_with(
            ResponseTemplate::new(500)
                .set_body_json(json!({"errcode": "M_UNKNOWN", "error": "no filters today"})),
        )
        .mount(rig.server.server())
        .await;
    let client = pa_matrix_session::MatrixClient::from_parts(
        rig.client.sdk().clone(),
        "tester",
        &rig.server.server().uri(),
        std::sync::Arc::new(pa_matrix_session::SdkNames),
    );
    let t = ThreadsVm::new(
        &client,
        reqwest::Client::new(),
        ServerFeatures {
            threads: true,
            thread_list: false,
            thread_forward_pagination: false,
        },
    );
    let err = t.load(room).await.unwrap_err();
    assert_eq!(err.0, "no filters today");
    assert!(
        rig.seen()
            .await
            .iter()
            .all(|s| !(s.path.ends_with("/messages") && s.query.contains("filter="))),
        "no sweep without a filter id"
    );
    assert_eq!(t.status().1, "no filters today");
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_progress_only_ever_rises_and_ends_at_a_hundred() {
    let f = fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let vm = RoomVm::open(&rig.client, f["room"].as_str().unwrap())
        .await
        .unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u32>::new()));
    let sp = seen.clone();
    vm.upload(
        "big.bin",
        "application/octet-stream",
        vec![1u8; 3 << 20],
        Some(std::sync::Arc::new(move |p| sp.lock().unwrap().push(p))),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let v = seen.lock().unwrap().clone();
    assert!(!v.is_empty(), "the progress callback was never called");
    assert!(v.windows(2).all(|w| w[0] <= w[1]), "{v:?}");
    assert!(v.iter().all(|p| *p <= 100), "{v:?}");
    assert_eq!(*v.last().unwrap(), 100, "{v:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_room_knows_its_members_pictures_also_of_somebody_who_left() {
    // MATRIX-44: the picture beside a message is the one THIS room knows for its sender
    // (`room.getMember(id).getMxcAvatarUrl()`), and a message outlives its sender's membership.
    let room = "!av:hs.test";
    let mem = |u: &str, membership: &str, avatar: Option<&str>| {
        let mut content = json!({"membership": membership, "displayname": u});
        if let Some(a) = avatar {
            content["avatar_url"] = json!(a);
        }
        json!({"type": "m.room.member", "state_key": u, "sender": u, "event_id": format!("$m{u}"), "origin_server_ts": 1, "content": content})
    };
    let sync = json!({
        "next_batch": "s1",
        "rooms": {"join": {room: {
            "summary": {"m.joined_member_count": 3, "m.invited_member_count": 0},
            "state": {"events": [
                mem(ME, "join", Some("mxc://hs.test/me")),
                mem("@alice:hs.test", "join", Some("mxc://hs.test/alice")),
                mem("@bob:hs.test", "join", None),
                mem("@gone:hs.test", "leave", Some("mxc://hs.test/gone")),
            ]},
            "timeline": {"events": [
                {"type": "m.room.message", "event_id": "$a", "sender": "@gone:hs.test", "origin_server_ts": 10, "content": {"msgtype": "m.text", "body": "bye"}},
                {"type": "m.room.message", "event_id": "$b", "sender": "@alice:hs.test", "origin_server_ts": 11, "content": {"msgtype": "m.text", "body": "hi"}},
            ], "limited": false},
            "ephemeral": {"events": [{"type": "m.receipt", "content": {"$b": {"m.read": {"@alice:hs.test": {"ts": 12}}}}}]},
            "account_data": {"events": []},
            "unread_notifications": {"notification_count": 0, "highlight_count": 0},
        }}},
        "account_data": {"events": []}, "to_device": {"events": []}, "device_lists": {"changed": [], "left": []}, "device_one_time_keys_count": {},
    });
    let rig = Rig::from_sync(&sync, ME).await;
    let vm = RoomVm::open(&rig.client, room).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;

    let people = vm.people().await;
    let pic = |u: &str| people.avatars.get(u).map(String::as_str);
    assert_eq!(pic(ME), Some("mxc://hs.test/me"));
    assert_eq!(pic("@alice:hs.test"), Some("mxc://hs.test/alice"));
    assert_eq!(pic("@bob:hs.test"), None, "no picture, so no entry");
    assert_eq!(pic("@gone:hs.test"), Some("mxc://hs.test/gone"));
    // The readers still count joined members only, and `readers()` is the same answer.
    let on_b: Vec<&str> = people.readers["$b"]
        .iter()
        .map(|r| r.user_id.as_str())
        .collect();
    assert_eq!(on_b, ["@alice:hs.test"]);
    assert_eq!(vm.readers().await, people.readers);

    // The stream delivers the same, first thing.
    let mut stream = vm.people_stream();
    let first = tokio::time::timeout(Duration::from_secs(5), stream.recv())
        .await
        .expect("a first answer")
        .expect("the stream is open");
    assert_eq!(first.avatars, people.avatars);
}
