//! Receipts and unread counts against matrix-js-sdk 42.2 (`fixtures/matrix/unread.json`): the thread
//! a receipt is filed under, `hasUserReadEvent`, the client-side recount after decryption, the room
//! badge sum and the receipt targets of the store.
#![allow(missing_docs)]

mod common;

use std::collections::HashMap;

use common::fixture;
use pa_matrix_model::compat::unread::{
    self, Counts, PushOutcome, ReceiptModel, ReceiptThreadId, RoomCounts, TimelineEvent,
    thread_id_for_receipt,
};
use serde_json::Value;

fn counts_of(v: &Value) -> RoomCounts {
    let c = |x: &Value| Counts {
        total: x["total"].as_u64().unwrap() as u32,
        highlight: x["highlight"].as_u64().unwrap() as u32,
    };
    RoomCounts {
        room: c(&v["room"]),
        threads: v["threads"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, x)| (k.clone(), c(x)))
            .collect(),
    }
}

#[test]
fn receipts_recount_and_targets_equal_the_js_sdk() {
    let f = fixture("unread.json");
    let own = f["scenarios"][0]["own"].as_str().unwrap().to_owned();
    for s in f["scenarios"].as_array().unwrap() {
        let id = s["id"].as_str().unwrap();
        let events: Vec<(TimelineEvent, PushOutcome, &Value)> = s["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    TimelineEvent {
                        id: e["id"].as_str().unwrap().to_owned(),
                        sender: e["sender"].as_str().unwrap().to_owned(),
                        thread_root: e["threadRoot"].as_str().map(str::to_owned),
                        is_thread_root: e["isThreadRoot"].as_bool().unwrap(),
                        rel_type: e["relType"].as_str().map(str::to_owned),
                        rel_event_id: e["relEventId"].as_str().map(str::to_owned),
                        ts: e["ts"].as_u64().unwrap(),
                    },
                    PushOutcome {
                        notify: e["push"]["notify"].as_bool().unwrap(),
                        highlight: e["push"]["highlight"].as_bool().unwrap(),
                    },
                    e,
                )
            })
            .collect();
        let by_id: HashMap<&str, &TimelineEvent> =
            events.iter().map(|(e, _, _)| (e.id.as_str(), e)).collect();
        let mut model = ReceiptModel {
            main: s["main"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| by_id[i.as_str().unwrap()].clone())
                .collect(),
            threads: s["threads"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(root, ids)| {
                    (
                        root.clone(),
                        ids.as_array()
                            .unwrap()
                            .iter()
                            .map(|i| by_id[i.as_str().unwrap()].clone())
                            .collect(),
                    )
                })
                .collect(),
            ..Default::default()
        };
        for r in s["receipts"].as_array().unwrap() {
            model.add_receipt(
                &own,
                r["user"].as_str().unwrap(),
                r["event"].as_str().unwrap(),
                r["thread"].as_str(),
                r["ts"].as_u64().unwrap(),
            );
        }

        for (e, _, raw) in &events {
            let want = raw["receiptThread"].as_str().unwrap();
            let got = thread_id_for_receipt(e);
            assert_eq!(got.as_str(), want, "{id}: thread id for {}", e.id);
            assert_eq!(matches!(got, ReceiptThreadId::Main), want == "main");
            assert_eq!(
                model.has_user_read_event(&own, &e.id),
                raw["read"].as_bool().unwrap(),
                "{id}: has_user_read_event {}",
                e.id
            );
        }

        // The recount, in the order the events were walked.
        let mut counts = RoomCounts::default();
        let run: Vec<(TimelineEvent, PushOutcome)> =
            events.iter().map(|(e, p, _)| (e.clone(), *p)).collect();
        unread::unread_count(&model, &own, &run, &mut counts);
        counts.threads.retain(|_, c| *c != Counts::default());
        assert_eq!(
            counts,
            counts_of(&s["recount"]),
            "{id}: recount after decryption"
        );

        // The room badge: the room's own count plus every thread's.
        let from_sync = counts_of(&s["fromSync"]);
        let badge = unread::badge(&from_sync);
        assert_eq!(
            u64::from(badge.total),
            s["sums"]["total"].as_u64().unwrap(),
            "{id}: total"
        );
        assert_eq!(
            u64::from(badge.highlight),
            s["sums"]["highlight"].as_u64().unwrap(),
            "{id}: highlight"
        );
        assert_eq!(
            u64::from(badge.total),
            s["rowUnread"].as_u64().unwrap(),
            "{id}: row badge"
        );
        assert_eq!(
            u64::from(from_sync.room.total),
            s["sums"]["roomTotal"].as_u64().unwrap(),
            "{id}: room total"
        );

        // Receipt targets.
        assert_eq!(
            unread::main_read_target(&model.main).map(|e| e.id.as_str()),
            s["targets"]["main"].as_str(),
            "{id}: main target"
        );
        for (root, list) in &model.threads {
            assert_eq!(
                unread::thread_read_target(root, list).map(|e| e.id.as_str()),
                s["targets"]["threads"][root.as_str()].as_str(),
                "{id}: target of thread {root}"
            );
        }
    }
}
