//! One open room or thread: the timeline as rows, and everything the composer, the message menu and
//! the attachment dialog do (MATRIX-53..55, 61..63, 71..74, 80, 81). The timeline is matrix-sdk-ui's;
//! the content this client sends is built by [`crate::model::content`] and handed to the send queue as it is,
//! so the requests are the TypeScript client's (matrix.md §3.3).
//!
//! Ported from `native/crates/pa-matrix-model/src/room_vm.rs`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use web_time::Instant;

use crate::rt::JoinHandle;
use crate::session::MatrixClient;
use futures_util::{FutureExt as _, StreamExt as _};
use matrix_sdk::Room;
use matrix_sdk::RoomMemberships;
use matrix_sdk::room::Receipts;
use matrix_sdk::ruma::api::client::media::create_content;
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use matrix_sdk::ruma::api::client::typing::create_typing_event::v3::{Request as TypingRequest, Typing, TypingInfo};
use matrix_sdk::ruma::events::AnyMessageLikeEventContent;
use matrix_sdk::ruma::events::receipt::ReceiptThread;
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;
use matrix_sdk::ruma::{OwnedEventId, OwnedRoomId, OwnedUserId, RoomId};
use matrix_sdk_ui::eyeball_im::VectorDiff;
use matrix_sdk_ui::timeline::{RoomExt as _, SendTarget, Timeline, TimelineEventItemId, TimelineFocus, TimelineItem};
use serde_json::Value;
use tokio::sync::Notify;

use crate::model::attach::{self, AttachError};
use crate::model::compat::{self, MemberEvent, MemberNames, unread};
use crate::model::content::{self, Edit, TextMessage};
use crate::model::counts::CountsHub;
use crate::model::events;
use crate::model::media_cache::MediaCache;
use crate::model::readers::{JoinedMember, ReaderVm, group_readers};
use crate::model::rows::{self, RowCtx};
use crate::model::vm::{Diff, EventRx, EventVm, ModelError, NOT_LOADED, RowKind};

/// Events per back-pagination (store.ts `PAGINATE_LIMIT`).
pub const PAGINATE_LIMIT: u16 = 80;
/// The read-receipt debounce (store.ts `READ_DEBOUNCE_MS`).
pub const READ_DEBOUNCE: Duration = Duration::from_millis(1000);
/// How long one `m.typing` advertisement lives server-side.
pub const TYPING_TIMEOUT: Duration = Duration::from_millis(10_000);
/// How often a still-typing composer refreshes it.
pub const TYPING_REFRESH: Duration = Duration::from_millis(6_000);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Rows mirrored from the SDK's item vector.
#[derive(Default)]
struct Mirror {
    items: Vec<Arc<TimelineItem>>,
    rows: Vec<Option<EventVm>>,
    subs: Vec<tokio::sync::mpsc::UnboundedSender<Vec<Diff<EventVm>>>>,
    ready: bool,
}

impl Mirror {
    fn kept(&self, upto: usize) -> usize {
        self.rows[..upto].iter().filter(|r| r.is_some()).count()
    }
    fn snapshot(&self) -> Vec<EventVm> {
        self.rows.iter().flatten().cloned().collect()
    }
    fn emit(&mut self, diffs: Vec<Diff<EventVm>>) {
        if diffs.is_empty() {
            return;
        }
        self.subs.retain(|s| s.send(diffs.clone()).is_ok());
    }
}

/// What a row mapping needs from the room, refreshed on every batch.
struct Ctx {
    root_reactions: Vec<crate::model::vm::ReactionVm>,
    names: MemberNames,
    joined: bool,
    can_redact_own: bool,
    can_redact_other: bool,
}

#[derive(Default)]
struct State {
    /// `typing: true` stands in this room.
    typing_standing: bool,
    typing_sent_at: Option<Instant>,
    /// Receipts already acknowledged by the server, by key (`main` or the thread root).
    last_read: HashMap<String, String>,
    read_timers: HashMap<String, JoinHandle<()>>,
    hit_start: bool,
    loading: bool,
    error: String,
    uploading: bool,
}

struct Inner {
    client: MatrixClient,
    room: Room,
    room_id: OwnedRoomId,
    timeline: Timeline,
    thread_root: Option<OwnedEventId>,
    mirror: Mutex<Mirror>,
    ctx: Mutex<Option<Arc<Ctx>>>,
    state: Mutex<State>,
    media: Mutex<Option<Arc<MediaCache>>>,
    counts: Mutex<Option<Arc<CountsHub>>>,
    changed: Notify,
    task: Mutex<Option<JoinHandle<()>>>,
    send_typing_pref: Mutex<bool>,
}

/// What an open room knows about its people ([`RoomVm::people`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct People {
    /// `event id -> readers` (MATRIX-52).
    pub readers: HashMap<String, Vec<ReaderVm>>,
    /// `user id -> mxc` of every member this room knows a picture for (MATRIX-44).
    pub avatars: HashMap<String, String>,
}

/// One open room (or thread).
#[derive(Clone)]
pub struct RoomVm {
    inner: Arc<Inner>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(t) = lock(&self.task).take() {
            t.abort();
        }
        for (_, t) in lock(&self.state).read_timers.drain() {
            t.abort();
        }
    }
}

impl RoomVm {
    /// Opens a room's live timeline (threads are shown by their roots only).
    pub async fn open(client: &MatrixClient, room_id: &str) -> Result<RoomVm, ModelError> {
        Self::build(client, room_id, None).await
    }

    /// Opens one thread of a room (MATRIX-80).
    pub async fn open_thread(client: &MatrixClient, room_id: &str, root: &str) -> Result<RoomVm, ModelError> {
        let root: OwnedEventId = root
            .parse()
            .map_err(|_| ModelError::local("That message isn't loaded any more."))?;
        Self::build(client, room_id, Some(root)).await
    }

    async fn build(client: &MatrixClient, room_id: &str, thread: Option<OwnedEventId>) -> Result<RoomVm, ModelError> {
        let id: &RoomId = <&RoomId>::try_from(room_id).map_err(|_| ModelError::local("Not connected."))?;
        let room = client
            .sdk()
            .get_room(id)
            .ok_or_else(|| ModelError::local("Not connected."))?;
        let focus = match &thread {
            Some(root) => TimelineFocus::Thread {
                thread_id: root.clone(),
            },
            None => TimelineFocus::Live {
                hide_threaded_events: true,
            },
        };
        let timeline = room
            .timeline_builder()
            .with_focus(focus)
            // Every `m.room.message` is a row whatever its `msgtype` (matrix.md §3.5.1); the SDK's own
            // filter leaves out message types it does not know.
            .event_filter(|event, rules| {
                use matrix_sdk::ruma::events::{AnySyncMessageLikeEvent, AnySyncTimelineEvent};
                if matrix_sdk_ui::timeline::default_event_filter(event, rules) {
                    return true;
                }
                match event {
                    AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(m)) => {
                        m.as_original().is_some_and(|o| {
                            !matches!(
                                o.content.relates_to,
                                Some(matrix_sdk::ruma::events::room::message::Relation::Replacement(_))
                            )
                        })
                    }
                    _ => false,
                }
            })
            .build()
            .await
            .map_err(|e| ModelError(e.to_string()))?;
        let (items, stream) = timeline.subscribe().await;
        let inner = Arc::new(Inner {
            client: client.clone(),
            room_id: room.room_id().to_owned(),
            room,
            timeline,
            thread_root: thread,
            mirror: Mutex::new(Mirror::default()),
            ctx: Mutex::new(None),
            state: Mutex::new(State::default()),
            media: Mutex::new(None),
            counts: Mutex::new(None),
            changed: Notify::new(),
            task: Mutex::new(None),
            send_typing_pref: Mutex::new(true),
        });
        // The first mapping happens before `open` returns, so `rows()` is never empty by accident.
        inner.refresh_ctx().await;
        {
            let ctx = inner.current_ctx();
            let mut m = lock(&inner.mirror);
            m.items = items.iter().cloned().collect();
            let quotes = rows::quote_index(m.items.iter());
            m.rows = m
                .items
                .iter()
                .map(|i| rows::event_vm(i, &inner.row_ctx(&ctx, &quotes)))
                .collect();
            m.ready = true;
        }
        let weak = Arc::downgrade(&inner);
        let mut was_short = inner.is_short();
        let task = crate::rt::spawn(async move {
            let mut stream = Box::pin(stream);
            while let Some(first) = stream.next().await {
                let mut batches = vec![first];
                // One signal per tick: everything that is already there goes out together.
                while let Some(Some(more)) = stream.next().now_or_never() {
                    batches.push(more);
                }
                let Some(inner) = weak.upgrade() else { break };
                inner.refresh_ctx().await;
                inner.apply(batches.into_iter().flatten().collect());
                inner.changed.notify_waiters();
                // The timeline was EMPTIED under an open room. That is what the first sync after
                // a restart does when it comes back limited: the room had opened with the
                // messages of the store, the gap takes them away, and nothing brought a page
                // back (the room then read "No messages yet"). The rule of opening a room holds
                // for as long as it is open: at most one event loaded means one page is loaded.
                // Only on the way INTO that state, so a page that brings nothing is not asked
                // for again and again.
                let short = inner.is_short();
                if short && !was_short {
                    {
                        let mut s = lock(&inner.state);
                        s.hit_start = false;
                        s.error.clear();
                    }
                    let vm = RoomVm { inner };
                    crate::rt::spawn(async move {
                        let _ = vm.paginate_back().await;
                    });
                }
                was_short = short;
            }
        });
        *lock(&inner.task) = Some(task);
        Ok(RoomVm { inner })
    }

    /// The room id.
    pub fn room_id(&self) -> &str {
        self.inner.room_id.as_str()
    }

    /// The thread root of a thread view.
    pub fn thread_root(&self) -> Option<&str> {
        self.inner.thread_root.as_deref().map(|e| e.as_str())
    }

    /// The rows now.
    pub fn rows(&self) -> Vec<EventVm> {
        lock(&self.inner.mirror).snapshot()
    }

    /// Timeline diffs: a `Reset` with the current rows first, then one batch per tick.
    pub fn timeline(&self) -> EventRx<Vec<Diff<EventVm>>> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut m = lock(&self.inner.mirror);
        let _ = tx.send(vec![Diff::Reset(m.snapshot())]);
        m.subs.push(tx);
        rx
    }

    /// Resolves when the rows changed (tests and the app's redraw wake-up).
    pub async fn changed(&self) {
        self.inner.changed.notified().await;
    }

    /// Loading older messages, whether the start was reached, and the last error (MATRIX-51).
    pub fn pagination(&self) -> (bool, bool, String) {
        let s = lock(&self.inner.state);
        (s.loading, s.hit_start, s.error.clone())
    }

    /// Back-paginates one page of 80 events (room: `/messages`, thread: `/relations`); returns
    /// whether the start was reached.
    pub async fn paginate_back(&self) -> Result<bool, ModelError> {
        {
            let mut s = lock(&self.inner.state);
            if s.loading || s.hit_start {
                return Ok(s.hit_start);
            }
            s.loading = true;
            s.error.clear();
        }
        self.inner.changed.notify_waiters();
        let r = self.inner.timeline.paginate_backwards(PAGINATE_LIMIT).await;
        let mut s = lock(&self.inner.state);
        s.loading = false;
        let out = match r {
            Ok(start) => {
                s.hit_start = start;
                Ok(start)
            }
            Err(e) => {
                s.error = e.to_string();
                Err(ModelError(e.to_string()))
            }
        };
        drop(s);
        self.inner.changed.notify_waiters();
        out
    }

    /// Opening a room with at most one loaded event loads one page (store.ts `openRoom`). The
    /// same rule applies again whenever an open room is emptied (see the task in `build`).
    pub async fn load_first_page_if_short(&self) {
        if self.inner.is_short() {
            let _ = self.paginate_back().await;
        }
    }

    /// Whether the device setting allows advertising our typing (MATRIX-93).
    pub fn set_send_typing(&self, on: bool) {
        *lock(&self.inner.send_typing_pref) = on;
    }

    /// The session's counts hub: a read receipt this room sends is remembered there until the
    /// server's counts follow (`clearLocalUnread`, MATRIX-45).
    pub fn set_counts(&self, hub: Arc<CountsHub>) {
        *lock(&self.inner.counts) = Some(hub);
    }

    /// The media cache uploads are pre-seeded into (MATRIX-74).
    pub fn set_media_cache(&self, cache: Arc<MediaCache>) {
        *lock(&self.inner.media) = Some(cache);
    }

    fn own_id(&self) -> OwnedUserId {
        self.inner
            .client
            .sdk()
            .user_id()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                // A session always has a user id; this branch only keeps the type total.
                <&matrix_sdk::ruma::UserId>::try_from("@unknown:invalid")
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|_| unreachable!())
            })
    }

    fn item_by_event(&self, id: &str) -> Option<Arc<TimelineItem>> {
        let m = lock(&self.inner.mirror);
        m.items
            .iter()
            .find(|i| {
                i.as_event()
                    .and_then(|e| e.event_id())
                    .is_some_and(|e| e.as_str() == id)
            })
            .cloned()
    }

    /// The newest confirmed reply of this thread, for the fallback `m.in_reply_to` (§3.4.2).
    fn newest_confirmed_thread_reply(&self) -> Option<String> {
        let m = lock(&self.inner.mirror);
        m.items.iter().rev().find_map(|i| {
            let e = i.as_event()?;
            if e.send_state().is_some() {
                return None;
            }
            let id = e.event_id()?;
            let json: Value = serde_json::from_str(e.original_json()?.json().get()).ok()?;
            (events::relation_of(&json)?.0 == "m.thread").then(|| id.to_string())
        })
    }

    /// Typing, withdrawn by anything that supersedes the advertisement (send, edit save, close).
    async fn withdraw_typing(&self) {
        self.notify_typing(false).await;
    }

    async fn send_content(&self, mut content: Value) -> Result<(), ModelError> {
        if let Some(root) = &self.inner.thread_root {
            let newest = self.newest_confirmed_thread_reply();
            content::add_thread_relation(&mut content, root.as_str(), newest.as_deref());
        }
        let c: RoomMessageEventContent =
            serde_json::from_value(content).map_err(|e| ModelError(format!("Couldn't send that message: {e}")))?;
        // A failed send becomes a failed echo, never an error here (§6.3).
        if let Err(e) = self
            .inner
            .timeline
            .send(AnyMessageLikeEventContent::RoomMessage(c))
            .await
        {
            tracing::warn!("could not queue a message: {e}");
        }
        Ok(())
    }

    /// Sends a text message (MATRIX-57..59). `formatted` and `mentions` come from the markdown and
    /// mention rules of the composer.
    pub async fn send_text(&self, body: &str, formatted: Option<&str>, mentions: &[String]) -> Result<(), ModelError> {
        self.send_text_inner(body, formatted, mentions, None).await
    }

    /// Sends a reply (MATRIX-61): `m.in_reply_to` only, no fallback text.
    pub async fn reply(
        &self,
        to: &str,
        body: &str,
        formatted: Option<&str>,
        mentions: &[String],
    ) -> Result<(), ModelError> {
        let sender = self
            .item_by_event(to)
            .and_then(|i| i.as_event().map(|e| e.sender().to_string()));
        self.send_text_inner(
            body,
            formatted,
            mentions,
            Some(content::ReplyTo {
                event_id: to.to_owned(),
                sender,
            }),
        )
        .await
    }

    async fn send_text_inner(
        &self,
        body: &str,
        formatted: Option<&str>,
        mentions: &[String],
        reply_to: Option<content::ReplyTo>,
    ) -> Result<(), ModelError> {
        self.withdraw_typing().await;
        let msg = TextMessage {
            body: body.to_owned(),
            formatted: formatted.map(str::to_owned),
            mentions: mentions.to_vec(),
            reply_to,
            own_user: self.own_id().to_string(),
        };
        self.send_content(content::text_content(&msg)).await
    }

    /// Replaces a message of ours (MATRIX-62). A target that is not loaded is
    /// `That message is no longer loaded.`
    pub async fn edit(
        &self,
        id: &str,
        body: &str,
        formatted: Option<&str>,
        mentions: &[String],
    ) -> Result<(), ModelError> {
        let item = self.item_by_event(id).ok_or_else(|| ModelError::local(NOT_LOADED))?;
        self.withdraw_typing().await;
        let current = {
            item.as_event().ok_or_else(|| ModelError::local(NOT_LOADED))?;
            let res_content = lock(&self.inner.mirror)
                .rows
                .iter()
                .flatten()
                .find(|r| r.event_id.as_deref() == Some(id))
                .and_then(|r| match &r.kind {
                    RowKind::Message { content, .. } => Some(content.clone()),
                    RowKind::Encrypted { .. } => None,
                });
            res_content.unwrap_or(Value::Null)
        };
        let edit = Edit {
            original_id: id.to_owned(),
            original_msgtype: current.get("msgtype").and_then(Value::as_str).map(str::to_owned),
            original_mentions: current
                .pointer("/m.mentions/user_ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
            body: body.to_owned(),
            formatted: formatted.map(str::to_owned),
            mentions: mentions.to_vec(),
        };
        let c: RoomMessageEventContent =
            serde_json::from_value(content::edit_content(&edit)).map_err(|e| ModelError(e.to_string()))?;
        self.inner
            .timeline
            .send(AnyMessageLikeEventContent::RoomMessage(c))
            .await
            .map_err(|e| ModelError(e.to_string()))?;
        Ok(())
    }

    /// Toggles a reaction (MATRIX-63): add when it is not mine, take mine away when it is
    /// confirmed, nothing while mine is still pending.
    pub async fn react(&self, id: &str, key: &str) -> Result<(), ModelError> {
        let mine = {
            let m = lock(&self.inner.mirror);
            m.rows
                .iter()
                .flatten()
                .find(|r| r.event_id.as_deref() == Some(id))
                .and_then(|r| r.reactions.iter().find(|x| x.key == key).cloned())
        };
        if mine.as_ref().is_some_and(|r| r.mine && r.pending) {
            return Ok(());
        }
        let eid: OwnedEventId = id.parse().map_err(|_| ModelError::local(NOT_LOADED))?;
        self.inner
            .timeline
            .toggle_reaction(&TimelineEventItemId::EventId(eid), key)
            .await
            .map(|_| ())
            .map_err(|e| ModelError(e.to_string()))
    }

    /// Deletes a message (MATRIX-64): `PUT /redact/{event}/{txn}` with `{}`.
    pub async fn redact(&self, id: &str) -> Result<(), ModelError> {
        let eid: OwnedEventId = id.parse().map_err(|_| ModelError::local(NOT_LOADED))?;
        self.inner
            .timeline
            .redact(&TimelineEventItemId::EventId(eid), None)
            .await
            .map_err(|e| ModelError(e.to_string()))
    }

    /// `Failed — Retry`: resends the same transaction (MATRIX-55).
    pub async fn retry(&self, txn_id: &str) -> Result<(), ModelError> {
        let txn: matrix_sdk::ruma::OwnedTransactionId = txn_id.into();
        let _ = self.inner.room.client().send_queue().set_enabled(true).await;
        self.inner
            .timeline
            .retry_send(&TimelineEventItemId::TransactionId(txn), SendTarget::Event)
            .await
            .map(|_| ())
            .map_err(|e| ModelError(e.to_string()))
    }

    // ------------------------------------------------------------------------------ typing

    /// Advertises (or withdraws) our typing (MATRIX-54): `true` at most once per 6 s while an
    /// advertisement stands, `false` only when one stands. Failures are ignored.
    pub async fn notify_typing(&self, typing: bool) {
        let me = self.own_id();
        let send = {
            let mut s = lock(&self.inner.state);
            if typing {
                if !*lock(&self.inner.send_typing_pref) {
                    return;
                }
                if s.typing_standing && s.typing_sent_at.is_some_and(|t| t.elapsed() < TYPING_REFRESH) {
                    return;
                }
                s.typing_standing = true;
                s.typing_sent_at = Some(Instant::now());
                Some(Typing::Yes(TypingInfo::new(TYPING_TIMEOUT)))
            } else {
                if !s.typing_standing {
                    return;
                }
                s.typing_standing = false;
                s.typing_sent_at = None;
                Some(Typing::No)
            }
        };
        if let Some(t) = send {
            let req = TypingRequest::new(me, self.inner.room_id.clone(), t);
            let _ = self.inner.client.sdk().send(req).await;
        }
    }

    /// Closing the room withdraws a standing advertisement and cancels pending receipts.
    pub async fn close(&self) {
        self.notify_typing(false).await;
        for (_, t) in lock(&self.inner.state).read_timers.drain() {
            t.abort();
        }
    }

    /// Who is typing here: other members only, with their disambiguated names (MATRIX-54).
    pub async fn typing_names(&self, typing_users: &[OwnedUserId]) -> Vec<String> {
        let ctx = self.inner.refresh_ctx().await;
        // The TypeScript lists them in `room.getMembers()` order (the order the member events
        // arrived in), which the store does not keep; the server's own order is a set's, so they are
        // listed by user id, which at least never reshuffles the strip (DEV-MXM-16).
        let mut users: Vec<&OwnedUserId> = typing_users.iter().filter(|u| **u != self.own_id()).collect();
        users.sort();
        users.into_iter().map(|u| ctx.names.name_or_id(u.as_str())).collect()
    }

    /// The typing strip of this room: names of the other members typing, as the SDK reports it.
    pub fn typing(&self) -> EventRx<Vec<String>> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (guard, mut recv) = self.inner.room.subscribe_to_typing_notifications();
        let vm = self.clone();
        crate::rt::spawn(async move {
            let _guard = guard;
            loop {
                // Ends with the receiver, not at the next notification after it: the task holds
                // the room (its timeline included), and a room nobody types in would otherwise
                // stay alive for good after it was closed.
                let users = tokio::select! {
                    r = recv.recv() => match r {
                        Ok(users) => users,
                        Err(_) => break,
                    },
                    _ = tx.closed() => break,
                };
                let names = vm.typing_names(&users).await;
                if tx.send(names).is_err() {
                    break;
                }
            }
        });
        rx
    }

    // ----------------------------------------------------------------------------- readers

    /// Who has read what now (MATRIX-52): `event id -> readers`, joined members only, ours
    /// excluded, ordered by user id. For a thread, the thread's own receipts.
    pub async fn readers(&self) -> HashMap<String, Vec<ReaderVm>> {
        self.people().await.readers
    }

    /// The readers and every member's picture from ONE read of the room's members. The pictures
    /// cover every membership, not only the joined: a message of somebody who has left still
    /// shows the picture this room knows for them (`room.getMember(id).getMxcAvatarUrl()`).
    pub async fn people(&self) -> People {
        let inner = &self.inner;
        let ctx = inner.refresh_ctx().await;
        let everyone = inner
            .room
            .members_no_sync(RoomMemberships::empty())
            .await
            .unwrap_or_default();
        let avatars: HashMap<String, String> = everyone
            .iter()
            .filter_map(|m| Some((m.user_id().to_string(), m.avatar_url()?.to_string())))
            .collect();
        let members: Vec<_> = everyone
            .into_iter()
            .filter(|m| *m.membership() == MembershipState::Join)
            .collect();
        let joined: Vec<JoinedMember> = members
            .iter()
            .map(|m| JoinedMember {
                user_id: m.user_id().to_string(),
                name: ctx.names.name_or_id(m.user_id().as_str()),
                avatar_mxc: m.avatar_url().map(|u| u.to_string()),
            })
            .collect();
        let threads: Vec<ReceiptThread> = match &inner.thread_root {
            None => vec![ReceiptThread::Unthreaded, ReceiptThread::Main],
            Some(root) => vec![ReceiptThread::Thread(root.clone())],
        };
        let mut receipts: HashMap<String, Vec<String>> = HashMap::new();
        for m in &members {
            for t in &threads {
                if let Ok(Some((id, _))) = inner
                    .room
                    .load_user_receipt(matrix_sdk::ruma::events::receipt::ReceiptType::Read, t, m.user_id())
                    .await
                {
                    receipts
                        .entry(m.user_id().to_string())
                        .or_default()
                        .push(id.to_string());
                }
            }
        }
        let rows: Vec<(Option<String>, String)> = self.rows().into_iter().map(|r| (r.event_id, r.sender)).collect();
        let own = self.own_id();
        People {
            readers: group_readers(own.as_str(), &joined, &receipts, &rows),
            avatars,
        }
    }

    /// The readers, now and after every receipt that arrives or timeline change (MATRIX-52).
    pub fn readers_stream(&self) -> EventRx<HashMap<String, Vec<ReaderVm>>> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut people = self.people_stream();
        crate::rt::spawn(async move {
            loop {
                let p = tokio::select! {
                    p = people.recv() => match p {
                        Some(p) => p,
                        None => break,
                    },
                    _ = tx.closed() => break,
                };
                if tx.send(p.readers).is_err() {
                    break;
                }
            }
        });
        rx
    }

    /// [`RoomVm::people`], now and after every receipt that arrives or timeline change. A member
    /// who changes their picture is a timeline row too, so that is covered by the same trigger.
    pub fn people_stream(&self) -> EventRx<People> {
        use matrix_sdk::ruma::events::receipt::SyncReceiptEvent;
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (poke_tx, mut poke) = tokio::sync::mpsc::unbounded_channel::<()>();
        let p2 = poke_tx.clone();
        let handle = self
            .inner
            .client
            .sdk()
            .add_room_event_handler(&self.inner.room_id, move |_: SyncReceiptEvent| {
                let _ = p2.send(());
                async {}
            });
        let mut rows = self.timeline();
        let vm = self.clone();
        crate::rt::spawn(async move {
            let client = vm.inner.client.sdk().clone();
            let _ = poke_tx.send(());
            loop {
                // `tx.closed()` ends the task with its receiver. Neither of the other two ever
                // closes while the room lives (the receipt handler holds a poke sender, and the
                // rows come from this room's own mirror), so without it a closed room stayed alive,
                // timeline and all, until the next receipt or message arrived in it.
                tokio::select! {
                    p = poke.recv() => if p.is_none() { break },
                    r = rows.recv() => if r.is_none() { break },
                    _ = tx.closed() => break,
                }
                // One recompute for everything that is already queued.
                while poke.try_recv().is_ok() {}
                while rows.try_recv().is_ok() {}
                if tx.send(vm.people().await).is_err() {
                    break;
                }
            }
            client.remove_event_handler(handle);
        });
        rx
    }

    // ----------------------------------------------------------------------------- receipts

    fn read_key(&self) -> String {
        self.inner
            .thread_root
            .as_ref()
            .map_or_else(|| self.inner.room_id.to_string(), ToString::to_string)
    }

    /// The event a receipt has to point at now, with its thread (§4.8): for the main timeline the
    /// last event of the live timeline of any type, for a thread the newest event that is the root
    /// or carries an `m.thread` relation.
    pub async fn read_target(&self) -> Option<(String, unread::ReceiptThreadId)> {
        let (cache, _handles) = self
            .inner
            .client
            .sdk()
            .event_cache()?
            .room(&self.inner.room_id)
            .await
            .ok()?;
        let all: Vec<Value> = cache
            .events()
            .await
            .ok()?
            .iter()
            .filter_map(|e| serde_json::from_str(e.raw().json().get()).ok())
            .collect();
        let classified = events::classify(&all);
        match &self.inner.thread_root {
            None => {
                let main: Vec<_> = classified
                    .into_iter()
                    .filter(|e| e.thread_root.is_none() || e.is_thread_root)
                    .collect();
                let t = unread::main_read_target(&main)?;
                Some((t.id.clone(), compat::thread_id_for_receipt(t)))
            }
            Some(root) => {
                let thread: Vec<_> = classified
                    .into_iter()
                    .filter(|e| e.thread_root.as_deref() == Some(root.as_str()))
                    .collect();
                let t = unread::thread_read_target(root.as_str(), &thread)?;
                Some((t.id.clone(), compat::thread_id_for_receipt(t)))
            }
        }
    }

    /// Schedules the read receipt for the newest event (MATRIX-53): debounced 1 s per room or
    /// thread, skipped when that event was already acknowledged, the fully-read marker moved in
    /// parallel for the main timeline. Call after a render at the bottom of the timeline while the
    /// app is visible.
    pub fn mark_read(&self) {
        let key = self.read_key();
        let vm = self.clone();
        let k2 = key.clone();
        let handle = crate::rt::spawn(async move {
            crate::rt::sleep(READ_DEBOUNCE).await;
            vm.send_read_now(&k2).await;
        });
        if let Some(old) = lock(&self.inner.state).read_timers.insert(key, handle) {
            old.abort();
        }
    }

    /// The receipt itself, without the debounce.
    pub async fn send_read_now(&self, key: &str) {
        let Some((target, thread)) = self.read_target().await else {
            return;
        };
        if lock(&self.inner.state).last_read.get(key) == Some(&target) {
            return;
        }
        let Ok(eid) = target.parse::<OwnedEventId>() else {
            return;
        };
        let rthread = match &thread {
            unread::ReceiptThreadId::Main => ReceiptThread::Main,
            unread::ReceiptThreadId::Thread(root) => match root.parse() {
                Ok(r) => ReceiptThread::Thread(r),
                Err(_) => return,
            },
        };
        // Both requests go out together; the marker's failure is ignored and never retried.
        if self.inner.thread_root.is_none() {
            let room = self.inner.room.clone();
            let marker = eid.clone();
            crate::rt::spawn(async move {
                let _ = room
                    .send_multiple_receipts(Receipts::new().fully_read_marker(marker))
                    .await;
            });
        }
        if self
            .inner
            .room
            .send_single_receipt(ReceiptType::Read, rthread, eid)
            .await
            .is_ok()
        {
            if let Some(hub) = lock(&self.inner.counts).clone() {
                hub.record_read(self.inner.room_id.as_str(), key, &target);
            }
            lock(&self.inner.state).last_read.insert(key.to_owned(), target);
        }
    }

    // ----------------------------------------------------------------------------- upload

    /// Sends a picture or a file (MATRIX-70..73): size cap, sniffing, encryption in an encrypted
    /// room, upload with `progress(percent)`, then the message. Upload errors are returned
    /// display-ready (§4.11); a failed send is only a failed echo row.
    pub async fn upload(
        &self,
        name: &str,
        declared_type: &str,
        bytes: Vec<u8>,
        progress: Option<Arc<dyn Fn(u32) + Send + Sync>>,
    ) -> Result<(), ModelError> {
        {
            let mut s = lock(&self.inner.state);
            if s.uploading {
                return Err(ModelError::local("Still sending the last file…"));
            }
            s.uploading = true;
        }
        let r = self.upload_inner(name, declared_type, bytes, progress).await;
        lock(&self.inner.state).uploading = false;
        let content = r?;
        self.send_content(content).await
    }

    async fn upload_inner(
        &self,
        name: &str,
        declared_type: &str,
        bytes: Vec<u8>,
        progress: Option<Arc<dyn Fn(u32) + Send + Sync>>,
    ) -> Result<Value, ModelError> {
        if bytes.len() > attach::MAX_FILE_BYTES {
            return Err(ModelError::local("That file is too big (limit 50 MB)."));
        }
        let sniffed = attach::sniff_image(&bytes);
        let (what, clean_name, mimetype, info) = if let Some(s) = sniffed {
            if bytes.len() > attach::MAX_IMAGE_BYTES {
                return Err(ModelError::local("That picture is too big (limit 16 MB)."));
            }
            let n = attach::sanitize_filename(name, attach::default_picture_name(s.mimetype));
            (
                "picture",
                n,
                s.mimetype.to_owned(),
                serde_json::json!({"mimetype": s.mimetype, "size": bytes.len(), "w": s.w, "h": s.h}),
            )
        } else {
            let t = attach::declared_type(declared_type);
            let n = attach::sanitize_filename(name, "file");
            (
                "file",
                n,
                t.clone(),
                serde_json::json!({"mimetype": t, "size": bytes.len()}),
            )
        };
        let encrypted = lock(&self.inner.ctx).as_ref().is_some() && self.room_is_encrypted().await;
        let seed = bytes.clone();
        let (body, content_type, filename, file) = if encrypted {
            // AES and SHA-256 over up to 50 MiB: off the two I/O workers.
            let e = crate::rt::blocking(move || attach::encrypt_attachment(&bytes))
                .await
                .map_err(|_| ModelError::local("Couldn't encrypt that file."))?
                .map_err(|e| ModelError(e.0))?;
            (e.ciphertext, "application/octet-stream".to_owned(), None, Some(e.file))
        } else {
            (bytes, mimetype.clone(), Some(clean_name.clone()), None)
        };
        let mut req = create_content::v3::Request::new(body);
        req.content_type = Some(content_type);
        req.filename = filename;
        let total = req.file.len();
        let send = self.inner.client.sdk().send(req).with_request_config(
            matrix_sdk::config::RequestConfig::new().timeout(Duration::from_secs(60 + (total as u64 / 50_000))),
        );
        if let Some(cb) = progress {
            let mut sub = send.subscribe_to_send_progress();
            crate::rt::spawn(async move {
                while let Some(p) = sub.next().await {
                    let pct = if p.total == 0 {
                        0
                    } else {
                        ((p.current as f64 / p.total as f64) * 100.0).round() as u32
                    };
                    cb(pct);
                }
            });
        }
        let resp = send.await.map_err(|e| upload_error(&e, what))?;
        let mxc = resp.content_uri.to_string();
        if let Some(cache) = lock(&self.inner.media).clone() {
            cache.seed(&mxc, seed);
        }
        let mut content = serde_json::json!({
            "msgtype": if sniffed.is_some() { "m.image" } else { "m.file" },
            "body": clean_name,
            "info": info,
        });
        match file {
            Some(mut f) => {
                f.url = mxc;
                content["file"] = f.to_json();
            }
            None => content["url"] = Value::String(mxc),
        }
        Ok(content)
    }

    async fn room_is_encrypted(&self) -> bool {
        self.inner
            .room
            .get_state_event(matrix_sdk::ruma::events::StateEventType::RoomEncryption, "")
            .await
            .ok()
            .flatten()
            .is_some()
    }
}

/// `uploadError` (media.ts:832-843): the wording of an upload failure, which is not the MATRIX-13
/// mapping.
fn upload_error(e: &matrix_sdk::HttpError, what: &str) -> ModelError {
    if let Some(kind) = e.client_api_error_kind() {
        match kind.errcode().to_string().as_str() {
            "M_TOO_LARGE" => {
                return ModelError(format!("The homeserver rejected that {what} as too large."));
            }
            "M_FORBIDDEN" => {
                return ModelError("The homeserver won't accept uploads from this account.".into());
            }
            _ => {}
        }
    }
    if matches!(e, matrix_sdk::HttpError::Reqwest(_)) {
        return ModelError(format!("Couldn't reach the homeserver to upload that {what}."));
    }
    let text = e.to_string();
    if text.is_empty() {
        ModelError("Couldn't send that file.".into())
    } else {
        ModelError(text)
    }
}

impl From<AttachError> for ModelError {
    fn from(e: AttachError) -> Self {
        ModelError(e.0)
    }
}

impl Inner {
    /// At most one event is loaded: the state in which a page is fetched without being asked.
    fn is_short(&self) -> bool {
        lock(&self.mirror)
            .items
            .iter()
            .filter(|i| i.as_event().is_some())
            .count()
            <= 1
    }

    fn current_ctx(&self) -> Arc<Ctx> {
        lock(&self.ctx).clone().unwrap_or_else(|| {
            Arc::new(Ctx {
                root_reactions: Vec::new(),
                names: MemberNames::default(),
                joined: false,
                can_redact_own: false,
                can_redact_other: false,
            })
        })
    }

    fn row_ctx<'a>(&'a self, ctx: &'a Ctx, quotes: &'a rows::QuoteIndex) -> RowCtx<'a> {
        RowCtx {
            own_user: self.client.sdk().user_id().map_or("", |u| u.as_str()),
            names: &ctx.names,
            joined: ctx.joined,
            can_redact_own: ctx.can_redact_own,
            can_redact_other: ctx.can_redact_other,
            in_thread: self.thread_root.is_some(),
            quotes,
            root_reactions: &ctx.root_reactions,
            thread_root: self.thread_root.as_deref().map(|e| e.as_str()),
        }
    }

    async fn refresh_ctx(&self) -> Arc<Ctx> {
        let members = self
            .room
            .members_no_sync(RoomMemberships::all())
            .await
            .unwrap_or_default();
        let events: Vec<MemberEvent> = members
            .iter()
            .map(|m| MemberEvent {
                user_id: m.user_id().to_string(),
                membership: m.membership().to_string(),
                displayname: m.display_name().map(str::to_owned),
            })
            .collect();
        let me = self.client.sdk().user_id().map(ToOwned::to_owned);
        let (own, other) = match &me {
            Some(me) => match self.room.get_member_no_sync(me).await {
                Ok(Some(m)) => (m.can_redact_own(), m.can_redact_other()),
                _ => (false, false),
            },
            None => (false, false),
        };
        let names = MemberNames::new(&events);
        let root_reactions = self.root_reactions(&names).await;
        let ctx = Arc::new(Ctx {
            root_reactions,
            names,
            joined: self.room.state() == matrix_sdk::RoomState::Joined,
            can_redact_own: own,
            can_redact_other: other,
        });
        *lock(&self.ctx) = Some(ctx.clone());
        ctx
    }

    /// The reactions to the root of the open thread, from the event cache (`collectReactions` over the
    /// relations the room knows).
    async fn root_reactions(&self, names: &MemberNames) -> Vec<crate::model::vm::ReactionVm> {
        use matrix_sdk::ruma::events::relation::RelationType;
        let Some(root) = &self.thread_root else {
            return Vec::new();
        };
        let Some(ec) = self.client.sdk().event_cache() else {
            return Vec::new();
        };
        let Ok((cache, _handles)) = ec.room(&self.room_id).await else {
            return Vec::new();
        };
        let Ok(rels) = cache
            .find_event_relations(root, Some(vec![RelationType::Annotation]))
            .await
        else {
            return Vec::new();
        };
        let me = self.client.user_id();
        let mut list = Vec::new();
        for e in &rels {
            let Ok(v) = serde_json::from_str::<Value>(e.raw().json().get()) else {
                continue;
            };
            if v.pointer("/unsigned/redacted_because").is_some()
                || v.get("type").and_then(Value::as_str) != Some("m.reaction")
            {
                continue;
            }
            let (Some((rt, target)), Some(sender)) = (events::relation_of(&v), v.get("sender").and_then(Value::as_str))
            else {
                continue;
            };
            let key = v
                .pointer("/content/m.relates_to/key")
                .and_then(Value::as_str)
                .unwrap_or("");
            if rt == "m.annotation" {
                list.push(crate::model::text::ReactionEvent {
                    id: v.get("event_id").and_then(Value::as_str).unwrap_or("").to_owned(),
                    sender: sender.to_owned(),
                    target,
                    key: key.to_owned(),
                });
            }
        }
        crate::model::text::collect_reactions(&list, &me, &|u| names.name_or_id(u))
            .into_iter()
            .flat_map(|(_, rs)| rs)
            .map(|r| crate::model::vm::ReactionVm {
                pending: r.pending(),
                key: r.key,
                count: r.count,
                mine: r.mine,
                sender_names: r.sender_names,
            })
            .collect()
    }

    /// Applies SDK diffs to the mirror and emits the translated ones.
    fn apply(&self, diffs: Vec<VectorDiff<Arc<TimelineItem>>>) {
        let ctx = self.current_ctx();
        let mut m = lock(&self.mirror);
        let mut out: Vec<Diff<EventVm>> = Vec::new();
        for d in diffs {
            // Mapping uses the window as it is after the diff, so apply to `items` first.
            match d {
                VectorDiff::Append { values } => {
                    for v in values {
                        m.items.push(v);
                        let row = self.map_last(&m, &ctx);
                        m.rows.push(row.clone());
                        if let Some(r) = row {
                            out.push(Diff::PushBack(r));
                        }
                    }
                }
                VectorDiff::Clear => {
                    m.items.clear();
                    m.rows.clear();
                    out.push(Diff::Reset(Vec::new()));
                }
                VectorDiff::PushFront { value } => {
                    m.items.insert(0, value);
                    let row = self.map_at(&m, 0, &ctx);
                    m.rows.insert(0, row.clone());
                    if let Some(r) = row {
                        out.push(Diff::PushFront(r));
                    }
                }
                VectorDiff::PushBack { value } => {
                    m.items.push(value);
                    let row = self.map_last(&m, &ctx);
                    m.rows.push(row.clone());
                    if let Some(r) = row {
                        out.push(Diff::PushBack(r));
                    }
                }
                VectorDiff::PopFront => {
                    m.items.remove(0);
                    if m.rows.remove(0).is_some() {
                        out.push(Diff::Remove(0));
                    }
                }
                VectorDiff::PopBack => {
                    m.items.pop();
                    if m.rows.pop().is_some_and(|r| r.is_some()) {
                        let k = m.rows.iter().filter(|r| r.is_some()).count();
                        out.push(Diff::Remove(k));
                    }
                }
                VectorDiff::Insert { index, value } => {
                    m.items.insert(index, value);
                    let row = self.map_at(&m, index, &ctx);
                    let k = m.kept(index);
                    m.rows.insert(index, row.clone());
                    if let Some(r) = row {
                        out.push(Diff::Insert(k, r));
                    }
                }
                VectorDiff::Set { index, value } => {
                    m.items[index] = value;
                    let row = self.map_at(&m, index, &ctx);
                    let k = m.kept(index);
                    let old = std::mem::replace(&mut m.rows[index], row.clone());
                    match (old.is_some(), row) {
                        (true, Some(r)) => out.push(Diff::Set(k, r)),
                        (true, None) => out.push(Diff::Remove(k)),
                        (false, Some(r)) => out.push(Diff::Insert(k, r)),
                        (false, None) => {}
                    }
                }
                VectorDiff::Remove { index } => {
                    m.items.remove(index);
                    let k = m.kept(index);
                    if m.rows.remove(index).is_some() {
                        out.push(Diff::Remove(k));
                    }
                }
                VectorDiff::Truncate { length } => {
                    m.items.truncate(length);
                    m.rows.truncate(length);
                    out.push(Diff::Reset(m.snapshot()));
                }
                VectorDiff::Reset { values } => {
                    m.items = values.iter().cloned().collect();
                    let quotes = rows::quote_index(m.items.iter());
                    m.rows = m
                        .items
                        .iter()
                        .map(|i| rows::event_vm(i, &self.row_ctx(&ctx, &quotes)))
                        .collect();
                    out.push(Diff::Reset(m.snapshot()));
                }
            }
        }
        // A reply's quote, a reaction chip or a thread summary of an UNCHANGED row can depend on a
        // row that changed (an edited target): refresh the rows that carry such a dependency.
        let quotes = rows::quote_index(m.items.iter());
        for i in 0..m.items.len() {
            let Some(old) = m.rows[i].clone() else {
                continue;
            };
            if old.reply.is_none() {
                continue;
            }
            let new = rows::event_vm(&m.items[i], &self.row_ctx(&ctx, &quotes));
            if new.as_ref() != Some(&old) {
                let k = m.kept(i);
                m.rows[i] = new.clone();
                match new {
                    Some(r) => out.push(Diff::Set(k, r)),
                    None => out.push(Diff::Remove(k)),
                }
            }
        }
        m.emit(out);
    }

    fn map_at(&self, m: &Mirror, index: usize, ctx: &Ctx) -> Option<EventVm> {
        let quotes = rows::quote_index(m.items.iter());
        rows::event_vm(&m.items[index], &self.row_ctx(ctx, &quotes))
    }

    fn map_last(&self, m: &Mirror, ctx: &Ctx) -> Option<EventVm> {
        self.map_at(m, m.items.len() - 1, ctx)
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    //! A room that was closed is released: the tasks behind its streams end with their receivers,
    //! not at the next event that happens to arrive in it. They hold the room, its timeline
    //! included, so a room nobody writes or types in stayed in memory for good after a visit.
    use std::sync::Arc;
    use std::time::Duration;

    use matrix_sdk::ruma::room_id;
    use matrix_sdk::test_utils::mocks::MatrixMockServer;

    use super::RoomVm;
    use crate::session::{MatrixClient, SdkNames};

    #[tokio::test(flavor = "multi_thread")]
    async fn closing_a_room_releases_it_without_another_event() {
        let server = MatrixMockServer::new().await;
        let sdk = server.client_builder().build().await;
        let room = room_id!("!room:localhost");
        server.mock_room_state_encryption().plain().mount().await;
        server.sync_joined_room(&sdk, room.to_owned()).await;
        let client = MatrixClient::from_parts(sdk, "tester", &server.server().uri(), Arc::new(SdkNames));

        let vm = RoomVm::open(&client, room.as_str()).await.unwrap();
        let streams = (vm.typing(), vm.people_stream(), vm.readers_stream());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(Arc::strong_count(&vm.inner) > 1, "the streams hold the room while they are read");
        vm.close().await;
        drop(streams);
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&vm.inner) > 1 {
            assert!(
                std::time::Instant::now() < end,
                "{} handles still hold the closed room",
                Arc::strong_count(&vm.inner)
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}
