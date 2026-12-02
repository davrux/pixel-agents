//! The room list (MATRIX-36..45): one row per joined or invited room with the name, preview,
//! badge and order of the TypeScript store. Rows are recomputed for the rooms a trigger names and
//! one sorted list goes out per tick, only when something changed.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use matrix_sdk::RoomMemberships;
use matrix_sdk::deserialized_responses::TimelineEventKind;
use matrix_sdk::ruma::events::StateEventType;
use matrix_sdk::{Client, Room, RoomState};
use pa_matrix_session::{MatrixClient, ServerFeatures};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::compat::unread::{
    CountInputs, PushOutcome, ReceiptModel, RoomCounts, effective_counts, unread_count,
};
use crate::compat::{MemberEvent, MemberNames, RoomNameInput, avatar_fallback_member, room_name};
use crate::counts::CountsHub;
use crate::events;
use crate::vm::{EventRx, Membership, RoomRowVm};

/// Triggers within this window produce one list (the TypeScript store flushes after the current
/// task; a few milliseconds is the same thing for a task that does real work).
pub const COALESCE: Duration = Duration::from_millis(5);

/// The room list.
pub struct RoomList;

impl RoomList {
    /// Subscribes to the sorted room list: the full list first, then a new one whenever a row
    /// changed or a room came or went. Must be called inside a tokio runtime; the task ends when
    /// the receiver is dropped. The server's thread counts are asked for when the homeserver
    /// supports threads (one `/versions` request at the start); to share them with
    /// [`ThreadsVm`](crate::ThreadsVm) and [`RoomVm`](crate::RoomVm) use
    /// [`subscribe_with`](Self::subscribe_with).
    pub fn subscribe(client: &MatrixClient) -> EventRx<Vec<RoomRowVm>> {
        Self::start(client, None)
    }

    /// [`subscribe`](Self::subscribe) with the session's [`CountsHub`].
    pub fn subscribe_with(client: &MatrixClient, hub: Arc<CountsHub>) -> EventRx<Vec<RoomRowVm>> {
        Self::start(client, Some(hub))
    }

    fn start(client: &MatrixClient, hub: Option<Arc<CountsHub>>) -> EventRx<Vec<RoomRowVm>> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let sdk = client.sdk().clone();
        let me = client.user_id();
        tokio::spawn(async move {
            let hub = match hub {
                Some(h) => h,
                None => probe_hub(&sdk).await,
            };
            run(sdk, me, hub, tx).await;
        });
        rx
    }

    /// The list now, computed once (no subscription, no request: thread counts come from the
    /// loaded events).
    pub async fn snapshot(client: &MatrixClient) -> Vec<RoomRowVm> {
        Self::snapshot_with(client, &CountsHub::local_only()).await
    }

    /// [`snapshot`](Self::snapshot) with the counts a hub holds.
    pub async fn snapshot_with(client: &MatrixClient, hub: &CountsHub) -> Vec<RoomRowVm> {
        let me = client.user_id();
        let sdk = client.sdk();
        let direct = direct_rooms(sdk).await;
        let mut rows = Vec::new();
        for room in sdk.rooms() {
            if let Some(r) = room_row(&room, &me, &direct, hub).await {
                rows.push(r);
            }
        }
        sort_rows(&mut rows);
        rows
    }
}

/// `GET /versions` once, the way the session decides whether threads are supported (MATRIX-102).
async fn probe_hub(sdk: &Client) -> Arc<CountsHub> {
    match sdk.fetch_server_versions(None).await {
        Ok(v) => CountsHub::new(ServerFeatures::from_versions(&v.versions, &|k| {
            v.unstable_features.get(k).copied().unwrap_or(false)
        })),
        Err(_) => CountsHub::local_only(),
    }
}

/// Thread counts are asked again for a room at most this often.
const FETCH_DEBOUNCE: Duration = Duration::from_secs(2);
/// An encrypted room that has no known thread is probed (its thread replies are invisible to us)
/// at most this often.
const ENCRYPTED_PROBE: Duration = Duration::from_secs(60);
/// A failed first fetch of every room's thread counts is retried after this long.
const FETCH_RETRY: Duration = Duration::from_secs(30);

/// What the loop learns from one room's part of a sync response: whether its row can have changed
/// and whether its thread counts may have.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct UpdateEffect {
    /// Recompute the row.
    pub row: bool,
    /// The update names a thread relation in clear text.
    pub thread_event: bool,
    /// The update carries events somebody else sent.
    pub foreign_events: bool,
    /// The update carries a read receipt of ours.
    pub own_receipt: bool,
}

/// Classifies a joined room's update. A sync that carries only typing notifications, presence or
/// an unchanged counter does not change the row (the TypeScript store recomputed every room on
/// every tick; the model does not have to). `seen` is the last `(notification, highlight)` the
/// server reported for the room.
pub fn classify_update(
    u: &matrix_sdk::sync::JoinedRoomUpdate,
    me: &str,
    seen: Option<(u64, u64)>,
) -> UpdateEffect {
    use matrix_sdk::sync::State;
    let counts = (
        u.unread_notifications.notification_count,
        u.unread_notifications.highlight_count,
    );
    let mut fx = UpdateEffect {
        row: seen != Some(counts)
            || !u.timeline.events.is_empty()
            || u.timeline.limited
            || !u.account_data.is_empty()
            || !u.ambiguity_changes.is_empty()
            || u.avatar_changes.is_some()
            || match &u.state {
                State::Before(v) | State::After(v) => !v.is_empty(),
            },
        ..Default::default()
    };
    for e in &u.timeline.events {
        let json = e.raw().json().get();
        if json.contains("\"m.thread\"") {
            fx.thread_event = true;
        }
        let own = e
            .raw()
            .get_field::<String>("sender")
            .ok()
            .flatten()
            .is_some_and(|s| s == me);
        if !own {
            fx.foreign_events = true;
        }
    }
    for e in &u.ephemeral {
        let ty = e
            .get_field::<String>("type")
            .ok()
            .flatten()
            .unwrap_or_default();
        if ty != "m.typing" {
            fx.row = true;
        }
        if ty == "m.receipt" && e.json().get().contains(me) {
            fx.own_receipt = true;
        }
    }
    fx
}

async fn run(sdk: Client, me: String, hub: Arc<CountsHub>, tx: UnboundedSender<Vec<RoomRowVm>>) {
    let mut updates = sdk.subscribe_to_all_room_updates();
    let Some(event_cache) = sdk.event_cache() else {
        return;
    };
    let mut cache_updates = event_cache.subscribe_to_room_generic_updates();
    let mut rows: HashMap<String, RoomRowVm> = HashMap::new();
    let mut direct = direct_rooms(&sdk).await;
    let mut last: Option<Vec<RoomRowVm>> = None;
    let mut dirty: HashSet<String> = sdk
        .rooms()
        .iter()
        .map(|r| r.room_id().to_string())
        .collect();
    let mut all = true;
    // Thread counts: which rooms to ask about, and when.
    let mut seen: HashMap<String, (u64, u64)> = HashMap::new();
    let mut threaded: HashSet<String> = HashSet::new();
    let mut probed: HashMap<String, tokio::time::Instant> = HashMap::new();
    let mut pending: HashSet<String> = HashSet::new();
    let mut next_fetch: Option<tokio::time::Instant> = None;
    let inflight = Arc::new(AtomicBool::new(false));
    let full_done = Arc::new(AtomicBool::new(!hub.enabled()));
    let mut full_tried: Option<tokio::time::Instant> = None;
    loop {
        // Counts the hub received since the last pass (a fetch landed, a receipt was accepted).
        dirty.extend(hub.take_dirty());
        // The account's `m.direct` is account data, which the room updates do not carry: it is
        // compared at every pass instead of being assumed to change with every sync.
        let now_direct = direct_rooms(&sdk).await;
        if now_direct != direct {
            direct = now_direct;
            all = true;
        }
        if all {
            dirty = sdk
                .rooms()
                .iter()
                .map(|r| r.room_id().to_string())
                .collect();
            let gone: Vec<String> = rows
                .keys()
                .filter(|id| !dirty.contains(*id))
                .cloned()
                .collect();
            for id in gone {
                rows.remove(&id);
                hub.forget_room(&id);
                seen.remove(&id);
                threaded.remove(&id);
                probed.remove(&id);
            }
        }
        for id in dirty.drain() {
            let Ok(rid) = <&matrix_sdk::ruma::RoomId>::try_from(id.as_str()) else {
                continue;
            };
            match sdk.get_room(rid) {
                Some(room) => match room_row(&room, &me, &direct, &hub).await {
                    Some(r) => {
                        rows.insert(id, r);
                    }
                    None => {
                        rows.remove(&id);
                        hub.forget_room(&id);
                        seen.remove(&id);
                        threaded.remove(&id);
                        probed.remove(&id);
                    }
                },
                None => {
                    rows.remove(&id);
                    hub.forget_room(&id);
                    seen.remove(&id);
                    threaded.remove(&id);
                    probed.remove(&id);
                }
            }
        }
        all = false;
        let mut list: Vec<RoomRowVm> = rows.values().cloned().collect();
        sort_rows(&mut list);
        if last.as_ref() != Some(&list) {
            if tx.send(list.clone()).is_err() {
                return;
            }
            last = Some(list);
        }
        // The first fetch of every joined room's thread counts, and its retry.
        let now = tokio::time::Instant::now();
        if hub.enabled()
            && !full_done.load(Ordering::Acquire)
            && !inflight.load(Ordering::Acquire)
            && full_tried.is_none_or(|t| now.duration_since(t) >= FETCH_RETRY)
        {
            full_tried = Some(now);
            spawn_fetch(&sdk, &hub, Vec::new(), &inflight, Some(full_done.clone()));
        }
        // Wait for the first trigger, then collect everything that follows within one tick.
        let mut first = true;
        loop {
            let wait = if first {
                Duration::from_secs(3600)
            } else {
                COALESCE
            };
            let fetch_at = next_fetch
                .filter(|_| !pending.is_empty())
                .unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_secs(3600));
            tokio::select! {
                () = tx.closed() => return,
                u = updates.recv() => match u {
                    Ok(u) => {
                        for id in u.left.keys().chain(u.invited.keys()).chain(u.knocked.keys()) {
                            dirty.insert(id.to_string());
                        }
                        for (id, ju) in &u.joined {
                            let fx = classify_update(ju, &me, seen.get(id.as_str()).copied());
                            seen.insert(
                                id.to_string(),
                                (ju.unread_notifications.notification_count, ju.unread_notifications.highlight_count),
                            );
                            if fx.row {
                                dirty.insert(id.to_string());
                            }
                            if hub.enabled() {
                                let key = id.to_string();
                                let known = threaded.contains(&key);
                                let encrypted_probe = fx.foreign_events
                                    && probed.get(&key).is_none_or(|t| t.elapsed() >= ENCRYPTED_PROBE);
                                if fx.thread_event
                                    || (known && (fx.foreign_events || fx.own_receipt))
                                    || encrypted_probe
                                {
                                    if encrypted_probe {
                                        probed.insert(key.clone(), tokio::time::Instant::now());
                                    }
                                    pending.insert(key);
                                    next_fetch.get_or_insert(tokio::time::Instant::now() + FETCH_DEBOUNCE);
                                }
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => all = true,
                    Err(_) => return,
                },
                c = cache_updates.recv() => match c {
                    Ok(u) => { dirty.insert(u.room_id.to_string()); }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => all = true,
                    Err(_) => return,
                },
                () = hub.changed() => {
                    // A fetch landed or a receipt was accepted: the loop head picks the rooms up.
                    break;
                }
                () = tokio::time::sleep_until(fetch_at), if !pending.is_empty() => {
                    if !inflight.load(Ordering::Acquire) {
                        let rooms: Vec<String> = pending.drain().collect();
                        next_fetch = None;
                        spawn_fetch(&sdk, &hub, rooms, &inflight, None);
                    } else {
                        next_fetch = Some(tokio::time::Instant::now() + FETCH_DEBOUNCE);
                    }
                }
                () = tokio::time::sleep(wait) => {
                    if !first { break; }
                }
            }
            first = false;
        }
        // Rooms that carry thread counts are the ones worth asking about again.
        for id in rows.keys() {
            match hub.server_threads(id) {
                Some(t) if !t.is_empty() => {
                    threaded.insert(id.clone());
                }
                _ => {
                    threaded.remove(id);
                }
            }
        }
    }
}

fn spawn_fetch(
    sdk: &Client,
    hub: &Arc<CountsHub>,
    rooms: Vec<String>,
    inflight: &Arc<AtomicBool>,
    done: Option<Arc<AtomicBool>>,
) {
    inflight.store(true, Ordering::Release);
    let (sdk, hub, inflight) = (sdk.clone(), hub.clone(), inflight.clone());
    tokio::spawn(async move {
        let r = hub.refresh(&sdk, &rooms).await;
        if let Some(d) = done {
            d.store(r.is_ok(), Ordering::Release);
        }
        if let Err(e) = r {
            tracing::debug!("matrix: thread counts: {}", e.0);
        }
        inflight.store(false, Ordering::Release);
    });
}

/// MATRIX-38: rooms with unread first, then newest first, rooms without a timestamp last, ties by
/// room id ascending among those.
pub fn sort_rows(rows: &mut [RoomRowVm]) {
    rows.sort_by(|a, b| {
        let (au, bu) = (a.unread > 0, b.unread > 0);
        if au != bu {
            return bu.cmp(&au);
        }
        match (a.last_ts == 0, b.last_ts == 0) {
            (true, true) => a.room_id.cmp(&b.room_id),
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            // Equal timestamps order by room id: the TypeScript keeps the SDK's `getRooms` order, which
            // this store does not have, and a hash order would reshuffle the list between ticks
            // (DEV-MXM-15).
            (false, false) => b
                .last_ts
                .cmp(&a.last_ts)
                .then_with(|| a.room_id.cmp(&b.room_id)),
        }
    });
}

/// Room ids that appear in any list of `m.direct`.
pub async fn direct_rooms(sdk: &Client) -> HashSet<String> {
    use matrix_sdk::ruma::events::GlobalAccountDataEventType;
    let mut out = HashSet::new();
    if let Ok(Some(raw)) = sdk
        .state_store()
        .get_account_data_event(GlobalAccountDataEventType::Direct)
        .await
        && let Ok(v) = serde_json::from_str::<Value>(raw.json().get())
        && let Some(map) = v.get("content").and_then(Value::as_object)
    {
        for ids in map.values().filter_map(Value::as_array) {
            out.extend(ids.iter().filter_map(|i| i.as_str().map(str::to_owned)));
        }
    }
    out
}

async fn state_event(room: &Room, ty: &str, key: &str) -> Option<Value> {
    let raw = room
        .get_state_event(StateEventType::from(ty), key)
        .await
        .ok()
        .flatten()?;
    let json = match &raw {
        matrix_sdk::deserialized_responses::RawAnySyncOrStrippedState::Sync(r) => {
            r.json().get().to_owned()
        }
        matrix_sdk::deserialized_responses::RawAnySyncOrStrippedState::Stripped(r) => {
            r.json().get().to_owned()
        }
    };
    serde_json::from_str(&json).ok()
}

/// Everything `Room.calculateRoomName` and `getAvatarFallbackMember` read, taken from the SDK's store.
pub async fn name_input(room: &Room, me: &str) -> (RoomNameInput, HashMap<String, Option<String>>) {
    let members = room
        .members_no_sync(RoomMemberships::all())
        .await
        .unwrap_or_default();
    let mut avatars: HashMap<String, Option<String>> = HashMap::new();
    let mut events_: Vec<MemberEvent> = Vec::new();
    for m in &members {
        avatars.insert(
            m.user_id().to_string(),
            m.avatar_url().map(ToString::to_string),
        );
        events_.push(MemberEvent {
            user_id: m.user_id().to_string(),
            membership: m.membership().to_string(),
            displayname: m.display_name().map(str::to_owned),
        });
    }
    let content = |v: Option<Value>| v.and_then(|e| e.get("content").cloned());
    let name = content(state_event(room, "m.room.name", "").await);
    let alias = content(state_event(room, "m.room.canonical_alias", "").await);
    let functional = content(state_event(room, "io.element.functional_members", "").await);
    let third: Vec<Option<String>> = room
        .get_state_events(StateEventType::from("m.room.third_party_invite"))
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| {
            let json = match r {
                matrix_sdk::deserialized_responses::RawAnySyncOrStrippedState::Sync(r) => {
                    r.json().get().to_owned()
                }
                matrix_sdk::deserialized_responses::RawAnySyncOrStrippedState::Stripped(r) => {
                    r.json().get().to_owned()
                }
            };
            serde_json::from_str::<Value>(&json).ok().and_then(|v| {
                v.pointer("/content/display_name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
        })
        .collect();
    let heroes: Vec<String> = room
        .clone_info()
        .heroes()
        .iter()
        .map(|h| h.user_id.to_string())
        .filter(|u| u != me)
        .collect();
    let input = RoomNameInput {
        explicit_name: name
            .as_ref()
            .and_then(|c| c.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        canonical_alias: alias
            .as_ref()
            .and_then(|c| c.get("alias"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        heroes: (!heroes.is_empty()).then_some(heroes),
        joined: 0,
        invited: 0,
        members: events_,
        functional: functional
            .as_ref()
            .and_then(|c| c.get("service_members"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        third_party_invites: third,
        own_user: me.to_owned(),
        own_membership: match room.state() {
            RoomState::Joined => "join",
            RoomState::Invited => "invite",
            RoomState::Left => "leave",
            RoomState::Knocked => "knock",
            RoomState::Banned => "ban",
        }
        .to_owned(),
    };
    let mut input = input;
    // The summary's counts, else counted from the members (matrix-js-sdk's `getJoinedMemberCount`):
    // matrix-sdk reports 0 and 0 when the sync carried no summary.
    let (sj, si) = (
        room.joined_members_count() as u32,
        room.invited_members_count() as u32,
    );
    if sj == 0 && si == 0 {
        input.joined = input
            .members
            .iter()
            .filter(|m| m.membership == "join")
            .count() as u32;
        input.invited = input
            .members
            .iter()
            .filter(|m| m.membership == "invite")
            .count() as u32;
    } else {
        input.joined = sj;
        input.invited = si;
    }
    (input, avatars)
}

/// The room's loaded events, oldest first, as the event cache holds them.
#[derive(Debug, Default, Clone)]
pub struct Loaded {
    /// The event JSON (decrypted where the SDK could decrypt).
    pub events: Vec<Value>,
    /// Ids of the events that are still undecryptable.
    pub utd: HashSet<String>,
    /// Ids of the events that arrived encrypted and were decrypted: the ones
    /// `fixNotificationCountOnDecryption` runs for.
    pub decrypted: HashSet<String>,
}

/// The event JSON of the room's loaded events, oldest first, and which of them are undecryptable or
/// decrypted.
pub async fn loaded_events(room: &Room) -> Loaded {
    let mut out = Loaded::default();
    let client = room.client();
    let Some(ec) = client.event_cache() else {
        return out;
    };
    let Ok((cache, _handles)) = ec.room(room.room_id()).await else {
        return out;
    };
    let Ok(list) = cache.events().await else {
        return out;
    };
    for e in &list {
        let Ok(v) = serde_json::from_str::<Value>(e.raw().json().get()) else {
            continue;
        };
        let id = v.get("event_id").and_then(Value::as_str).map(str::to_owned);
        match (&e.kind, id) {
            (TimelineEventKind::UnableToDecrypt { .. }, Some(id)) => {
                out.utd.insert(id);
            }
            (TimelineEventKind::Decrypted(_), Some(id)) => {
                out.decrypted.insert(id);
            }
            _ => {}
        }
        out.events.push(v);
    }
    out
}

/// The client's own count of what is unread (`fixNotificationCountOnDecryption`), and the newest
/// event of every scope (what a read receipt would point at).
#[derive(Debug, Default, Clone)]
pub struct LocalCount {
    /// The recount: the room's own and every thread's.
    pub recount: RoomCounts,
    /// The newest event of the main timeline.
    pub newest_main: Option<String>,
    /// The newest event of each thread that a receipt can point at, by root.
    pub newest_thread: HashMap<String, String>,
}

/// Recounts what is unread from the loaded events, our receipts and the account's push rules: the
/// decrypted events of an encrypted room (main timeline and threads), and the thread replies of an
/// unencrypted one when the server's thread counts are not known (DEV-MXM-05).
pub async fn local_counts(
    room: &Room,
    me: &str,
    loaded: &Loaded,
    encrypted: bool,
    threads_from_events: bool,
) -> LocalCount {
    use matrix_sdk::ruma::events::receipt::{ReceiptThread, ReceiptType};
    let evs = &loaded.events;
    let classified = events::classify(evs);
    let mut out = LocalCount {
        newest_main: crate::compat::unread::main_read_target(
            &classified
                .iter()
                .filter(|e| e.thread_root.is_none() || e.is_thread_root)
                .cloned()
                .collect::<Vec<_>>(),
        )
        .map(|e| e.id.clone()),
        ..Default::default()
    };
    let roots: HashSet<&str> = classified
        .iter()
        .filter(|e| e.is_thread_root)
        .map(|e| e.id.as_str())
        .collect();
    for root in &roots {
        let thread: Vec<_> = classified
            .iter()
            .filter(|e| e.thread_root.as_deref() == Some(*root))
            .cloned()
            .collect();
        if let Some(t) = crate::compat::unread::thread_read_target(root, &thread) {
            out.newest_thread.insert((*root).to_owned(), t.id.clone());
        }
    }
    // Which events are counted at all.
    let counted = |c: &crate::compat::TimelineEvent| -> bool {
        if c.sender == me {
            return false;
        }
        let in_thread = c.thread_root.is_some() && !c.is_thread_root;
        if encrypted {
            loaded.decrypted.contains(&c.id)
                && match c.rel_type.as_deref() {
                    // Reactions and edits are never counted (their push rules say so, and the
                    // TypeScript never finds them in the timeline).
                    Some("m.annotation" | "m.replace") => false,
                    Some(r) => !in_thread || r == "m.thread",
                    None => true,
                }
        } else {
            threads_from_events && in_thread && c.rel_type.as_deref() == Some("m.thread")
        }
    };
    if !classified.iter().any(&counted) {
        return out;
    }
    let mut model = ReceiptModel {
        main: classified
            .iter()
            .filter(|e| e.thread_root.is_none() || e.is_thread_root)
            .cloned()
            .collect(),
        ..Default::default()
    };
    for root in &roots {
        model.threads.insert(
            (*root).to_owned(),
            classified
                .iter()
                .filter(|e| e.thread_root.as_deref() == Some(*root))
                .cloned()
                .collect(),
        );
    }
    let Ok(me_id) = <&matrix_sdk::ruma::UserId>::try_from(me) else {
        return out;
    };
    if let Ok(Some((id, r))) = room
        .load_user_receipt(ReceiptType::Read, &ReceiptThread::Unthreaded, me_id)
        .await
    {
        let ts = r.ts.map_or(0, |t| u64::from(t.0));
        model.add_receipt(me, me, id.as_str(), None, ts);
    }
    if let Ok(Some((id, r))) = room
        .load_user_receipt(ReceiptType::Read, &ReceiptThread::Main, me_id)
        .await
    {
        let ts = r.ts.map_or(0, |t| u64::from(t.0));
        model.add_receipt(me, me, id.as_str(), Some("main"), ts);
    }
    for root in &roots {
        let Ok(rid) = <&matrix_sdk::ruma::EventId>::try_from(*root) else {
            continue;
        };
        if let Ok(Some((id, r))) = room
            .load_user_receipt(
                ReceiptType::Read,
                &ReceiptThread::Thread(rid.to_owned()),
                me_id,
            )
            .await
        {
            let ts = r.ts.map_or(0, |t| u64::from(t.0));
            model.add_receipt(me, me, id.as_str(), Some(root), ts);
        }
    }
    let push = room.push_context().await.ok().flatten();
    let mut run: Vec<(crate::compat::TimelineEvent, PushOutcome)> = Vec::new();
    for (e, raw) in classified.iter().zip(evs) {
        if !counted(e) {
            continue;
        }
        let outcome = match &push {
            Some(ctx) => {
                let Ok(raw) = serde_json::value::to_raw_value(raw) else {
                    continue;
                };
                let raw = matrix_sdk::ruma::serde::Raw::<
                    matrix_sdk::ruma::events::AnySyncTimelineEvent,
                >::from_json(raw);
                let actions = ctx.for_event(&raw).await;
                PushOutcome {
                    notify: actions.iter().any(|a| a.should_notify()),
                    highlight: actions.iter().any(|a| a.is_highlight()),
                }
            }
            None => PushOutcome {
                notify: true,
                highlight: false,
            },
        };
        run.push((e.clone(), outcome));
    }
    unread_count(&model, me, &run, &mut out.recount);
    out
}

/// The room's counters as the TypeScript store reads them (`sync.js` merge rules, the recount after
/// decryption and `clearLocalUnread`): see [`effective_counts`].
pub async fn room_counts(
    room: &Room,
    me: &str,
    loaded: &Loaded,
    encrypted: bool,
    hub: &CountsHub,
) -> RoomCounts {
    let room_id = room.room_id().to_string();
    let main = room.unread_notification_counts();
    let server_room = crate::compat::Counts {
        total: main.notification_count as u32,
        highlight: main.highlight_count as u32,
    };
    let server_threads = hub.server_threads(&room_id);
    let local = local_counts(room, me, loaded, encrypted, server_threads.is_none()).await;
    let cleared_room = hub
        .cleared_target(&room_id, &room_id)
        .is_some_and(|t| local.newest_main.as_deref() == Some(t.as_str()));
    let cleared_threads = local
        .newest_thread
        .iter()
        .filter(|(root, newest)| {
            hub.cleared_target(&room_id, root).as_deref() == Some(newest.as_str())
        })
        .map(|(root, _)| root.clone())
        .collect();
    effective_counts(&CountInputs {
        encrypted,
        server_room,
        server_threads,
        recount: local.recount,
        cleared_room,
        cleared_threads,
    })
}

/// One row of the list; `None` for a room the list does not show (left, banned, knocked).
pub async fn room_row(
    room: &Room,
    me: &str,
    direct: &HashSet<String>,
    hub: &CountsHub,
) -> Option<RoomRowVm> {
    let membership = match room.state() {
        RoomState::Joined => Membership::Join,
        RoomState::Invited => Membership::Invite,
        _ => return None,
    };
    let (input, avatars) = name_input(room, me).await;
    let names = MemberNames::new(&input.members);
    let room_id = room.room_id().to_string();
    let own_member = state_event(room, "m.room.member", me).await;
    let own_is_direct = own_member
        .as_ref()
        .and_then(|e| e.pointer("/content/is_direct"))
        .and_then(Value::as_bool)
        == Some(true);
    let is_dm = direct.contains(&room_id) || own_is_direct || input.joined + input.invited <= 2;
    let invite = membership == Membership::Invite;
    let inviter_id = if invite {
        own_member
            .as_ref()
            .and_then(|e| e.get("sender"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    } else {
        String::new()
    };
    let inviter_name = if inviter_id.is_empty() {
        String::new()
    } else {
        names.name_or_id(&inviter_id)
    };
    let encrypted = state_event(room, "m.room.encryption", "").await.is_some();
    let loaded = loaded_events(room).await;
    let (last_ts, preview) = events::room_preview(&loaded.events, &|e| {
        e.get("event_id")
            .and_then(Value::as_str)
            .is_some_and(|id| loaded.utd.contains(id))
    });
    let counts = if invite {
        let main = room.unread_notification_counts();
        RoomCounts {
            room: crate::compat::Counts {
                total: main.notification_count as u32,
                highlight: main.highlight_count as u32,
            },
            ..Default::default()
        }
    } else {
        room_counts(room, me, &loaded, encrypted, hub).await
    };
    let badge = crate::compat::unread::badge(&counts);
    let avatar = state_event(room, "m.room.avatar", "")
        .await
        .and_then(|e| {
            e.pointer("/content/url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            avatar_fallback_member(&input).and_then(|u| avatars.get(&u).cloned().flatten())
        });
    Some(RoomRowVm {
        room_id,
        membership,
        name: room_name(&input),
        is_dm,
        is_invite: invite,
        encrypted,
        joined_count: input.joined,
        invited_count: input.invited,
        unread: badge.total,
        highlight: badge.highlight,
        preview,
        last_ts,
        inviter_id,
        inviter_name,
        invite_is_direct: invite && own_is_direct,
        avatar_mxc: avatar,
    })
}

/// The names the notification pipeline of the session uses, replaced by matrix-js-sdk's algorithms
/// (`SessionHandle::set_names`, MATRIX-43): the same room names, member names and DM test as the
/// room list.
pub struct JsNames;

impl pa_matrix_session::Names for JsNames {
    fn room_name<'a>(&'a self, room: &'a Room) -> futures_util::future::BoxFuture<'a, String> {
        Box::pin(async move {
            let me = room
                .client()
                .user_id()
                .map(ToString::to_string)
                .unwrap_or_default();
            room_name(&name_input(room, &me).await.0)
        })
    }
    fn member_name<'a>(
        &'a self,
        room: &'a Room,
        user: &'a matrix_sdk::ruma::UserId,
    ) -> futures_util::future::BoxFuture<'a, String> {
        Box::pin(async move {
            let me = room
                .client()
                .user_id()
                .map(ToString::to_string)
                .unwrap_or_default();
            MemberNames::new(&name_input(room, &me).await.0.members).name_or_id(user.as_str())
        })
    }
    fn is_dm<'a>(&'a self, room: &'a Room) -> futures_util::future::BoxFuture<'a, bool> {
        Box::pin(async move {
            let me = room
                .client()
                .user_id()
                .map(ToString::to_string)
                .unwrap_or_default();
            let direct = direct_rooms(&room.client()).await;
            let own = state_event(room, "m.room.member", &me).await;
            let flagged = own
                .as_ref()
                .and_then(|e| e.pointer("/content/is_direct"))
                .and_then(Value::as_bool)
                == Some(true);
            direct.contains(room.room_id().as_str())
                || flagged
                || room.joined_members_count() + room.invited_members_count() <= 2
        })
    }
}
