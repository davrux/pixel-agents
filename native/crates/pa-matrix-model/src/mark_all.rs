//! "Mark all read" (MATRIX-104): one unthreaded read receipt per unread joined room.
//!
//! An unthreaded receipt (spec v1.4, MSC3771) acknowledges everything up to its event across the
//! main timeline AND every thread, so a room needs one request however many threads it has, and a
//! thread whose replies were never loaded is covered too. Works on rooms that are not open: the
//! newest event comes from the event cache, the room from `Client::get_room`.

use futures_util::StreamExt as _;
use matrix_sdk::Room;
use matrix_sdk::room::Receipts;
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use matrix_sdk::ruma::events::receipt::ReceiptThread;
use matrix_sdk::ruma::{OwnedEventId, RoomId};
use pa_matrix_session::MatrixClient;

use crate::compat::unread;
use crate::counts::CountsHub;
use crate::events;
use crate::room_list::{RoomList, loaded_events};
use crate::vm::Membership;

/// Rooms acknowledged at once (homeserver rate limits).
pub const PARALLEL: usize = 4;

/// What one run did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkAllRead {
    /// Rooms whose receipt the server accepted.
    pub marked: u32,
    /// Rooms that stay unread: the receipt failed, or the room had no event to point at.
    pub failed: u32,
}

/// The newest events of a room as a receipt sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Newest {
    /// The newest event of the main timeline and of every known thread, by timestamp.
    any: String,
    /// The main timeline's newest (the fully-read marker's target).
    main: Option<String>,
    /// The newest event of each thread, by root.
    threads: Vec<(String, String)>,
}

async fn newest(room: &Room) -> Option<Newest> {
    let loaded = loaded_events(room).await;
    let classified = events::classify(&loaded.events);
    let main_events: Vec<_> = classified
        .iter()
        .filter(|e| e.thread_root.is_none() || e.is_thread_root)
        .cloned()
        .collect();
    let main = unread::main_read_target(&main_events);
    let mut best = main.map(|e| (e.ts, e.id.clone()));
    let mut threads = Vec::new();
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
            threads.push((root.to_owned(), t.id.clone()));
            if best.as_ref().is_none_or(|(ts, _)| t.ts > *ts) {
                best = Some((t.ts, t.id.clone()));
            }
        }
    }
    Some(Newest {
        any: best?.1,
        main: main.map(|e| e.id.clone()),
        threads,
    })
}

/// One room; `true` once the server has the receipt.
async fn mark_room(client: &MatrixClient, hub: &CountsHub, room_id: &str) -> bool {
    let Ok(rid) = RoomId::parse(room_id) else {
        return false;
    };
    let Some(room) = client.sdk().get_room(&rid) else {
        return false;
    };
    let Some(target) = newest(&room).await else {
        return false;
    };
    let Ok(eid) = target.any.parse::<OwnedEventId>() else {
        return false;
    };
    if room
        .send_single_receipt(ReceiptType::Read, ReceiptThread::Unthreaded, eid)
        .await
        .is_err()
    {
        return false;
    }
    // The fully-read marker is the main timeline's: best effort, failure ignored.
    if let Some(Ok(main)) = target.main.as_deref().map(str::parse::<OwnedEventId>) {
        let _ = room
            .send_multiple_receipts(Receipts::new().fully_read_marker(main))
            .await;
    }
    // Local counts, only while the acknowledged event is still the newest: a message that arrived
    // during the request is unread and keeps its count.
    if newest(&room).await.as_ref() == Some(&target) {
        if let Some(main) = &target.main {
            hub.record_read(room_id, room_id, main);
        }
        for (root, id) in &target.threads {
            hub.record_read(room_id, root, id);
        }
    }
    true
}

/// Marks every joined room that has something unread as read, threads included.
///
/// "Unread" is the room list's own: the row's total or highlight count (threads summed in), for
/// joined rooms only. Afterwards the server's thread counts of the marked rooms are asked again
/// (matrix-sdk discards them, DEV-MXM-05), so the badge of a thread nobody loaded goes away too.
pub async fn mark_all_read(client: &MatrixClient, hub: &CountsHub) -> MarkAllRead {
    let pending: Vec<String> = RoomList::snapshot_with(client, hub)
        .await
        .into_iter()
        .filter(|r| r.membership == Membership::Join && (r.unread > 0 || r.highlight > 0))
        .map(|r| r.room_id)
        .collect();
    let results: Vec<(String, bool)> = futures_util::stream::iter(pending)
        .map(|id| async move {
            let ok = mark_room(client, hub, &id).await;
            (id, ok)
        })
        .buffer_unordered(PARALLEL)
        .collect()
        .await;
    let marked: Vec<String> = results
        .iter()
        .filter(|(_, ok)| *ok)
        .map(|(id, _)| id.clone())
        .collect();
    if !marked.is_empty() {
        let _ = hub.refresh(client.sdk(), &marked).await;
    }
    MarkAllRead {
        marked: u32::try_from(marked.len()).unwrap_or(u32::MAX),
        failed: u32::try_from(results.len() - marked.len()).unwrap_or(u32::MAX),
    }
}
