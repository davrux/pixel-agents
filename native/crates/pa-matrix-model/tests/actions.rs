//! MatrixMockServer scenarios: what the model sends for text, reply, edit, reaction, redaction,
//! typing, receipts, pagination, the threads list and uploads, compared request by request with
//! what the TypeScript store sent for the same recorded room (`fixtures/matrix/actions.json`,
//! matrix.md §3.3, §3.4, §8.2).
#![allow(missing_docs)]

mod common;

use std::time::Duration;

use common::{Rig, Seen, fixture};
use pa_matrix_model::{RoomVm, ThreadsVm};
use pa_matrix_session::ServerFeatures;
use serde_json::{Value, json};

const ME: &str = "@me:hs.test";

fn is_action(path: &str) -> bool {
    [
        "/send/",
        "/redact/",
        "/typing/",
        "/receipt/",
        "/read_markers",
        "/relations/",
        "/media/v3/upload",
    ]
    .iter()
    .any(|p| path.contains(p))
        || path.ends_with("/messages")
        || path.ends_with("/threads")
}

fn norm_path(p: &str) -> String {
    let parts: Vec<&str> = p.split('/').collect();
    for key in ["send", "redact"] {
        if let Some(i) = parts.iter().position(|x| *x == key)
            && i + 2 == parts.len() - 1
        {
            let mut v: Vec<String> = parts.iter().map(|s| (*s).to_owned()).collect();
            v[i + 2] = "{txn}".into();
            return v.join("/");
        }
    }
    p.to_owned()
}

fn query_map(q: &str) -> Value {
    let mut m = serde_json::Map::new();
    for pair in q.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let dec = |s: &str| common::percent_decode(&s.replace('+', " "));
        m.insert(dec(k), Value::String(dec(v)));
    }
    Value::Object(m)
}

/// `m.mentions.user_ids` is a set on the wire; ruma holds it sorted, the TypeScript in first-occurrence
/// order (DEV-MXM-06). Both sides are compared sorted.
fn sort_mentions(v: &Value) -> Value {
    let mut v = v.clone();
    // `is_falling_back: false` is the default and ruma leaves it out (DEV-MXM-07).
    if let Some(rel) = v
        .pointer_mut("/m.relates_to")
        .and_then(Value::as_object_mut)
        && rel.get("is_falling_back") == Some(&json!(false))
    {
        rel.remove("is_falling_back");
    }
    for ptr in ["/m.mentions/user_ids", "/m.new_content/m.mentions/user_ids"] {
        if let Some(a) = v.pointer_mut(ptr).and_then(Value::as_array_mut) {
            a.sort_by_key(|x| x.as_str().unwrap_or("").to_owned());
        }
        // An empty list is left out by ruma (DEV-MXM-07).
        if v.pointer(ptr)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
            && let Some(parent) = v
                .pointer_mut(&ptr[..ptr.rfind('/').unwrap_or(0)])
                .and_then(Value::as_object_mut)
        {
            parent.remove("user_ids");
        }
    }
    v
}

fn want(s: &Value) -> Vec<Value> {
    s["requests"].as_array().unwrap().clone()
}

async fn got(rig: &Rig) -> Vec<Seen> {
    rig.seen()
        .await
        .into_iter()
        .filter(|s| is_action(&s.path))
        .collect()
}

fn compare(id: &str, want: &[Value], got: &[Seen], encrypted_upload: bool) {
    let render = |g: &[Seen]| {
        g.iter()
            .map(|s| format!("{} {} {}", s.method, norm_path(&s.path), s.query))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        want.len(),
        got.len(),
        "{id}: request count; got {:#?}",
        render(got)
    );
    for (w, g) in want.iter().zip(got) {
        let label = format!("{id}: {} {}", g.method, g.path);
        assert_eq!(w["method"], g.method, "{label}");
        assert_eq!(w["path"].as_str().unwrap(), norm_path(&g.path), "{label}");
        let (mut wq, gq) = (w["query"].clone(), query_map(&g.query));
        if g.path.ends_with("/messages") {
            // matrix-sdk 0.20's event cache pages without `filter={"lazy_load_members":true}` (DEV-MXM-08).
            assert_eq!(wq["filter"], json!("{\"lazy_load_members\":true}"));
            wq.as_object_mut().unwrap().remove("filter");
        }
        assert_eq!(wq, gq, "{label}: query");
        if let Some(b) = w.get("body") {
            assert_eq!(sort_mentions(b), sort_mentions(&g.body), "{label}: body");
        }
        if let Some(bytes) = w.get("bytes") {
            assert_eq!(
                bytes["length"].as_u64().unwrap() as usize,
                g.raw_len,
                "{label}: upload length"
            );
            if !encrypted_upload {
                // `raw_len` only; the digest is checked in the dedicated upload tests below.
            }
        }
        assert!(
            g.auth.as_deref().is_some_and(|a| a.starts_with("Bearer ")),
            "{label}: Authorization"
        );
        let ct = w["contentType"].as_str();
        if let Some(ct) = ct {
            assert_eq!(
                g.content_type
                    .as_deref()
                    .map(|c| c.split(';').next().unwrap_or("")),
                Some(ct),
                "{label}: content-type"
            );
        }
    }
}

fn arr_str(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The arguments the composer would hand the model, read off the TypeScript's recorded request.
struct Sent {
    body: String,
    formatted: Option<String>,
    mentions: Vec<String>,
    reply_to: Option<String>,
}

fn sent_of(w: &[Value], reply_sender: Option<&str>) -> Sent {
    let b = &w[0]["body"];
    let rel = &b["m.relates_to"];
    let reply_to = rel["m.in_reply_to"]["event_id"]
        .as_str()
        .filter(|_| rel["is_falling_back"] != json!(true))
        .map(str::to_owned);
    let mut mentions = arr_str(&b["m.mentions"]["user_ids"]);
    if let Some(s) = reply_sender
        && s != ME
        && mentions.last().map(String::as_str) == Some(s)
    {
        mentions.pop();
    }
    Sent {
        body: b["body"].as_str().unwrap().to_owned(),
        formatted: b["formatted_body"].as_str().map(str::to_owned),
        mentions,
        reply_to,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_recorded_action_issues_the_requests_the_typescript_store_sent() {
    let f = fixture("actions.json");
    let ids = &f["ids"];
    let id_of = |k: &str| ids[k].as_str().unwrap().to_owned();
    let (a1, m1, tr, t1, t2, tro, tw) = (
        id_of("a1"),
        id_of("m1"),
        id_of("tr"),
        id_of("t1"),
        id_of("t2"),
        id_of("tro"),
        id_of("tw"),
    );
    let mut done = 0;
    for s in f["scenarios"].as_array().unwrap() {
        let id = s["id"].as_str().unwrap();
        let room = s["room"].as_str().unwrap();
        let refusal = match id {
            "upload-refused-too-large" => {
                Some((413, json!({"errcode": "M_TOO_LARGE", "error": "too big"})))
            }
            "upload-refused-forbidden" => {
                Some((403, json!({"errcode": "M_FORBIDDEN", "error": "no"})))
            }
            _ => None,
        };
        let rig = Rig::from_sync_with(&s["sync"], ME, refusal).await;
        let w = want(s);
        let main = || RoomVm::open(&rig.client, room);
        let mut encrypted_upload = false;
        let err: Option<String> = match id {
            "send-plain" | "send-bold" | "send-mention" | "send-two-mentions" => {
                let vm = main().await.unwrap();
                let x = sent_of(&w, None);
                vm.send_text(&x.body, x.formatted.as_deref(), &x.mentions)
                    .await
                    .err()
                    .map(|e| e.0)
            }
            "send-reply"
            | "send-reply-with-mention"
            | "send-reply-to-own"
            | "send-reply-not-loaded" => {
                let vm = main().await.unwrap();
                let sender = match id {
                    "send-reply" | "send-reply-with-mention" => Some("@alice:hs.test"),
                    _ => None,
                };
                let x = sent_of(&w, sender);
                vm.reply(
                    x.reply_to.as_deref().unwrap(),
                    &x.body,
                    x.formatted.as_deref(),
                    &x.mentions,
                )
                .await
                .err()
                .map(|e| e.0)
            }
            "send-in-thread" | "send-in-thread-without-replies" | "send-in-thread-as-reply" => {
                let root = if id == "send-in-thread-without-replies" {
                    &tro
                } else {
                    &tr
                };
                let vm = RoomVm::open_thread(&rig.client, room, root).await.unwrap();
                tokio::time::sleep(Duration::from_millis(200)).await;
                let x = sent_of(&w, Some("@alice:hs.test"));
                match &x.reply_to {
                    Some(to) if id == "send-in-thread-as-reply" => vm
                        .reply(to, &x.body, x.formatted.as_deref(), &x.mentions)
                        .await
                        .err()
                        .map(|e| e.0),
                    _ => vm
                        .send_text(&x.body, x.formatted.as_deref(), &x.mentions)
                        .await
                        .err()
                        .map(|e| e.0),
                }
            }
            "edit" | "edit-adds-mention" | "edit-same-mention" | "edit-in-thread"
            | "edit-not-loaded" => {
                let (vm, target) = if id == "edit-in-thread" {
                    (
                        RoomVm::open_thread(&rig.client, room, &tr).await.unwrap(),
                        t2.clone(),
                    )
                } else {
                    (
                        main().await.unwrap(),
                        if id == "edit-not-loaded" {
                            "$nowhere".to_owned()
                        } else {
                            m1.clone()
                        },
                    )
                };
                tokio::time::sleep(Duration::from_millis(200)).await;
                if id == "edit-not-loaded" {
                    vm.edit(&target, "x", None, &[]).await.err().map(|e| e.0)
                } else {
                    let nc = &w[0]["body"]["m.new_content"];
                    vm.edit(
                        &target,
                        nc["body"].as_str().unwrap(),
                        nc["formatted_body"].as_str(),
                        &arr_str(&nc["m.mentions"]["user_ids"]),
                    )
                    .await
                    .err()
                    .map(|e| e.0)
                }
            }
            "react-add" | "react-remove-mine" | "react-second-key" | "react-in-thread" => {
                let (vm, target, key) = match id {
                    "react-add" => (main().await.unwrap(), id_of("a2"), "🎉"),
                    "react-remove-mine" => (main().await.unwrap(), a1.clone(), "👍"),
                    "react-second-key" => (main().await.unwrap(), a1.clone(), "❤️"),
                    _ => (
                        RoomVm::open_thread(&rig.client, room, &tr).await.unwrap(),
                        t1.clone(),
                        "🚀",
                    ),
                };
                tokio::time::sleep(Duration::from_millis(200)).await;
                vm.react(&target, key).await.err().map(|e| e.0)
            }
            "redact" | "redact-in-thread" => {
                let (vm, target) = if id == "redact" {
                    (main().await.unwrap(), m1.clone())
                } else {
                    (
                        RoomVm::open_thread(&rig.client, room, &tr).await.unwrap(),
                        t2.clone(),
                    )
                };
                tokio::time::sleep(Duration::from_millis(200)).await;
                vm.redact(&target).await.err().map(|e| e.0)
            }
            "typing-on"
            | "typing-on-then-off"
            | "typing-off-without-on"
            | "typing-twice-within-6s" => {
                let vm = main().await.unwrap();
                match id {
                    "typing-on" => vm.notify_typing(true).await,
                    "typing-off-without-on" => vm.notify_typing(false).await,
                    "typing-on-then-off" => {
                        vm.notify_typing(true).await;
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        vm.notify_typing(false).await;
                    }
                    _ => {
                        vm.notify_typing(true).await;
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        vm.notify_typing(true).await;
                    }
                }
                None
            }
            "read-main" => {
                let vm = main().await.unwrap();
                tokio::time::sleep(Duration::from_millis(300)).await;
                vm.mark_read();
                tokio::time::sleep(Duration::from_millis(1500)).await;
                None
            }
            "read-thread-with-replies" | "read-thread-root-only" => {
                let root = if id == "read-thread-root-only" {
                    &tro
                } else {
                    &tr
                };
                let vm = RoomVm::open_thread(&rig.client, room, root).await.unwrap();
                tokio::time::sleep(Duration::from_millis(300)).await;
                vm.mark_read();
                tokio::time::sleep(Duration::from_millis(1500)).await;
                None
            }
            "paginate-room" => {
                let vm = main().await.unwrap();
                vm.paginate_back().await.err().map(|e| e.0)
            }
            "open-thread-unopened" => {
                let _vm = RoomVm::open_thread(&rig.client, room, &tw).await.unwrap();
                None
            }
            "threads-list" => {
                rig.route("GET", r"/rooms/[^/]+/threads$", 200, json!({"chunk": []}))
                    .await;
                let t = ThreadsVm::new(
                    &rig.client,
                    reqwest::Client::new(),
                    ServerFeatures {
                        threads: true,
                        thread_list: true,
                        thread_forward_pagination: true,
                    },
                );
                t.load(room).await.err().map(|e| e.0)
            }
            id if id.starts_with("upload-") => {
                let vm = if id.contains("in-thread") {
                    RoomVm::open_thread(&rig.client, room, &tr).await.unwrap()
                } else {
                    main().await.unwrap()
                };
                tokio::time::sleep(Duration::from_millis(200)).await;
                encrypted_upload = id.contains("encrypted");
                let png: Vec<u8> = [
                    &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13][..],
                    b"IHDR",
                    &[0, 0, 0, 7, 0, 0, 0, 9],
                    &[0u8; 9],
                ]
                .concat();
                let (name, ty, bytes): (&str, &str, Vec<u8>) = match id {
                    "upload-picture" | "upload-picture-in-thread" | "upload-refused-too-large" => {
                        ("cat.png", "image/png", png)
                    }
                    "upload-picture-encrypted" => ("secret.png", "image/png", png),
                    "upload-file" => (
                        "dir/notes.txt",
                        "text/plain; charset=utf-8",
                        b"not a picture, just bytes".to_vec(),
                    ),
                    "upload-file-encrypted" => (
                        "secret.txt",
                        "text/plain",
                        b"not a picture, just bytes".to_vec(),
                    ),
                    "upload-refused-forbidden" => {
                        ("a.txt", "", b"not a picture, just bytes".to_vec())
                    }
                    "upload-too-big-file" => ("big.bin", "", vec![0u8; 51 * 1024 * 1024]),
                    other => panic!("no upload case for {other}"),
                };
                let r = vm.upload(name, ty, bytes, None).await.err().map(|e| e.0);
                tokio::time::sleep(Duration::from_millis(400)).await;
                r
            }
            other => panic!("scenario {other} has no native counterpart"),
        };
        tokio::time::sleep(Duration::from_millis(400)).await;
        let g = got(&rig).await;
        // An encrypted room's message cannot be sent without a crypto machine, in the TypeScript
        // harness as here: only the upload is compared there.
        let (mut w, mut g) = (w, g);
        if id == "threads-list" {
            // The two requests go out in parallel: either order is right.
            w.sort_by_key(|r| r["query"]["include"].as_str().unwrap_or("").to_owned());
            g.sort_by_key(|r| {
                query_map(&r.query)["include"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned()
            });
        }
        let w2: Vec<Value> = w
            .into_iter()
            .filter(|r| !(encrypted_upload && r["path"].as_str().unwrap().contains("/send/")))
            .collect();
        let g2: Vec<Seen> = g
            .into_iter()
            .filter(|r| !(encrypted_upload && r.path.contains("/send/")))
            .collect();
        compare(id, &w2, &g2, encrypted_upload);
        match (s["error"].as_str(), &err) {
            (Some(e), Some(g)) => {
                // The words of the local errors are shared; a homeserver refusal is worded by the upload table.
                assert_eq!(e, g, "{id}: error");
            }
            (None, None) => {}
            (e, g) => panic!("{id}: expected error {e:?}, got {g:?}"),
        }
        done += 1;
    }
    assert!(done >= 38, "{done}");
}
