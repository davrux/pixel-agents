//! The control bus — the Rust counterpart of `server/src/controlBus.ts`.
//!
//! What the HTTP side tells the world: an admin kicked or disabled somebody, a gallery asset or an
//! avatar was saved, a zone's map was pushed or the zone deleted, a television changed, the quote
//! pool changed, presence changed. The world subscribes with [`ControlBus::subscribe`] and reacts
//! in whatever zone it hosts; every other subscriber ignores what is not theirs.
//!
//! A `tokio::sync::broadcast` channel: a subscriber that lags loses the oldest events (and is told
//! so by `RecvError::Lagged`), which is the right failure for "re-read your state" notifications —
//! a lagging world re-reads everything. A dropped receiver is the unsubscribe, so there is no
//! `off` to forget (AGENTS.md § Memory: the room-retaining emitter leak cannot happen).

use tokio::sync::broadcast;

/// One event the world must react to. Payloads name WHAT changed; the world re-reads the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlEvent {
    /// Disconnect every client of this account (kick, disable, delete). `KICK_EVENT`.
    Kick { user_id: String },
    /// A zone owner invited someone into their private zone. `ZONE_INVITE_EVENT`.
    ZoneInvite {
        target_user_id: String,
        from_user_id: String,
        from_name: String,
        zone_id: String,
        zone_label: String,
    },
    /// The invitee's answer, routed back to the inviter. `ZONE_INVITE_RESULT_EVENT`.
    ZoneInviteResult {
        to_user_id: String,
        accepted: bool,
        by_name: String,
        zone_label: String,
    },
    /// A zone was deleted: the room hosting it reroutes its clients to the default zone.
    ZoneDeleted { zone_id: String },
    /// A shared asset (`character`, `pet`, `furniture`) was saved or reset: re-merge and
    /// rebroadcast the roster (the merged bundle cache was already invalidated).
    AssetChanged { asset_type: String },
    /// One user's own avatar changed: announce that one skin.
    AvatarChanged { user_id: String },
    /// A zone's map was pushed from Tiled: the room hosting it rebuilds from the store.
    ZoneLayoutChanged { zone_id: String },
    /// The online roster changed (read it from [`crate::presence::Presence::list`]).
    Presence,
    /// The talking objects' quote pool was saved (read it from [`crate::quotes::load_quotes`]).
    QuotesChanged,
    /// A television's picture was set or cleared: re-read that one screen from the store.
    TvScreenChanged { zone_id: String, screen: String },
    /// An account was deleted (after `Kick`): drop anything held for it in memory.
    UserDeleted { user_id: String },
}

/// Bound of the channel: notifications are tiny, and a world that falls this far behind re-reads.
const CAPACITY: usize = 1024;

#[derive(Clone)]
pub struct ControlBus {
    tx: broadcast::Sender<ControlEvent>,
}

impl Default for ControlBus {
    fn default() -> Self {
        ControlBus {
            tx: broadcast::channel(CAPACITY).0,
        }
    }
}

impl ControlBus {
    /// Publish. Nobody listening is not an error (no world started yet, or a test).
    pub fn emit(&self, e: ControlEvent) {
        let _ = self.tx.send(e);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ControlEvent> {
        self.tx.subscribe()
    }
}
