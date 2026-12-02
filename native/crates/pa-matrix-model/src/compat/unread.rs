//! Read receipts, receipt targets and unread counts as matrix-js-sdk 42.2 and the TypeScript store
//! compute them (MATRIX-45, MATRIX-53, MATRIX-83; matrix.md §4.8): `threadIdForReceipt`,
//! `RoomReceipts.hasUserReadEvent`, `fixNotificationCountOnDecryption`, the room/thread count sums
//! and the receipt target of a room or a thread.

use std::collections::HashMap;

/// The thread a receipt is filed under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiptThreadId {
    /// `thread_id: "main"`.
    Main,
    /// `thread_id: "<root event id>"`.
    Thread(String),
}

impl ReceiptThreadId {
    /// The wire value.
    pub fn as_str(&self) -> &str {
        match self {
            ReceiptThreadId::Main => "main",
            ReceiptThreadId::Thread(id) => id,
        }
    }
}

/// An event as the receipt logic sees it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimelineEvent {
    /// Event id.
    pub id: String,
    /// Sender.
    pub sender: String,
    /// `MatrixEvent.threadRootId`: the thread root this event belongs to, a root's own id for the
    /// root, `None` outside any thread.
    pub thread_root: Option<String>,
    /// Whether this event is the root of its thread.
    pub is_thread_root: bool,
    /// `m.relates_to.rel_type`, when the event has a relation.
    pub rel_type: Option<String>,
    /// `m.relates_to.event_id`, when the event has a relation.
    pub rel_event_id: Option<String>,
    /// `origin_server_ts`.
    pub ts: u64,
}

/// `inMainTimelineForReceipt`.
pub fn in_main_timeline_for_receipt(e: &TimelineEvent) -> bool {
    let Some(root) = &e.thread_root else {
        return true;
    };
    if e.is_thread_root {
        return true;
    }
    if e.rel_type.is_none() {
        return true;
    }
    if e.rel_type.as_deref() == Some("m.thread") {
        return false;
    }
    e.rel_event_id.as_ref() == Some(root)
}

/// `threadIdForReceipt` (SDK client.js:6986): `main` for anything that lives in the main timeline
/// (a thread root, a relation to the root, a non-threaded event), else the event's thread root.
pub fn thread_id_for_receipt(e: &TimelineEvent) -> ReceiptThreadId {
    if in_main_timeline_for_receipt(e) {
        ReceiptThreadId::Main
    } else {
        ReceiptThreadId::Thread(e.thread_root.clone().unwrap_or_default())
    }
}

/// A notification count pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// `NotificationCountType.Total`.
    pub total: u32,
    /// `NotificationCountType.Highlight`.
    pub highlight: u32,
}

/// What the account's push rules say about one event (`getPushActionsForEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PushOutcome {
    /// `actions.notify`.
    pub notify: bool,
    /// `actions.tweaks.highlight`.
    pub highlight: bool,
}

/// What the room knows about order and receipts: the main live timeline, each thread's events, and
/// the newest receipt of every user.
#[derive(Debug, Clone, Default)]
pub struct ReceiptModel {
    /// The room's live timeline, oldest first.
    pub main: Vec<TimelineEvent>,
    /// Each thread's events by root id, oldest first.
    pub threads: HashMap<String, Vec<TimelineEvent>>,
    /// The newest unthreaded receipt per user.
    pub unthreaded: HashMap<String, String>,
    /// The newest threaded receipt per (thread id, user).
    pub threaded: HashMap<(String, String), String>,
    /// `Room.oldestThreadedReceiptTs`: the timestamp of our own oldest receipt that names a thread
    /// other than `main`; `None` is JavaScript's `Infinity`.
    pub own_oldest_threaded_receipt_ts: Option<u64>,
    /// `Room.getLastUnthreadedReceiptFor(me)?.ts`.
    pub own_unthreaded_receipt_ts: Option<u64>,
}

impl ReceiptModel {
    fn find(&self, id: &str) -> Option<&TimelineEvent> {
        self.main
            .iter()
            .find(|e| e.id == id)
            .or_else(|| self.threads.values().flatten().find(|e| e.id == id))
    }

    /// `room.compareEventOrdering(a, b) >= 0`: `a` is the same event as `b` or after it in one
    /// timeline; `false` when the two are not in a common timeline.
    fn is_after_or_same(&self, a: &str, b: &str) -> bool {
        let lists = std::iter::once(&self.main).chain(self.threads.values());
        for list in lists {
            let (ia, ib) = (
                list.iter().position(|e| e.id == a),
                list.iter().position(|e| e.id == b),
            );
            if let (Some(ia), Some(ib)) = (ia, ib) {
                return ia >= ib;
            }
        }
        false
    }

    fn user_sent_latest_event_in(&self, thread: &ReceiptThreadId, user: &str) -> bool {
        let list = match thread {
            ReceiptThreadId::Main => Some(&self.main),
            ReceiptThreadId::Thread(id) => self.threads.get(id),
        };
        list.and_then(|l| l.last())
            .is_some_and(|e| e.sender == user)
    }

    /// Records a receipt the way the room does: the newest per user and thread, our own oldest
    /// threaded timestamp and our newest unthreaded timestamp.
    pub fn add_receipt(
        &mut self,
        own_user: &str,
        user: &str,
        event: &str,
        thread: Option<&str>,
        ts: u64,
    ) {
        match thread {
            None => {
                self.unthreaded.insert(user.to_owned(), event.to_owned());
                if user == own_user && ts > self.own_unthreaded_receipt_ts.unwrap_or(0) {
                    self.own_unthreaded_receipt_ts = Some(ts);
                }
            }
            Some(t) => {
                if t != "main" {
                    if user == own_user
                        && ts < self.own_oldest_threaded_receipt_ts.unwrap_or(u64::MAX)
                    {
                        self.own_oldest_threaded_receipt_ts = Some(ts);
                    }
                    self.threaded
                        .insert((t.to_owned(), user.to_owned()), event.to_owned());
                } else {
                    // A `main` receipt is filed like an unthreaded one.
                    self.unthreaded.insert(user.to_owned(), event.to_owned());
                }
            }
        }
    }

    /// `Thread.hasUserReadEvent(userId, eventId)`: for us, a thread whose newest reply is older than
    /// our first threaded receipt or than our last unthreaded one counts as read as a whole.
    pub fn thread_has_user_read_event(
        &self,
        own_user: &str,
        user: &str,
        root: &str,
        event_id: &str,
    ) -> bool {
        if user == own_user {
            let last_reply_ts = self
                .threads
                .get(root)
                .and_then(|t| {
                    t.iter()
                        .rev()
                        .find(|e| e.rel_type.as_deref() == Some("m.thread"))
                })
                .map_or(0, |e| e.ts);
            let before_first_threaded = self
                .own_oldest_threaded_receipt_ts
                .is_none_or(|t| last_reply_ts < t);
            let before_last_unthreaded =
                last_reply_ts < self.own_unthreaded_receipt_ts.unwrap_or(0);
            if before_first_threaded || before_last_unthreaded {
                return true;
            }
        }
        self.has_user_read_event(user, event_id)
    }

    /// `RoomReceipts.hasUserReadEvent(userId, eventId)`.
    pub fn has_user_read_event(&self, user: &str, event_id: &str) -> bool {
        if let Some(read) = self.unthreaded.get(user)
            && self.is_after_or_same(read, event_id)
        {
            return true;
        }
        let Some(event) = self.find(event_id) else {
            return false;
        };
        let thread = thread_id_for_receipt(event);
        if let Some(read) = self
            .threaded
            .get(&(thread.as_str().to_owned(), user.to_owned()))
            && self.is_after_or_same(read, event_id)
        {
            return true;
        }
        self.user_sent_latest_event_in(&thread, user)
    }
}

/// Notification counts of a room: the main timeline's and each thread's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomCounts {
    /// `room.getRoomUnreadNotificationCount`.
    pub room: Counts,
    /// `room.getThreadUnreadNotificationCount(root, ...)` per thread root.
    pub threads: HashMap<String, Counts>,
}

impl RoomCounts {
    /// `room.getUnreadNotificationCount(type)`: the room's own plus every thread's.
    pub fn total_with_threads(&self) -> Counts {
        let mut c = self.room;
        for t in self.threads.values() {
            c.total += t.total;
            c.highlight += t.highlight;
        }
        c
    }
}

/// `fixNotificationCountOnDecryption(cli, event)`: the client-side recount for an encrypted event
/// that decrypted just now. `push` is what the account's push rules say about it.
pub fn count_after_decryption(
    model: &ReceiptModel,
    own_user: &str,
    event: &TimelineEvent,
    push: PushOutcome,
    counts: &mut RoomCounts,
) {
    if model.find(&event.id).is_none() {
        return;
    }
    let is_thread_event = event.thread_root.is_some() && !event.is_thread_root;
    let has_read = if is_thread_event {
        let root = event.thread_root.as_deref().unwrap_or_default();
        if model.threads.contains_key(root) {
            model.thread_has_user_read_event(own_user, own_user, root, &event.id)
        } else {
            true
        }
    } else {
        model.has_user_read_event(own_user, &event.id)
    };
    if has_read {
        return;
    }
    let target: &mut Counts = if is_thread_event {
        counts
            .threads
            .entry(event.thread_root.clone().unwrap_or_default())
            .or_default()
    } else {
        &mut counts.room
    };
    if push.highlight {
        target.highlight += 1;
    }
    if push.notify {
        target.total += 1;
    }
}

/// The recount over a run of events that all decrypted, in order, starting from `counts`
/// (matrix.md MATRIX-45, "recomputed client-side after decryption").
pub fn unread_count(
    model: &ReceiptModel,
    own_user: &str,
    events: &[(TimelineEvent, PushOutcome)],
    counts: &mut RoomCounts,
) {
    for (e, p) in events {
        count_after_decryption(model, own_user, e, *p, counts);
    }
}

/// The badge of a room row (`toPublicRoom`): the room's own count plus every thread's, which is
/// `getRoomUnreadNotificationCount + (getUnreadNotificationCount - getRoomUnreadNotificationCount)`.
pub fn badge(counts: &RoomCounts) -> Counts {
    counts.total_with_threads()
}

/// The event a receipt for the main timeline has to point at (store.ts `readTarget`): the last
/// event of the live timeline, whatever its type.
pub fn main_read_target(main: &[TimelineEvent]) -> Option<&TimelineEvent> {
    main.last()
}

/// The event a receipt for a thread has to point at: the newest event of the thread that is the
/// root or carries an `m.thread` relation (never a redaction or a reaction hanging off a reply).
pub fn thread_read_target<'a>(
    root: &str,
    thread: &'a [TimelineEvent],
) -> Option<&'a TimelineEvent> {
    thread
        .iter()
        .rev()
        .find(|e| e.id == root || e.rel_type.as_deref() == Some("m.thread"))
}

/// `Counts` after the receipt for `target` was accepted: the counts of that room or thread are
/// forced to zero when `target` is still the newest event (`clearLocalUnread`).
pub fn clear_local_unread(counts: &mut Counts, target_is_still_newest: bool) {
    if target_is_still_newest {
        *counts = Counts::default();
    }
}

/// What a sync put into a room's counters, and what the client recounted, for
/// [`effective_counts`] (matrix-js-sdk `sync.js:1105-1135` plus `fixNotificationCountOnDecryption`).
#[derive(Debug, Clone, Default)]
pub struct CountInputs {
    /// The room has an `m.room.encryption` state event.
    pub encrypted: bool,
    /// The server's `unread_notifications` for the main timeline.
    pub server_room: Counts,
    /// The server's `unread_thread_notifications`, `None` when none were fetched for this room
    /// (the server does not support them, the request failed or has not answered yet): threads
    /// then fall back to the local recount whatever the room's encryption.
    pub server_threads: Option<HashMap<String, Counts>>,
    /// The client-side recount over the events that decrypted (`count_after_decryption`).
    pub recount: RoomCounts,
    /// A read receipt for the newest event of the main timeline was accepted (`clearLocalUnread`).
    pub cleared_room: bool,
    /// Threads whose receipt for the newest event was accepted.
    pub cleared_threads: std::collections::HashSet<String>,
}

/// The counts one scope (the room's own, one thread) carries after a sync, per sync.js: an
/// unencrypted room takes the server's numbers; an encrypted room takes the server's total only
/// when it is `0` (otherwise the locally recounted one stands: the server counts every encrypted
/// event, whatever the push rules say about its content) and the server's highlight only when the
/// local one is `0`.
pub fn merge_scope(encrypted: bool, server: Counts, local: Counts) -> Counts {
    if !encrypted {
        return server;
    }
    Counts {
        total: if server.total == 0 { 0 } else { local.total },
        highlight: if local.highlight > 0 {
            local.highlight
        } else {
            server.highlight
        },
    }
}

/// The room's counters as the TypeScript store reads them: the main timeline's own count and each
/// thread's, after `merge_scope` and after a receipt the client sent was accepted
/// (`clearLocalUnread`, which `store.ts` applies once the newest event is acknowledged).
pub fn effective_counts(i: &CountInputs) -> RoomCounts {
    let mut out = RoomCounts {
        room: merge_scope(i.encrypted, i.server_room, i.recount.room),
        threads: HashMap::new(),
    };
    match &i.server_threads {
        Some(server) => {
            // Roots the sync did not name have a total of 0 (`resetThreadUnreadNotificationCountFromSync`).
            let roots: std::collections::HashSet<&String> =
                server.keys().chain(i.recount.threads.keys()).collect();
            for root in roots {
                let s = server.get(root).copied().unwrap_or_default();
                let l = i.recount.threads.get(root).copied().unwrap_or_default();
                out.threads
                    .insert(root.clone(), merge_scope(i.encrypted, s, l));
            }
        }
        None => out.threads.clone_from(&i.recount.threads),
    }
    if i.cleared_room {
        clear_local_unread(&mut out.room, true);
    }
    for root in &i.cleared_threads {
        if let Some(c) = out.threads.get_mut(root) {
            clear_local_unread(c, true);
        }
    }
    out.threads.retain(|_, c| *c != Counts::default());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(total: u32, highlight: u32) -> Counts {
        Counts { total, highlight }
    }

    #[test]
    fn an_unencrypted_room_takes_the_servers_numbers_and_ignores_the_recount() {
        let i = CountInputs {
            server_room: c(3, 1),
            recount: RoomCounts {
                room: c(9, 9),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(effective_counts(&i).room, c(3, 1));
    }

    #[test]
    fn an_encrypted_room_keeps_its_own_total_and_takes_a_highlight_the_recount_lacks() {
        // The server counted five encrypted events; a push rule ignores three of them.
        let mut i = CountInputs {
            encrypted: true,
            server_room: c(5, 0),
            recount: RoomCounts {
                room: c(2, 0),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(effective_counts(&i).room, c(2, 0));
        // A server highlight is taken while the recount has none, and the recount wins when it has one.
        i.server_room = c(5, 1);
        assert_eq!(effective_counts(&i).room, c(2, 1));
        i.recount.room.highlight = 4;
        assert_eq!(effective_counts(&i).room, c(2, 4));
        // A server total of 0 clears the recount: the room was read elsewhere.
        i.server_room = c(0, 0);
        assert_eq!(effective_counts(&i).room.total, 0);
    }

    #[test]
    fn threads_use_the_servers_counts_and_a_missing_root_counts_zero() {
        let mut server = HashMap::new();
        server.insert("$a".to_owned(), c(2, 1));
        let i = CountInputs {
            server_threads: Some(server),
            recount: RoomCounts {
                threads: HashMap::from([("$b".to_owned(), c(7, 0))]),
                ..Default::default()
            },
            ..Default::default()
        };
        let out = effective_counts(&i);
        assert_eq!(out.threads.get("$a"), Some(&c(2, 1)));
        // Unencrypted: the server did not name `$b`, so it has nothing unread.
        assert!(!out.threads.contains_key("$b"));
        assert_eq!(out.total_with_threads(), c(2, 1));
    }

    #[test]
    fn without_server_thread_counts_the_recount_stands() {
        let i = CountInputs {
            server_threads: None,
            recount: RoomCounts {
                threads: HashMap::from([("$b".to_owned(), c(7, 2))]),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(effective_counts(&i).threads.get("$b"), Some(&c(7, 2)));
    }

    #[test]
    fn an_accepted_receipt_zeroes_the_room_and_the_named_threads_only() {
        let i = CountInputs {
            server_room: c(4, 2),
            server_threads: Some(HashMap::from([
                ("$a".to_owned(), c(1, 0)),
                ("$b".to_owned(), c(2, 1)),
            ])),
            cleared_room: true,
            cleared_threads: ["$a".to_owned()].into(),
            ..Default::default()
        };
        let out = effective_counts(&i);
        assert_eq!(out.room, c(0, 0));
        assert!(!out.threads.contains_key("$a"));
        assert_eq!(out.threads.get("$b"), Some(&c(2, 1)));
    }
}
