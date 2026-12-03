//! The view-model vocabulary: what the room list, the timeline and the threads list hand to the
//! views. Mirrors `MxRoom`, `MxEvent` and `MxThreadInfo` of the TypeScript store
//! (`client/src/matrix/types.ts`) so the views port one-to-one.
//!
//! Ported from `native/crates/pa-matrix-model/src/vm.rs`.

use serde_json::Value;

use crate::model::attach::{FileContent, ImageContent};

/// Event stream.
pub type EventRx<T> = tokio::sync::mpsc::UnboundedReceiver<T>;

/// A vector diff over the rows (matrix-sdk-ui's `VectorDiff`, decoupled and filtered to the rows
/// that are drawn).
#[derive(Debug, Clone, PartialEq)]
pub enum Diff<T> {
    /// Replace all.
    Reset(Vec<T>),
    /// Insert at index.
    Insert(usize, T),
    /// Set at index.
    Set(usize, T),
    /// Remove at index.
    Remove(usize),
    /// Prepend (back-pagination).
    PushFront(T),
    /// Append.
    PushBack(T),
}

impl<T: Clone> Diff<T> {
    /// Applies the diff to a list (what a view keeps).
    pub fn apply(&self, list: &mut Vec<T>) {
        match self {
            Diff::Reset(v) => *list = v.clone(),
            Diff::Insert(i, v) => list.insert(*i, v.clone()),
            Diff::Set(i, v) => list[*i] = v.clone(),
            Diff::Remove(i) => {
                list.remove(*i);
            }
            Diff::PushFront(v) => list.insert(0, v.clone()),
            Diff::PushBack(v) => list.push(v.clone()),
        }
    }
}

/// Membership of the signed-in user in a listed room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
    /// Joined.
    Join,
    /// Invited.
    Invite,
}

/// One row of the room list (`MxRoom`).
#[derive(Debug, Clone, PartialEq)]
pub struct RoomRowVm {
    /// Room id.
    pub room_id: String,
    /// `join` or `invite` (left rooms are not listed, MATRIX-36).
    pub membership: Membership,
    /// Display name (matrix-js-sdk's algorithm, MATRIX-43).
    pub name: String,
    /// Direct chat (MATRIX-37).
    pub is_dm: bool,
    /// Invitation (`membership == Invite`).
    pub is_invite: bool,
    /// Encrypted (an `m.room.encryption` state event).
    pub encrypted: bool,
    /// Joined member count.
    pub joined_count: u32,
    /// Invited member count.
    pub invited_count: u32,
    /// Unread count: the room's own plus every thread's (MATRIX-45).
    pub unread: u32,
    /// Highlight count, same sum.
    pub highlight: u32,
    /// Preview line (MATRIX-42), `""` when nothing is previewable.
    pub preview: String,
    /// Timestamp of the previewed event, 0 when none.
    pub last_ts: u64,
    /// Inviter's id for an invitation.
    pub inviter_id: String,
    /// Inviter's name for an invitation.
    pub inviter_name: String,
    /// The invitation was flagged `is_direct`.
    pub invite_is_direct: bool,
    /// The room's own picture, else the other member's for a two-person room (MATRIX-44).
    pub avatar_mxc: Option<String>,
}

/// Local echo state (MATRIX-55).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SendState {
    /// Confirmed by the server.
    #[default]
    Sent,
    /// Not confirmed yet (queued, sending, or sent and waiting for the remote echo).
    Sending,
    /// Failed: `Failed — Retry` is offered.
    Failed(String),
}

/// Why an event could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecryptError {
    /// matrix-js-sdk failure code (the row's tooltip).
    pub code: String,
    /// The line shown.
    pub text: String,
    /// `Unlock` or `Verify` link, if any.
    pub action: Option<crate::session::utd::UtdAction>,
}

/// What a row shows.
#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    /// A readable message.
    Message {
        /// `msgtype`, `m.text` when absent.
        msgtype: String,
        /// Plain body (reply fallback stripped), `""` when absent.
        body: String,
        /// `formatted_body` when `format` is `org.matrix.custom.html`.
        formatted: Option<String>,
        /// The current content (the newest edit's `m.new_content` when edited), reply fallback
        /// stripped from `body`.
        content: Value,
        /// A validated picture.
        image: Option<Box<ImageContent>>,
        /// A validated attachment.
        file: Option<Box<FileContent>>,
    },
    /// Decrypting or failed to decrypt.
    Encrypted {
        /// Still being decrypted.
        decrypting: bool,
        /// Definitive failure.
        error: Option<DecryptError>,
    },
}

/// One reaction chip (MATRIX-63).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionVm {
    /// The annotation key.
    pub key: String,
    /// Distinct senders.
    pub count: u32,
    /// I am one of them.
    pub mine: bool,
    /// Mine and not confirmed yet: toggling it does nothing (§3.4.6).
    pub pending: bool,
    /// Display names of the senders, in the order their reactions arrived.
    pub sender_names: Vec<String>,
}

/// The quote above a reply (MATRIX-61).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyVm {
    /// The replied-to event.
    pub event_id: String,
    /// Its sender, `""` when not loaded.
    pub sender: String,
    /// The sender's name in this room.
    pub sender_name: String,
    /// `previewText` of the target.
    pub text: String,
    /// The target is not in the loaded window.
    pub missing: bool,
}

/// The summary under a thread root, and one row of the threads list (`MxThreadInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThreadInfoVm {
    /// The root's event id.
    pub root_id: String,
    /// Number of replies.
    pub count: u32,
    /// Preview of the root.
    pub root_preview: String,
    /// Name of the root's sender.
    pub root_sender_name: String,
    /// Timestamp of the newest reply, 0 when none is loaded.
    pub last_ts: u64,
    /// Name of the newest reply's sender.
    pub last_sender_name: String,
    /// Preview of the newest reply.
    pub last_preview: String,
    /// We are in the thread.
    pub participated: bool,
    /// Unread count of the thread.
    pub unread: u32,
    /// Highlight count of the thread.
    pub highlight: u32,
}

/// One timeline row (`MxEvent`).
#[derive(Debug, Clone, PartialEq)]
pub struct EventVm {
    /// The event id once confirmed.
    pub event_id: Option<String>,
    /// The transaction id of a local echo.
    pub txn_id: Option<String>,
    /// Sender mxid.
    pub sender: String,
    /// Sender name in this room (matrix-js-sdk's, MATRIX-43).
    pub sender_name: String,
    /// `origin_server_ts` (local time for an echo).
    pub ts: u64,
    /// Echo state.
    pub echo: SendState,
    /// Deleted remotely or by a redaction of ours in flight.
    pub redacted: bool,
    /// An edit has been applied.
    pub edited: bool,
    /// Drawn inside a thread view.
    pub in_thread: bool,
    /// What is drawn.
    pub kind: RowKind,
    /// Reaction chips.
    pub reactions: Vec<ReactionVm>,
    /// The quote of a reply.
    pub reply: Option<ReplyVm>,
    /// The thread summary on a root (main timeline only).
    pub thread: Option<ThreadInfoVm>,
    /// We may edit it: own, confirmed, readable, an editable `msgtype`.
    pub can_edit: bool,
    /// We may redact it.
    pub can_redact: bool,
}

impl EventVm {
    /// The row identity: the transaction id of an echo, then the event id (timeline.ts:1643).
    pub fn key(&self) -> String {
        self.txn_id
            .clone()
            .or_else(|| self.event_id.clone())
            .unwrap_or_default()
    }
}

/// The scaffold's name for a timeline row.
pub type RowVm = EventVm;

/// Errors of the model, display-ready.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ModelError(pub String);

impl ModelError {
    /// A local error whose words are shown as they are (MATRIX-101, DEV-MXS-01).
    pub fn local(s: impl Into<String>) -> ModelError {
        ModelError(s.into())
    }
}

/// `That message is no longer loaded.`
pub const NOT_LOADED: &str = "That message is no longer loaded.";
