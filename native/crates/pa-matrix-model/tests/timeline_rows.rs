//! The rows of the room view and of a thread view over matrix-sdk-ui's timeline against
//! `MatrixStore.timeline()` / `threadTimeline()` / `threads()` for the same recorded `/sync`
//! (`fixtures/matrix/timeline.json`): content after edits, reactions, quotes, thread summaries,
//! what may be edited or deleted, and the diffs a view applies.
#![allow(missing_docs)]

mod common;

use std::time::Duration;

use common::{Rig, fixture};
use pa_matrix_model::{Diff, EventVm, RoomVm, RowKind, ThreadsVm};
use pa_matrix_session::ServerFeatures;
use serde_json::Value;

const ME: &str = "@me:hs.test";

fn compare_rows(label: &str, got: &[EventVm], want: &[Value]) {
    let bad = std::cell::RefCell::new(Vec::<String>::new());
    let ids = |v: Vec<String>| v.join(",");
    let got_ids: Vec<String> = got
        .iter()
        .map(|r| r.event_id.clone().unwrap_or_default())
        .collect();
    let want_ids: Vec<String> = want
        .iter()
        .map(|r| r["event_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids(got_ids), ids(want_ids), "{label}: row ids");
    for (g, w) in got.iter().zip(want) {
        let id = g.event_id.clone().unwrap_or_default();
        let check = |what: &str, a: String, b: String| {
            if a != b {
                bad.borrow_mut()
                    .push(format!("{label} {id}: {what}: native {a:?} != ts {b:?}"));
            }
        };
        check(
            "sender",
            g.sender.clone(),
            w["sender"].as_str().unwrap().to_owned(),
        );
        check("ts", g.ts.to_string(), w["origin_server_ts"].to_string());
        check(
            "redacted",
            g.redacted.to_string(),
            w["redacted"].as_bool().unwrap_or(false).to_string(),
        );
        check(
            "edited",
            g.edited.to_string(),
            w["edited"].as_bool().unwrap_or(false).to_string(),
        );
        check(
            "can_edit",
            g.can_edit.to_string(),
            w["canEdit"].as_bool().unwrap_or(false).to_string(),
        );
        check(
            "can_redact",
            g.can_redact.to_string(),
            w["canRedact"].as_bool().unwrap_or(false).to_string(),
        );
        check(
            "in_thread",
            g.in_thread.to_string(),
            w["inThread"].as_bool().unwrap_or(false).to_string(),
        );
        if let RowKind::Message {
            msgtype,
            body,
            formatted,
            ..
        } = &g.kind
            && !g.redacted
        {
            {
                check(
                    "msgtype",
                    msgtype.clone(),
                    w["content"]["msgtype"]
                        .as_str()
                        .unwrap_or("m.text")
                        .to_owned(),
                );
                check(
                    "body",
                    body.clone(),
                    w["content"]["body"].as_str().unwrap_or("").to_owned(),
                );
                check(
                    "formatted",
                    format!("{formatted:?}"),
                    format!(
                        "{:?}",
                        w["content"]["formatted_body"]
                            .as_str()
                            .filter(|_| w["content"]["format"] == "org.matrix.custom.html")
                            .map(str::to_owned)
                    ),
                );
            }
        }
        let want_reactions: Vec<(String, u64, bool, Vec<String>)> = w["reactions"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| {
                        (
                            r["key"].as_str().unwrap().to_owned(),
                            r["count"].as_u64().unwrap(),
                            r["mine"].as_bool().unwrap(),
                            r["senderNames"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|n| n.as_str().unwrap().to_owned())
                                .collect(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let got_reactions: Vec<(String, u64, bool, Vec<String>)> = g
            .reactions
            .iter()
            .map(|r| {
                (
                    r.key.clone(),
                    u64::from(r.count),
                    r.mine,
                    r.sender_names.clone(),
                )
            })
            .collect();
        check(
            "reactions",
            format!("{got_reactions:?}"),
            format!("{want_reactions:?}"),
        );
        match (&g.reply, w.get("replyTo")) {
            (None, None) => {}
            (Some(r), Some(t)) => {
                check(
                    "reply sender",
                    r.sender.clone(),
                    t["sender"].as_str().unwrap().to_owned(),
                );
                check(
                    "reply name",
                    r.sender_name.clone(),
                    t["senderName"].as_str().unwrap().to_owned(),
                );
                check(
                    "reply text",
                    r.text.clone(),
                    t["text"].as_str().unwrap().to_owned(),
                );
                check(
                    "reply missing",
                    r.missing.to_string(),
                    t["missing"].to_string(),
                );
            }
            (g, t) => bad
                .borrow_mut()
                .push(format!("{label} {id}: reply: native {g:?} != ts {t:?}")),
        }
        match (&g.thread, w.get("thread")) {
            (None, None) => {}
            (Some(t), Some(w)) => {
                check("thread count", t.count.to_string(), w["count"].to_string());
                check(
                    "thread root preview",
                    t.root_preview.clone(),
                    w["rootPreview"].as_str().unwrap().to_owned(),
                );
                check(
                    "thread root sender",
                    t.root_sender_name.clone(),
                    w["rootSenderName"].as_str().unwrap().to_owned(),
                );
                check(
                    "thread last ts",
                    t.last_ts.to_string(),
                    w["lastTs"].to_string(),
                );
                check(
                    "thread last sender",
                    t.last_sender_name.clone(),
                    w["lastSenderName"].as_str().unwrap().to_owned(),
                );
                check(
                    "thread last preview",
                    t.last_preview.clone(),
                    w["lastPreview"].as_str().unwrap().to_owned(),
                );
            }
            (g, t) => bad
                .borrow_mut()
                .push(format!("{label} {id}: thread: native {g:?} != ts {t:?}")),
        }
    }
    let bad = bad.into_inner();
    assert!(
        bad.is_empty(),
        "{} mismatches:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_room_and_thread_rows_equal_the_typescript_store() {
    let f = fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let room = f["room"].as_str().unwrap();
    let vm = RoomVm::open(&rig.client, room).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    compare_rows("room", &vm.rows(), f["rows"].as_array().unwrap());

    let root = f["root"].as_str().unwrap();
    let tvm = RoomVm::open_thread(&rig.client, room, root).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    // The root joins the rows once the thread is paginated to its start (MATRIX-51, MATRIX-80).
    assert!(tvm.paginate_back().await.unwrap());
    tokio::time::sleep(Duration::from_millis(300)).await;
    compare_rows("thread", &tvm.rows(), f["thread"].as_array().unwrap());

    // The threads list: merged from the loaded events.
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
    let want = &f["threads"][0];
    assert_eq!(list.len(), 1);
    let t = &list[0];
    assert_eq!(t.root_id, want["rootId"].as_str().unwrap());
    assert_eq!(t.count.to_string(), want["count"].to_string());
    assert_eq!(t.root_preview, want["rootPreview"].as_str().unwrap());
    assert_eq!(t.last_preview, want["lastPreview"].as_str().unwrap());
    assert_eq!(t.last_sender_name, want["lastSenderName"].as_str().unwrap());
    assert_eq!(t.last_ts.to_string(), want["lastTs"].to_string());
    // matrix-js-sdk says `participated: false` although we answered in this thread; the native list
    // counts our own replies (DEV-MXM-11).
    assert!(!want["participated"].as_bool().unwrap());
    assert!(t.participated);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_message_arrives_as_one_diff_batch() {
    let f = fixture("timeline.json");
    let rig = Rig::from_sync(&f["sync"], ME).await;
    let vm = RoomVm::open(&rig.client, f["room"].as_str().unwrap())
        .await
        .unwrap();
    let mut rx = vm.timeline();
    // First the snapshot.
    let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(first.as_slice(), [Diff::Reset(rows)] if !rows.is_empty()));
    let mut shown: Vec<EventVm> = vm.rows();
    // Sending queues a local echo: one PushBack, pending. The homeserver's answer is held back for
    // longer than this test runs, so "pending" is what the test sees and not a race it can lose:
    // with an immediate answer the row could already be the sent event (no transaction id) by the
    // time the batch was built, which failed about once in a full run on a loaded machine.
    rig.route_delayed(
        "PUT",
        r"/rooms/[^/]+/send/",
        200,
        serde_json::json!({"event_id": "$srv1"}),
        Duration::from_secs(30),
    )
    .await;
    vm.send_text("local echo", None, &[]).await.unwrap();
    let batch = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    for d in &batch {
        d.apply(&mut shown);
    }
    let echo = shown.last().unwrap();
    assert_eq!(echo.sender, ME);
    assert!(matches!(&echo.kind, RowKind::Message { body, .. } if body == "local echo"));
    // The pending state is read off the PushBack itself.
    let pushed = batch
        .iter()
        .find_map(|d| match d {
            Diff::PushBack(row) => Some(row),
            _ => None,
        })
        .expect("the echo arrives as a PushBack");
    assert!(matches!(&pushed.kind, RowKind::Message { body, .. } if body == "local echo"));
    assert!(pushed.txn_id.is_some());
}
