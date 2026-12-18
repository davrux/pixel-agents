//! "Mark all read" of the room list: one UNTHREADED read receipt per unread joined room.
//!
//! A receipt without a `thread_id` (spec v1.4, MSC3771) acknowledges everything up to its event in
//! the main timeline AND in every thread, so a room needs one request however many threads it has,
//! and a thread whose replies were never loaded is covered too. The per-room path
//! ([`RoomVm::send_read_now`](crate::model::RoomVm::send_read_now)) sends threaded receipts because
//! it reads one context at a time; this reads them all at once, which is what an unthreaded receipt
//! says. It works on rooms that are not open: everything it needs is in the event cache.
//!
//! The rooms are the ones the room list shows as unread (the caller names them), so there is one
//! notion of "unread". Port of `markAllRead` in `client/src/matrix/store.ts`.

use std::collections::HashMap;

use futures_util::StreamExt as _;
use matrix_sdk::room::Receipts;
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use matrix_sdk::ruma::events::receipt::ReceiptThread;
use matrix_sdk::ruma::{OwnedEventId, RoomId};
use matrix_sdk::{Client, Room};
use serde_json::Value;

use crate::model::counts::CountsHub;
use crate::model::events;
use crate::model::compat::unread;
use crate::model::room_list::loaded_events;

/// Rooms acknowledged at once: a long list is quick, the homeserver's rate limit is respected.
pub const MARK_ALL_PARALLEL: usize = 4;

/// The result of [`mark_all_read`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkAllOutcome {
    /// Rooms whose receipt the server accepted.
    pub marked: u32,
    /// Rooms that stay unread.
    pub failed: u32,
}

/// What a room's receipts have to point at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadTargets {
    /// The newest event of the room, main timeline and threads compared by timestamp.
    pub newest: String,
    /// The newest event of the main timeline (the fully-read marker's).
    pub main: Option<String>,
    /// The newest event of each thread, by root.
    pub threads: HashMap<String, String>,
}

/// The targets of a room's loaded events (oldest first). `None` when nothing in them can be
/// acknowledged.
pub fn read_targets(evs: &[Value]) -> Option<ReadTargets> {
    let classified = events::classify(evs);
    let main_events: Vec<_> = classified
        .iter()
        .filter(|e| e.thread_root.is_none() || e.is_thread_root)
        .cloned()
        .collect();
    let main = unread::main_read_target(&main_events).cloned();
    let mut best = main.clone();
    let mut threads = HashMap::new();
    // Every thread something in the window belongs to — named by its replies too, not only by a
    // loaded root: a thread whose root is older than the window can still hold the newest event of
    // the room, and missing it would aim the receipt below that reply and leave the thread unread.
    let roots: std::collections::BTreeSet<&str> = classified
        .iter()
        .filter_map(|e| {
            if e.is_thread_root {
                Some(e.id.as_str())
            } else {
                e.thread_root.as_deref()
            }
        })
        .collect();
    for root in roots {
        let thread: Vec<_> = classified
            .iter()
            .filter(|e| e.thread_root.as_deref() == Some(root))
            .cloned()
            .collect();
        if let Some(t) = unread::thread_read_target(root, &thread) {
            threads.insert(root.to_owned(), t.id.clone());
            if best.as_ref().is_none_or(|b| t.ts > b.ts) {
                best = Some(t.clone());
            }
        }
    }
    let newest = best?.id;
    if newest.is_empty() {
        return None;
    }
    Some(ReadTargets {
        newest,
        main: main.map(|m| m.id).filter(|id| !id.is_empty()),
        threads,
    })
}

/// Marks every room of `rooms` read, [`MARK_ALL_PARALLEL`] at a time. A room that is not joined,
/// not known or without an event to acknowledge counts as failed.
pub async fn mark_all_read(client: &Client, hub: Option<&CountsHub>, rooms: &[String]) -> MarkAllOutcome {
    let results: Vec<Option<String>> = futures_util::stream::iter(rooms.iter().cloned())
        .map(|id| async move { mark_room(client, hub, &id).await.then_some(id) })
        .buffer_unordered(MARK_ALL_PARALLEL)
        .collect()
        .await;
    let done: Vec<String> = results.into_iter().flatten().collect();
    // The server's thread counts of rooms with threads nobody loaded: ask again, now that the
    // receipts are in. Best effort.
    if let Some(hub) = hub
        && !done.is_empty()
    {
        let _ = hub.refresh(client, &done).await;
    }
    let marked = done.len() as u32;
    MarkAllOutcome {
        marked,
        failed: rooms.len() as u32 - marked,
    }
}

async fn mark_room(client: &Client, hub: Option<&CountsHub>, room_id: &str) -> bool {
    let Ok(id) = <&RoomId>::try_from(room_id) else {
        return false;
    };
    let Some(room) = client.get_room(id) else {
        return false;
    };
    let Some(targets) = read_targets(&loaded_events(&room).await.events) else {
        return false;
    };
    let Ok(newest) = targets.newest.parse::<OwnedEventId>() else {
        return false;
    };
    let receipt = room.send_single_receipt(ReceiptType::Read, ReceiptThread::Unthreaded, newest);
    // The fully-read marker is the main timeline's: it may be older than the receipt's event.
    let marker = async {
        if let Some(main) = targets.main.as_deref().and_then(|m| m.parse::<OwnedEventId>().ok()) {
            let _ = room.send_multiple_receipts(Receipts::new().fully_read_marker(main)).await;
        }
    };
    let (receipt, ()) = futures_util::future::join(receipt, marker).await;
    if receipt.is_err() {
        return false;
    }
    // The local counts, only while the acknowledged event is still the newest: a message that
    // arrived during the request is unread and keeps its count.
    if let Some(hub) = hub
        && still_newest(&room, &targets.newest).await
    {
        if let Some(main) = &targets.main {
            hub.record_read(room_id, room_id, main);
        }
        for (root, event) in &targets.threads {
            hub.record_read(room_id, root, event);
        }
    }
    true
}

async fn still_newest(room: &Room, newest: &str) -> bool {
    read_targets(&loaded_events(room).await.events).is_some_and(|t| t.newest == newest)
}
