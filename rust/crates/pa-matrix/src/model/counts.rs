//! What the room list needs to know beyond what matrix-sdk keeps (MATRIX-45, MATRIX-83): the
//! server's per-thread notification counts and the receipts this client sent.
//!
//! matrix-sdk 0.20 discards `unread_thread_notifications` of every `/sync` response, so the counts
//! of a thread whose replies are not loaded are unknowable from the SDK. [`CountsHub`] asks for them
//! itself: a `/sync` without `since` and with a filter that carries nothing but the counters
//! (timeline limit 0, no state, no ephemeral, no account data, no presence), for the rooms that can
//! have changed, through the client's own request path (access token, homeserver, TLS). It never
//! touches the SDK's sync state, so it cannot disturb the session's loop.
//!
//! The hub is also where a read receipt the client sent is remembered until the next count arrives
//! (`clearLocalUnread` in `store.ts`): the count of that room or thread is zero from the moment the
//! server accepted the receipt, not from the moment a sync says so.
//!
//! Ported from `native/crates/pa-matrix-model/src/counts.rs`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::session::ServerFeatures;
use matrix_sdk::Client;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::ruma::api::client::filter::{FilterDefinition, RoomEventFilter, RoomFilter};
use matrix_sdk::ruma::api::client::sync::sync_events::v3 as sync_v3;
use matrix_sdk::ruma::presence::PresenceState;
use tokio::sync::Notify;

use crate::model::compat::Counts;
use crate::model::vm::ModelError;

/// More rooms than this are fetched with one filter that names no room (the filter travels in the
/// query string, and a proxy may cap the length of a URL).
const MAX_NAMED_ROOMS: usize = 12;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct State {
    /// The server's thread counts per room, for the rooms that were asked.
    server_threads: HashMap<String, HashMap<String, Counts>>,
    /// `(room id, key) -> event id` of the newest event a receipt was accepted for; the key is the
    /// room id for the main timeline and the root id for a thread.
    cleared: HashMap<(String, String), String>,
    /// Rooms whose row has to be recomputed.
    dirty: HashSet<String>,
}

/// Shared by the room list, the open rooms and the threads list of one session.
pub struct CountsHub {
    enabled: bool,
    state: Mutex<State>,
    changed: Notify,
}

impl CountsHub {
    /// A hub for a server with these features: thread counts are only requested when the server
    /// supports threads (MATRIX-102).
    pub fn new(features: ServerFeatures) -> Arc<CountsHub> {
        Arc::new(CountsHub {
            enabled: features.threads,
            state: Mutex::default(),
            changed: Notify::new(),
        })
    }

    /// A hub that never asks the server for thread counts: threads fall back to the local recount
    /// of the loaded events.
    pub fn local_only() -> Arc<CountsHub> {
        Arc::new(CountsHub {
            enabled: false,
            state: Mutex::default(),
            changed: Notify::new(),
        })
    }

    /// Whether thread counts are requested from the server.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The server's thread counts of a room, `None` while none were fetched for it.
    pub fn server_threads(&self, room_id: &str) -> Option<HashMap<String, Counts>> {
        lock(&self.state).server_threads.get(room_id).cloned()
    }

    /// Records the server's thread counts of a room and flags its row.
    pub fn set_server_threads(&self, room_id: &str, counts: HashMap<String, Counts>) {
        let mut s = lock(&self.state);
        s.server_threads.insert(room_id.to_owned(), counts);
        s.dirty.insert(room_id.to_owned());
        drop(s);
        self.changed.notify_one();
    }

    /// A read receipt for `event_id` was accepted for `key` (a room id or a thread root id) of a
    /// room: the count of that scope is zero until a newer event arrives.
    pub fn record_read(&self, room_id: &str, key: &str, event_id: &str) {
        let mut s = lock(&self.state);
        s.cleared
            .insert((room_id.to_owned(), key.to_owned()), event_id.to_owned());
        s.dirty.insert(room_id.to_owned());
        drop(s);
        self.changed.notify_one();
    }

    /// The event a receipt was accepted for, for one scope.
    pub fn cleared_target(&self, room_id: &str, key: &str) -> Option<String> {
        lock(&self.state)
            .cleared
            .get(&(room_id.to_owned(), key.to_owned()))
            .cloned()
    }

    /// Drops what is remembered about a room that is gone (left, forgotten, signed out).
    pub fn forget_room(&self, room_id: &str) {
        let mut s = lock(&self.state);
        s.server_threads.remove(room_id);
        s.cleared.retain(|(r, _), _| r != room_id);
        s.dirty.remove(room_id);
    }

    /// Drops everything (sign-out).
    pub fn clear(&self) {
        *lock(&self.state) = State::default();
    }

    /// Rooms whose row changed since the last call.
    pub fn take_dirty(&self) -> HashSet<String> {
        std::mem::take(&mut lock(&self.state).dirty)
    }

    /// Resolves when [`take_dirty`](Self::take_dirty) has something new.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    /// Rooms the hub holds thread counts for (for tests and the memory check).
    pub fn known_rooms(&self) -> usize {
        lock(&self.state).server_threads.len()
    }

    /// Asks the server for the thread counts of `rooms` (every joined room when empty or long) and
    /// stores the answer. A room the response does not list stays unknown.
    pub async fn refresh(&self, sdk: &Client, rooms: &[String]) -> Result<(), ModelError> {
        if !self.enabled {
            return Ok(());
        }
        let named: Vec<OwnedRoomId> = rooms
            .iter()
            .filter_map(|r| <&matrix_sdk::ruma::RoomId>::try_from(r.as_str()).ok())
            .map(ToOwned::to_owned)
            .collect();
        let fetched = fetch_thread_counts(sdk, &named).await?;
        for (room, counts) in fetched {
            self.set_server_threads(&room, counts);
        }
        Ok(())
    }
}

fn counters_only(rooms: &[OwnedRoomId]) -> FilterDefinition {
    let mut def = FilterDefinition::default();
    def.presence = matrix_sdk::ruma::api::client::filter::Filter::ignore_all();
    def.account_data = matrix_sdk::ruma::api::client::filter::Filter::ignore_all();
    let mut room = RoomFilter::empty();
    room.account_data = RoomEventFilter::ignore_all();
    room.ephemeral = RoomEventFilter::ignore_all();
    room.state = RoomEventFilter::ignore_all();
    room.timeline.limit = Some(0u32.into());
    room.timeline.unread_thread_notifications = true;
    if !rooms.is_empty() && rooms.len() <= MAX_NAMED_ROOMS {
        room.rooms = Some(rooms.to_vec());
    }
    def.room = room;
    def
}

/// The `/sync` that carries only the counters, and its thread counts per joined room.
pub async fn fetch_thread_counts(
    sdk: &Client,
    rooms: &[OwnedRoomId],
) -> Result<HashMap<String, HashMap<String, Counts>>, ModelError> {
    let mut req = sync_v3::Request::new();
    req.filter = Some(sync_v3::Filter::FilterDefinition(counters_only(rooms)));
    req.set_presence = PresenceState::Offline;
    let resp = sdk
        .send(req)
        .await
        .map_err(|e| ModelError::local(format!("Could not read the thread counts: {e}")))?;
    let wanted: HashSet<&OwnedRoomId> = rooms.iter().collect();
    let to_u32 = |v: Option<matrix_sdk::ruma::UInt>| v.map_or(0, |n| u64::from(n) as u32);
    let mut out = HashMap::new();
    for (id, room) in resp.rooms.join {
        if !wanted.is_empty() && rooms.len() <= MAX_NAMED_ROOMS && !wanted.contains(&id) {
            continue;
        }
        let threads = room
            .unread_thread_notifications
            .into_iter()
            .map(|(root, c)| {
                (
                    root.to_string(),
                    Counts {
                        total: to_u32(c.notification_count),
                        highlight: to_u32(c.highlight_count),
                    },
                )
            })
            .filter(|(_, c)| *c != Counts::default())
            .collect();
        out.insert(id.to_string(), threads);
    }
    Ok(out)
}
