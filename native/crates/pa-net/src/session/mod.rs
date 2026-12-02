//! WIRE-01 .. WIRE-04, WIRE-13 .. WIRE-16, WIRE-39, WIRE-40, WIRE-45, WIRE-46, WIRE-51, UI-15:
//! the room session. Matchmake, the WebSocket (yawc, permessage-deflate, pings answered), the
//! JOIN_ROOM acknowledgement, the decoded state, close-code classification, kick, an SDK-like
//! reconnection, the server-gone health poll, the 10-message send buffer, the 12 MiB frame limit
//! and a deliberate teardown that is never classified as a drop.
//!
//! The join path has 30 s timeouts on each of its three waits (DEV-22; the original has none).

mod classify;
pub(crate) mod conn;
mod health;
mod run;

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use pa_wire::{ClientMsg, SchemaDecoder};
use tokio::sync::{mpsc, watch};

pub use classify::{
    CloseClass, KICK_CLOSE_CODE, classify_close, classify_join_error, is_auth, is_forbidden,
    is_zone_locked,
};
pub use health::HealthSchedule;

use crate::{EventRx, Http, tls::TrustPrompt};

/// Why a join failed (WIRE-13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinFailure {
    /// Bad or missing bearer: sign in again.
    Auth,
    /// Zone is private and we are not on its list: fall back to the default zone.
    Forbidden,
    /// Zone password needed / wrong: a status line only, nothing prompts for one.
    ZoneLocked,
    /// A join step timed out (DEV-22).
    Timeout,
    /// The server's certificate needs the user's decision (TOFU); retry after an accept.
    Untrusted(TrustPrompt),
    /// Anything else, with the message: `connection failed: <message>`.
    Other(String),
}

/// Why the session closed (WIRE-14..16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseReason {
    /// We closed it.
    Deliberate,
    /// 4100: kicked (password change, /kick, /delete). Never reconnected.
    Kicked,
    /// Unexpected end: the overlay shows and the health poll runs; [`SessionEvent::ServerBack`]
    /// follows when `/health` answers.
    ServerGone,
    /// The server ended it with this code and nothing is to be shown (1000).
    Code(u16),
}

/// What a room session reports.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    /// Joined; the schema decoder is ready ([`SessionHandle::mirror`]).
    Joined,
    /// State events from a full state or patch. The mirror already holds the state AFTER this
    /// frame (and possibly after later ones: events say what to look at, the mirror says what is).
    State(Vec<pa_wire::StateEvent>),
    /// A room message.
    Message(pa_wire::ServerMsg),
    /// A decode failure (reported once per kind).
    DecodeReport(pa_wire::DecodeReport),
    /// Reconnecting after a drop (no overlay is shown for this).
    Reconnecting,
    /// Reconnected (re-send workStatus/voiceChannel).
    Reconnected,
    /// Join failed.
    JoinFailed(JoinFailure),
    /// Closed.
    Closed(CloseReason),
    /// `/health` answered after [`CloseReason::ServerGone`]: restart the session (same zone,
    /// `arrive` false). The stream ends after this.
    ServerBack,
    /// A message was not sent because its frame would exceed the server's 12 MiB limit, which
    /// would have closed the socket with 1009 (WIRE-46).
    SendRefused {
        /// The message type.
        ty: &'static str,
        /// The frame size that was refused.
        bytes: usize,
    },
}

/// Join parameters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JoinOptions {
    /// Zone id.
    pub zone: String,
    /// The player actively entered this zone (menu or portal): the server lands them at the
    /// arrival tile instead of where they last stood. One-shot, decided by the caller.
    pub arrive: bool,
    /// Zone password.
    pub password: Option<String>,
}

/// The SDK's reconnection rule (`Reconnection.ts`): which closes it applies to is
/// [`classify_close`]; how often and how long it waits is this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectPolicy {
    /// Attempts before giving up (the SDK: 15).
    pub max_retries: u32,
    /// Initial delay of the backoff (the SDK: 100 ms): attempt `n` waits
    /// `clamp(2^n * delay, min_delay, max_delay)`.
    pub delay: Duration,
    /// Lower clamp (100 ms).
    pub min_delay: Duration,
    /// Upper clamp (5 s).
    pub max_delay: Duration,
    /// A session that was up for less than this is not retried at all (5 s).
    pub min_uptime: Duration,
    /// Each attempt's own bound for connecting and waiting for JOIN_ROOM.
    pub attempt_timeout: Duration,
}

impl ReconnectPolicy {
    /// The SDK's defaults: 15 attempts, 100 ms doubling to 5 s, minimum uptime 5 s. Against this
    /// server no attempt can succeed (the room holds no seat for a dropped client), so this is
    /// 50 silent seconds before the overlay: parity, not a recommendation.
    pub fn sdk() -> ReconnectPolicy {
        ReconnectPolicy {
            max_retries: 15,
            delay: Duration::from_millis(100),
            min_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(5),
            min_uptime: Duration::from_secs(5),
            attempt_timeout: Duration::from_secs(30),
        }
    }

    /// One immediate attempt with the SDK's reconnect token (DEV-NET-2): the observable outcome
    /// against this server is the same (the retry is refused with 524/4003, or the connect
    /// fails) without the silent minute before the overlay. The default.
    pub fn once() -> ReconnectPolicy {
        ReconnectPolicy {
            max_retries: 1,
            delay: Duration::ZERO,
            min_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
            min_uptime: Duration::from_secs(5),
            attempt_timeout: Duration::from_secs(10),
        }
    }

    /// No reconnection at all.
    pub fn none() -> ReconnectPolicy {
        ReconnectPolicy {
            max_retries: 0,
            ..ReconnectPolicy::once()
        }
    }

    /// The wait before attempt `n` (1-based).
    pub fn backoff(&self, n: u32) -> Duration {
        let raw = self.delay.saturating_mul(2u32.saturating_pow(n.min(30)));
        raw.max(self.min_delay).min(self.max_delay)
    }
}

/// How a session behaves; [`SessionConfig::default`] is what the app uses.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Bound on each wait of the join path: the matchmake POST, the WebSocket connect and the wait
    /// for JOIN_ROOM (DEV-22).
    pub join_timeout: Duration,
    /// Offer permessage-deflate (the server compresses frames of 4 KiB and up when it is
    /// negotiated, and `layoutLoaded` is 100 KB to 1 MB).
    pub deflate: bool,
    /// What to do about a drop that looks reconnectable.
    pub reconnect: ReconnectPolicy,
    /// When to probe `/health` after the session is gone.
    pub health: HealthSchedule,
    /// Largest frame this client sends (the server's `maxPayload`, 12 MiB).
    pub max_send_frame: usize,
    /// Largest message this client accepts.
    pub max_recv_frame: usize,
    /// Messages kept while the socket is not open (the SDK: 10, oldest dropped).
    pub send_buffer: usize,
    /// A socket that delivers nothing (not even the server's ping, every 3 s) for this long is
    /// dropped as if it had closed abnormally (DEV-NET-6): a half-open connection after a sleep or
    /// a lost route would otherwise sit in "connected" until TCP gives up, minutes later.
    pub idle_timeout: Duration,
}

/// The server's `MAX_WS_PAYLOAD_BYTES` (WIRE-46).
pub const MAX_WS_PAYLOAD_BYTES: usize = 12 * 1024 * 1024;

impl Default for SessionConfig {
    fn default() -> Self {
        SessionConfig {
            join_timeout: Duration::from_secs(30),
            deflate: true,
            reconnect: ReconnectPolicy::once(),
            health: HealthSchedule::default(),
            max_send_frame: MAX_WS_PAYLOAD_BYTES,
            max_recv_frame: 64 * 1024 * 1024,
            send_buffer: 10,
            idle_timeout: Duration::from_secs(20),
        }
    }
}

/// The decoded state the session task maintains, shared with whoever draws it.
#[derive(Clone, Default)]
pub struct StateMirror(Arc<Mutex<Option<SchemaDecoder>>>);

impl StateMirror {
    pub(crate) fn lock(&self) -> MutexGuard<'_, Option<SchemaDecoder>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reads the mirror (and the decoder's notes) under the lock; `None` before the join
    /// handshake has been decoded. Keep `f` short: the session task decodes under the same lock.
    pub fn with<R>(&self, f: impl FnOnce(&SchemaDecoder) -> R) -> Option<R> {
        self.lock().as_ref().map(f)
    }
}

impl std::fmt::Debug for StateMirror {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StateMirror")
    }
}

/// The room session.
pub struct RoomSession;

impl RoomSession {
    /// Matchmakes and connects; events arrive on the returned stream. Must run inside tokio.
    pub fn connect(http: &Http, opts: JoinOptions) -> (SessionHandle, EventRx<SessionEvent>) {
        RoomSession::connect_with(http, opts, SessionConfig::default())
    }

    /// As [`connect`](Self::connect) with an explicit configuration.
    pub fn connect_with(
        http: &Http,
        opts: JoinOptions,
        cfg: SessionConfig,
    ) -> (SessionHandle, EventRx<SessionEvent>) {
        run::spawn(http.clone(), opts, cfg, Arc::new(crate::proxy::process_env))
    }

    /// As [`connect_with`](Self::connect_with) with the proxy environment supplied (tests).
    #[doc(hidden)]
    pub fn connect_with_env(
        http: &Http,
        opts: JoinOptions,
        cfg: SessionConfig,
        env: Arc<dyn Fn(&str) -> Option<String> + Send + Sync>,
    ) -> (SessionHandle, EventRx<SessionEvent>) {
        run::spawn(http.clone(), opts, cfg, env)
    }
}

/// Handle to a running session.
#[derive(Clone)]
pub struct SessionHandle {
    tx: mpsc::UnboundedSender<SessionCommand>,
    mirror: StateMirror,
    done: watch::Receiver<bool>,
}

/// Commands to the session task.
#[derive(Debug)]
pub(crate) enum SessionCommand {
    Send(ClientMsg),
    Close,
}

impl SessionHandle {
    pub(crate) fn new(
        tx: mpsc::UnboundedSender<SessionCommand>,
        mirror: StateMirror,
        done: watch::Receiver<bool>,
    ) -> SessionHandle {
        SessionHandle { tx, mirror, done }
    }

    /// Sends a message (buffered up to 10 while not joined, like the SDK).
    pub fn send(&self, msg: ClientMsg) {
        let _ = self.tx.send(SessionCommand::Send(msg));
    }

    /// Deliberate teardown: a close frame, never classified as a drop (WIRE-45). Returns at once;
    /// [`closed`](Self::closed) waits for the socket to be gone.
    pub fn close(&self) {
        let _ = self.tx.send(SessionCommand::Close);
    }

    /// Waits until the session task has ended. A zone change calls [`close`](Self::close), waits
    /// here, and only then matchmakes the new zone (wire.md 4.8).
    pub async fn closed(&self) {
        let mut rx = self.done.clone();
        let _ = rx.wait_for(|d| *d).await;
    }

    /// Whether the task has ended.
    pub fn is_finished(&self) -> bool {
        *self.done.borrow()
    }

    /// The decoded state.
    pub fn mirror(&self) -> StateMirror {
        self.mirror.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_16_the_sdk_backoff() {
        let p = ReconnectPolicy::sdk();
        let ms: Vec<u128> = (1..=8).map(|n| p.backoff(n).as_millis()).collect();
        assert_eq!(ms, [200, 400, 800, 1600, 3200, 5000, 5000, 5000]);
        assert_eq!(ReconnectPolicy::once().backoff(1), Duration::ZERO);
        assert_eq!(ReconnectPolicy::none().max_retries, 0);
    }
}
