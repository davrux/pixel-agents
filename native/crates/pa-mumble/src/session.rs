//! One connection to a Mumble server (`session.ts`): the protocol state machine and the task that
//! drives it over a socket.
//!
//! Audio is tunnelled over the control connection (`UDPTunnel`), so there is no UDP path and no
//! crypto to negotiate; the cost is TCP's head-of-line blocking, which the jitter ring absorbs.
//! Opus payloads pass through untouched: this module never decodes audio.
//!
//! [`Core`] is the whole state machine with no I/O at all (frames in, frames and events out), so
//! a transcript can be replayed against it; [`spawn`] is the task that gives it a socket, a ping
//! and a handshake timer.

use crate::dial::{Dialer, Target, describe_io_error};
use crate::model::{Channel, User};
use crate::protocol::{
    self as p, Frame, FrameReader, IncomingAudio, MAX_MESSAGE_BYTES, UserStatePatch, msg,
};
use crate::trust::PeerVerifier;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::Instant;

/// Murmur drops idle clients after about 30 s (`PING_INTERVAL_MS`).
pub const PING_INTERVAL: Duration = Duration::from_secs(15);
/// From the socket being opened to `ServerSync` (`HANDSHAKE_TIMEOUT_MS`), the trust prompt included.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// After a graceful close, how long the socket is given to finish before it is dropped.
pub const CLOSE_GRACE: Duration = Duration::from_secs(1);
/// Mumble sequence numbers count 10 ms units; this client always sends 20 ms frames.
pub const SEQ_PER_FRAME: u32 = 2;

/// Everything a connection needs.
#[derive(Debug, Clone)]
pub struct SessionOptions {
    /// Where to connect.
    pub target: Target,
    /// User name (never empty: the caller substitutes `player`).
    pub username: String,
    /// Server password, `""` for none.
    pub password: String,
    /// Access tokens (none are ever sent by this client).
    pub tokens: Vec<String>,
    /// Channel name to join once the tree has synced.
    pub channel: Option<String>,
    /// `Version.release`.
    pub release: String,
    /// `Version.os`.
    pub os: String,
    /// `Version.os_version`.
    pub os_version: String,
}

/// What a renderer needs to draw the server: what a `ServerSync` carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Our session id.
    pub session: u32,
    /// The welcome text.
    pub welcome: Option<String>,
    /// Channels in announcement order.
    pub channels: Vec<Channel>,
    /// Users in announcement order.
    pub users: Vec<User>,
    /// What the `ServerSync` said about the channel we landed in: `(channel, permissions)`. The
    /// same answer follows as a [`SessionEvent::Permissions`]; carrying it here lets a listener
    /// know, when it handles the sync, that this channel need not be asked about.
    pub landing_permissions: Option<(u32, u32)>,
}

/// An answer to a `PermissionQuery`, or the unsolicited flush when an ACL changes (which carries no
/// channel at all).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionsMsg {
    /// The channel answered for.
    pub channel: Option<u32>,
    /// Its permission bits.
    pub permissions: Option<u32>,
    /// Every cached answer is stale.
    pub flush: bool,
}

/// What a session reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// The complete roster, once, at `ServerSync`.
    Sync(Snapshot),
    /// A channel changed (after the sync).
    Channel(Channel),
    /// A channel was removed (after the sync).
    ChannelRemove(u32),
    /// A user changed, merged with what was known (after the sync).
    User(User),
    /// A user left (after the sync).
    UserRemove(u32),
    /// A tunnelled voice packet.
    Audio(IncomingAudio),
    /// A text message.
    Text {
        /// Sender session.
        actor: u32,
        /// Text.
        message: String,
    },
    /// A `PermissionDenied`, as the text to show.
    Permission(String),
    /// A permission answer or flush.
    Permissions(PermissionsMsg),
    /// The server refused us with this `Reject` type. Sent right before the [`SessionEvent::Error`]
    /// that carries its text, so the controller can tell a refusal that waiting cannot cure
    /// (a wrong password) from one that it can (a server that is full). The original had no such
    /// event: it retried every refusal forever (MUMBLE-56, DEV-MUMBLE-10).
    Rejected(u32),
    /// The connection failed; always followed by [`SessionEvent::Close`].
    Error(String),
    /// The connection is over (emitted at most once).
    Close,
}

/// The protocol state machine, with no I/O.
pub struct Core {
    reader: FrameReader,
    synced: bool,
    closed: bool,
    seq: u32,
    warned_non_opus: bool,
    our_session: u32,
    current_channel: u32,
    welcome: Option<String>,
    channels: Vec<Channel>,
    users: Vec<User>,
    wanted_channel: Option<String>,
    /// Frames to put on the wire, already framed, in order.
    pub outbox: Vec<Vec<u8>>,
    /// Events to report, in order.
    pub events: VecDeque<SessionEvent>,
}

impl Core {
    /// A fresh connection wanting to join `channel` (by name, case-insensitively) once synced.
    pub fn new(channel: Option<String>) -> Self {
        Self {
            reader: FrameReader::new(MAX_MESSAGE_BYTES),
            synced: false,
            closed: false,
            seq: 0,
            warned_non_opus: false,
            our_session: 0,
            current_channel: 0,
            welcome: None,
            channels: Vec::new(),
            users: Vec::new(),
            wanted_channel: channel.filter(|c| !c.is_empty()),
            outbox: Vec::new(),
            events: VecDeque::new(),
        }
    }

    /// Whether `ServerSync` has arrived.
    pub fn synced(&self) -> bool {
        self.synced
    }

    /// Whether the session is over.
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// The channel we are in (from the last echo of our own `UserState`).
    pub fn current_channel(&self) -> u32 {
        self.current_channel
    }

    fn send(&mut self, ty: u16, payload: &[u8]) {
        if !self.closed {
            self.outbox.push(p::frame(ty, payload));
        }
    }

    /// `Version`, then `Authenticate`: what follows an accepted certificate.
    pub fn handshake(&mut self, o: &SessionOptions) {
        self.send(
            msg::VERSION,
            &p::encode_version(&o.release, &o.os, &o.os_version),
        );
        self.send(
            msg::AUTHENTICATE,
            &p::encode_authenticate(&o.username, &o.password, &o.tokens),
        );
    }

    /// A keep-alive `Ping` carrying the wall clock in milliseconds.
    pub fn ping(&mut self, now_ms: u64) {
        self.send(msg::PING, &p::encode_ping(now_ms));
    }

    /// Bytes from the socket. A declared length beyond the cap fails the session; a frame that
    /// cannot be decoded is dropped and the connection continues.
    pub fn on_data(&mut self, chunk: &[u8]) {
        let frames = match self.reader.push(chunk) {
            Ok(f) => f,
            Err(_) => {
                self.fail("the server sent an oversized message");
                return;
            }
        };
        for Frame { ty, payload } in frames {
            self.dispatch(ty, &payload);
            if self.closed {
                return;
            }
        }
    }

    fn emit(&mut self, e: SessionEvent) {
        self.events.push_back(e);
    }

    fn dispatch(&mut self, ty: u16, payload: &[u8]) {
        match ty {
            msg::UDP_TUNNEL => self.on_audio(payload),
            msg::CHANNEL_STATE => self.on_channel_state(&p::decode_channel_state(payload)),
            msg::CHANNEL_REMOVE => {
                let id = p::decode_channel_remove(payload);
                self.channels.retain(|c| c.id != id);
                if self.synced {
                    self.emit(SessionEvent::ChannelRemove(id));
                }
            }
            msg::USER_STATE => self.on_user_state(&p::decode_user_state(payload)),
            msg::USER_REMOVE => {
                let (session, _) = p::decode_user_remove(payload);
                self.users.retain(|u| u.session != session);
                if self.synced {
                    self.emit(SessionEvent::UserRemove(session));
                }
            }
            msg::SERVER_SYNC => self.on_server_sync(payload),
            msg::TEXT_MESSAGE => {
                let (actor, message) = p::decode_text_message(payload);
                self.emit(SessionEvent::Text { actor, message });
            }
            msg::PERMISSION_DENIED => {
                let reason = p::decode_permission_denied(payload);
                self.emit(SessionEvent::Permission(reason));
            }
            msg::PERMISSION_QUERY => self.on_permission_query(payload),
            msg::REJECT => {
                let (ty, reason) = p::decode_reject(payload);
                if !self.closed {
                    self.emit(SessionEvent::Rejected(ty));
                }
                self.fail(&reason);
            }
            msg::CODEC_VERSION if !p::decode_codec_version(payload) => {
                tracing::warn!(
                    "[mumble] server reports non-Opus codec clients; they will not be audible"
                );
            }
            // Ping, CryptSetup, ServerConfig, ACLs, ...: nothing this client acts on.
            _ => {}
        }
    }

    fn on_channel_state(&mut self, m: &p::ChannelStateMsg) {
        let existing = self.channels.iter().position(|c| c.id == m.id);
        let prev = existing.map(|i| self.channels[i].clone());
        let channel = Channel {
            id: m.id,
            parent: m.parent.or(prev.as_ref().map(|c| c.parent)).unwrap_or(0),
            name: m
                .name
                .clone()
                .or(prev.as_ref().map(|c| c.name.clone()))
                .unwrap_or_else(|| format!("channel {}", m.id)),
            description: m
                .description
                .clone()
                .or(prev.as_ref().and_then(|c| c.description.clone())),
            position: m
                .position
                .or(prev.as_ref().map(|c| c.position))
                .unwrap_or(0),
        };
        match existing {
            Some(i) => self.channels[i] = channel.clone(),
            None => self.channels.push(channel.clone()),
        }
        // Before ServerSync the server dumps the whole tree; hold those until the sync so a
        // listener gets one complete picture instead of hundreds of deltas.
        if self.synced {
            self.emit(SessionEvent::Channel(channel));
        }
    }

    fn on_user_state(&mut self, m: &p::UserStateMsg) {
        let existing = self.users.iter().position(|u| u.session == m.session);
        let prev = existing.map(|i| self.users[i].clone());
        let get = |f: fn(&User) -> bool, new: Option<bool>| {
            new.unwrap_or_else(|| prev.as_ref().is_some_and(f))
        };
        let user = User {
            session: m.session,
            name: m
                .name
                .clone()
                .or(prev.as_ref().map(|u| u.name.clone()))
                .unwrap_or_else(|| format!("user {}", m.session)),
            channel: m
                .channel_id
                .or(prev.as_ref().map(|u| u.channel))
                .unwrap_or(0),
            self_mute: get(|u| u.self_mute, m.self_mute),
            self_deaf: get(|u| u.self_deaf, m.self_deaf),
            mute: get(|u| u.mute, m.mute),
            deaf: get(|u| u.deaf, m.deaf),
            suppress: get(|u| u.suppress, m.suppress),
            user_id: m.user_id.or(prev.as_ref().and_then(|u| u.user_id)),
            listening: p::apply_listening(
                prev.as_ref().map_or(&[][..], |u| u.listening.as_slice()),
                &m.listen_add,
                &m.listen_remove,
            ),
        };
        match existing {
            Some(i) => self.users[i] = user.clone(),
            None => self.users.push(user.clone()),
        }
        if m.session == self.our_session
            && let Some(c) = m.channel_id
        {
            self.current_channel = c;
        }
        if self.synced {
            self.emit(SessionEvent::User(user));
        }
    }

    fn on_server_sync(&mut self, payload: &[u8]) {
        let s = p::decode_server_sync(payload);
        self.our_session = s.session;
        self.current_channel = self
            .users
            .iter()
            .find(|u| u.session == s.session)
            .map_or(0, |u| u.channel);
        self.welcome = Some(s.welcome);
        self.synced = true;
        if let Some(name) = self.wanted_channel.clone() {
            self.join_channel_by_name(&name);
        }
        // One complete picture, in the order the server announced it.
        let mut snap = self.snapshot();
        snap.landing_permissions = s.permissions.map(|p| (self.current_channel, p));
        self.emit(SessionEvent::Sync(snap));
        // After the sync, never before: a listener empties its permission cache on a sync, and this
        // is the one channel's answer it does not have to ask for. `current_channel` is still where
        // we landed: a join requested above only takes effect when the server echoes it back.
        if let Some(perms) = s.permissions {
            let ev = SessionEvent::Permissions(PermissionsMsg {
                channel: Some(self.current_channel),
                permissions: Some(perms),
                flush: false,
            });
            self.emit(ev);
        }
    }

    fn on_permission_query(&mut self, payload: &[u8]) {
        if !self.synced {
            return;
        }
        let q = p::decode_permission_query(payload);
        // A flush and an answer are independent: forward both parts as they came.
        self.emit(SessionEvent::Permissions(PermissionsMsg {
            channel: q.channel_id,
            permissions: q.channel_id.map(|_| q.permissions.unwrap_or(0)),
            flush: q.flush,
        }));
    }

    fn on_audio(&mut self, payload: &[u8]) {
        match p::unpack_audio(payload) {
            Some(a) => self.emit(SessionEvent::Audio(a)),
            None => {
                if !self.warned_non_opus {
                    self.warned_non_opus = true;
                    tracing::warn!(
                        "[mumble] dropping a voice packet in an unsupported codec (not Opus)"
                    );
                }
            }
        }
    }

    /// The world as it stands, in the shape of a `ServerSync`; `None` before the sync or after the
    /// session is over.
    pub fn snapshot_opt(&self) -> Option<Snapshot> {
        (self.synced && !self.closed).then(|| self.snapshot())
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            session: self.our_session,
            welcome: self.welcome.clone(),
            channels: self.channels.clone(),
            users: self.users.clone(),
            landing_permissions: None,
        }
    }

    // ---- outgoing ------------------------------------------------------------------------------

    /// One voice frame, or the empty terminator that ends a spurt. Not before `ServerSync`. The
    /// sequence is 0 at the start of a spurt, grows by 2 per frame and restarts after a terminator.
    pub fn send_audio(&mut self, opus: &[u8], terminator: bool) {
        if !self.synced {
            return;
        }
        let packet = p::pack_audio(self.seq, opus, terminator);
        self.send(msg::UDP_TUNNEL, &packet);
        if terminator {
            self.seq = 0;
        } else {
            self.seq += SEQ_PER_FRAME;
        }
    }

    /// Moves to a channel.
    pub fn join_channel(&mut self, id: u32) {
        if !self.synced {
            return;
        }
        let payload = p::encode_user_state(&UserStatePatch {
            session: Some(self.our_session),
            channel_id: Some(id),
            ..Default::default()
        });
        self.send(msg::USER_STATE, &payload);
    }

    fn join_channel_by_name(&mut self, name: &str) {
        let wanted = js_lower(crate::settings::js_trim(name));
        if let Some(id) = self
            .channels
            .iter()
            .find(|c| js_lower(&c.name) == wanted)
            .map(|c| c.id)
        {
            self.join_channel(id);
        }
    }

    /// Places or removes an ear in another channel (Mumble 1.4's ChannelListener). The server is
    /// the authority: it answers `PermissionDenied` when we may not. The check here is only a
    /// bound on what a compromised caller can make us send: a channel the server announced.
    pub fn set_listening(&mut self, channel: u32, listening: bool) {
        if !self.synced || !self.channels.iter().any(|c| c.id == channel) {
            return;
        }
        let mut patch = UserStatePatch {
            session: Some(self.our_session),
            ..Default::default()
        };
        if listening {
            patch.listen_add = vec![channel];
        } else {
            patch.listen_remove = vec![channel];
        }
        self.send(msg::USER_STATE, &p::encode_user_state(&patch));
    }

    /// Asks what we may do in a channel the server announced.
    pub fn query_permissions(&mut self, channel: u32) {
        if !self.synced || !self.channels.iter().any(|c| c.id == channel) {
            return;
        }
        self.send(msg::PERMISSION_QUERY, &p::encode_permission_query(channel));
    }

    /// Our self-mute and self-deafen.
    pub fn set_self_state(&mut self, self_mute: bool, self_deaf: bool) {
        if !self.synced {
            return;
        }
        let payload = p::encode_user_state(&UserStatePatch {
            session: Some(self.our_session),
            self_mute: Some(self_mute),
            self_deaf: Some(self_deaf),
            ..Default::default()
        });
        self.send(msg::USER_STATE, &payload);
    }

    /// A text message to the channel we are in.
    pub fn send_text(&mut self, message: &str) {
        if !self.synced {
            return;
        }
        let payload = p::encode_text_message(self.current_channel, message);
        self.send(msg::TEXT_MESSAGE, &payload);
    }

    /// Asks the server to register us. Needs a client certificate and the SelfRegister
    /// permission; otherwise Murmur answers `PermissionDenied`.
    pub fn self_register(&mut self) {
        if !self.synced {
            return;
        }
        let payload = p::encode_user_state(&UserStatePatch {
            session: Some(self.our_session),
            user_id: Some(0),
            ..Default::default()
        });
        self.send(msg::USER_STATE, &payload);
    }

    /// Graceful end: only a `Close` is reported.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.emit(SessionEvent::Close);
    }

    /// Failure: an `Error` and then a `Close`, once.
    pub fn fail(&mut self, error: &str) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.emit(SessionEvent::Error(error.to_owned()));
        self.emit(SessionEvent::Close);
    }
}

/// `toLowerCase()` as JavaScript applies it to a channel name.
fn js_lower(s: &str) -> String {
    s.to_lowercase()
}

// ---- the task -------------------------------------------------------------------------------------

enum Cmd {
    Audio { opus: Vec<u8>, terminator: bool },
    Join(u32),
    Listen(u32, bool),
    QueryPermissions(u32),
    SelfState { mute: bool, deaf: bool },
    Text(String),
    Register,
    Close,
}

/// Control handle of a running session. Every method is non-blocking and may be called from any
/// thread (the audio path included); a session that is gone ignores them.
#[derive(Clone)]
pub struct SessionHandle {
    tx: UnboundedSender<Cmd>,
    live: Arc<AtomicBool>,
}

impl SessionHandle {
    /// A voice frame (`terminator` with an empty payload ends the spurt).
    pub fn send_audio(&self, opus: Vec<u8>, terminator: bool) {
        let _ = self.tx.send(Cmd::Audio { opus, terminator });
    }
    /// Moves to a channel.
    pub fn join_channel(&self, id: u32) {
        let _ = self.tx.send(Cmd::Join(id));
    }
    /// Places or removes an ear.
    pub fn set_listening(&self, id: u32, on: bool) {
        let _ = self.tx.send(Cmd::Listen(id, on));
    }
    /// Asks for our permissions in a channel.
    pub fn query_permissions(&self, id: u32) {
        let _ = self.tx.send(Cmd::QueryPermissions(id));
    }
    /// Our self-mute and self-deafen.
    pub fn set_self_state(&self, mute: bool, deaf: bool) {
        let _ = self.tx.send(Cmd::SelfState { mute, deaf });
    }
    /// A text message to the current channel.
    pub fn send_text(&self, message: String) {
        let _ = self.tx.send(Cmd::Text(message));
    }
    /// Asks the server to register us.
    pub fn self_register(&self) {
        let _ = self.tx.send(Cmd::Register);
    }
    /// Ends the connection gracefully.
    pub fn close(&self) {
        let _ = self.tx.send(Cmd::Close);
    }
    /// True while the socket is up: a session that can still carry voice.
    pub fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }
}

/// Starts a session on `rt`. Events arrive on the returned channel; the last is a
/// [`SessionEvent::Close`] (or nothing at all if the handle was dropped first).
pub fn spawn(
    rt: &tokio::runtime::Handle,
    opts: SessionOptions,
    dialer: Arc<dyn Dialer>,
    verifier: Arc<dyn PeerVerifier>,
) -> (SessionHandle, UnboundedReceiver<SessionEvent>) {
    let (tx, rx) = unbounded_channel();
    let (ev_tx, ev_rx) = unbounded_channel();
    let live = Arc::new(AtomicBool::new(true));
    let handle = SessionHandle {
        tx,
        live: live.clone(),
    };
    rt.spawn(async move {
        run(opts, dialer, verifier, rx, ev_tx).await;
        live.store(false, Ordering::Release);
    });
    (handle, ev_rx)
}

fn flush(core: &mut Core, out: &UnboundedSender<Vec<u8>>, ev: &UnboundedSender<SessionEvent>) {
    for f in core.outbox.drain(..) {
        let _ = out.send(f);
    }
    for e in core.events.drain(..) {
        let _ = ev.send(e);
    }
}

enum Phase<T> {
    Done(T),
    Timeout,
    Closed,
}

/// Runs `fut` until the handshake deadline, a `Close` (other commands are no-ops before the sync),
/// or the end of the handles.
async fn phase<T>(
    cmd_rx: &mut UnboundedReceiver<Cmd>,
    deadline: Instant,
    fut: impl Future<Output = T>,
) -> Phase<T> {
    tokio::pin!(fut);
    loop {
        tokio::select! {
            v = &mut fut => return Phase::Done(v),
            () = tokio::time::sleep_until(deadline) => return Phase::Timeout,
            cmd = cmd_rx.recv() => match cmd {
                Some(Cmd::Close) | None => return Phase::Closed,
                Some(_) => {}
            },
        }
    }
}

async fn run(
    opts: SessionOptions,
    dialer: Arc<dyn Dialer>,
    verifier: Arc<dyn PeerVerifier>,
    mut cmd_rx: UnboundedReceiver<Cmd>,
    ev_tx: UnboundedSender<SessionEvent>,
) {
    let mut core = Core::new(opts.channel.clone());
    let (out_tx, out_rx) = unbounded_channel::<Vec<u8>>();
    // The handshake timer is armed when the socket is created and cleared only by ServerSync.
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;

    let dialed = match phase(&mut cmd_rx, deadline, dialer.dial(&opts.target)).await {
        Phase::Done(Ok(d)) => d,
        Phase::Done(Err(e)) => return finish_fail(&mut core, &e, &out_tx, &ev_tx),
        Phase::Timeout => {
            return finish_fail(
                &mut core,
                "the server did not respond in time",
                &out_tx,
                &ev_tx,
            );
        }
        Phase::Closed => return finish_close(&mut core, &out_tx, &ev_tx),
    };

    // The trust prompt's time counts against the handshake timer.
    match phase(
        &mut cmd_rx,
        deadline,
        verifier.verify(dialed.leaf_der.clone()),
    )
    .await
    {
        Phase::Done(true) => {}
        Phase::Done(false) => {
            return finish_fail(&mut core, "certificate-rejected", &out_tx, &ev_tx);
        }
        Phase::Timeout => {
            return finish_fail(
                &mut core,
                "the server did not respond in time",
                &out_tx,
                &ev_tx,
            );
        }
        Phase::Closed => return finish_close(&mut core, &out_tx, &ev_tx),
    }

    let (mut rd, wr) = tokio::io::split(dialed.stream);
    let (werr_tx, mut werr_rx) = unbounded_channel::<String>();
    let writer = tokio::spawn(writer_task(wr, out_rx, werr_tx));

    core.handshake(&opts);
    flush(&mut core, &out_tx, &ev_tx);
    let mut ping = tokio::time::interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut buf = vec![0u8; 16 * 1024];
    let mut graceful = false;

    while !core.closed() {
        tokio::select! {
            n = rd.read(&mut buf) => match n {
                Ok(0) => core.close(),
                Ok(n) => core.on_data(&buf[..n]),
                // A server that hangs up without a TLS close_notify (a restart, a crash, a kick)
                // is a close, as it is for Node's socket, not a failure with a message.
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => core.close(),
                Err(e) => core.fail(&describe_io_error(&e)),
            },
            cmd = cmd_rx.recv() => match cmd {
                Some(Cmd::Audio { opus, terminator }) => core.send_audio(&opus, terminator),
                Some(Cmd::Join(id)) => core.join_channel(id),
                Some(Cmd::Listen(id, on)) => core.set_listening(id, on),
                Some(Cmd::QueryPermissions(id)) => core.query_permissions(id),
                Some(Cmd::SelfState { mute, deaf }) => core.set_self_state(mute, deaf),
                Some(Cmd::Text(m)) => core.send_text(&m),
                Some(Cmd::Register) => core.self_register(),
                Some(Cmd::Close) | None => { graceful = true; core.close() }
            },
            _ = ping.tick() => core.ping(wall_ms()),
            () = tokio::time::sleep_until(deadline), if !core.synced() => {
                core.fail("the server did not respond in time");
            }
            Some(e) = werr_rx.recv() => core.fail(&e),
        }
        flush(&mut core, &out_tx, &ev_tx);
    }
    flush(&mut core, &out_tx, &ev_tx);
    drop(out_tx);
    if graceful {
        // `end()`, then a forced destroy after a second.
        let _ = tokio::time::timeout(CLOSE_GRACE, writer).await;
    } else {
        writer.abort();
    }
}

fn finish_fail(
    core: &mut Core,
    e: &str,
    out: &UnboundedSender<Vec<u8>>,
    ev: &UnboundedSender<SessionEvent>,
) {
    core.fail(e);
    flush(core, out, ev);
}

fn finish_close(
    core: &mut Core,
    out: &UnboundedSender<Vec<u8>>,
    ev: &UnboundedSender<SessionEvent>,
) {
    core.close();
    flush(core, out, ev);
}

/// Writes queued frames; on a write error reports it once. The queue is unbounded on purpose: during
/// a TCP stall outgoing voice is queued, not dropped, and the receivers' jitter ceilings absorb the
/// burst. The caller never waits on the socket.
async fn writer_task(
    mut wr: tokio::io::WriteHalf<Box<dyn crate::dial::Io>>,
    mut rx: UnboundedReceiver<Vec<u8>>,
    err: UnboundedSender<String>,
) {
    while let Some(frame) = rx.recv().await {
        if let Err(e) = wr.write_all(&frame).await {
            let _ = err.send(describe_io_error(&e));
            return;
        }
    }
    let _ = wr.shutdown().await;
}

fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::Writer;
    use crate::protocol::{UserStatePatch, encode_user_state, frame};

    fn server_sync(session: u32, welcome: &str, perms: Option<u32>) -> Vec<u8> {
        let mut w = Writer::new()
            .uvarint(1, u64::from(session))
            .string(3, welcome);
        if let Some(p) = perms {
            w = w.uvarint(4, u64::from(p));
        }
        frame(msg::SERVER_SYNC, &w.finish())
    }

    fn chan(id: u32, parent: u32, name: &str) -> Vec<u8> {
        frame(
            msg::CHANNEL_STATE,
            &Writer::new()
                .uvarint(1, u64::from(id))
                .uvarint(2, u64::from(parent))
                .string(3, name)
                .finish(),
        )
    }

    fn user(session: u32, name: &str, channel: u32) -> Vec<u8> {
        frame(
            msg::USER_STATE,
            &Writer::new()
                .uvarint(1, u64::from(session))
                .string(3, name)
                .uvarint(5, u64::from(channel))
                .finish(),
        )
    }

    #[test]
    fn mumble_08_the_tree_before_the_sync_is_held_and_published_once() {
        let mut c = Core::new(None);
        c.on_data(&chan(0, 0, "Root"));
        c.on_data(&chan(1, 0, "Lobby"));
        c.on_data(&user(7, "me", 1));
        assert!(c.events.is_empty());
        c.on_data(&server_sync(7, "hi", Some(0x800)));
        let evs: Vec<_> = c.events.drain(..).collect();
        assert_eq!(evs.len(), 2);
        let SessionEvent::Sync(s) = &evs[0] else {
            panic!("{evs:?}")
        };
        assert_eq!((s.session, s.channels.len(), s.users.len()), (7, 2, 1));
        assert_eq!(s.welcome.as_deref(), Some("hi"));
        assert_eq!(
            evs[1],
            SessionEvent::Permissions(PermissionsMsg {
                channel: Some(1),
                permissions: Some(0x800),
                flush: false
            }),
            "the landing channel's answer, after the sync"
        );
        // after the sync every change is published on its own
        c.on_data(&user(8, "you", 0));
        assert!(matches!(c.events.pop_front(), Some(SessionEvent::User(u)) if u.name == "you"));
    }

    #[test]
    fn mumble_09_auto_join_matches_case_insensitively_in_announcement_order() {
        let mut c = Core::new(Some("  lobby ".into()));
        c.on_data(&chan(0, 0, "Root"));
        c.on_data(&chan(1, 0, "LOBBY"));
        c.on_data(&chan(2, 0, "Lobby"));
        c.on_data(&user(7, "me", 0));
        c.on_data(&server_sync(7, "", None));
        assert_eq!(c.outbox.len(), 1);
        assert_eq!(
            c.outbox[0],
            frame(
                msg::USER_STATE,
                &encode_user_state(&UserStatePatch {
                    session: Some(7),
                    channel_id: Some(1),
                    ..Default::default()
                })
            )
        );
        assert_eq!(
            c.current_channel(),
            0,
            "the join takes effect when the server echoes it"
        );
    }

    #[test]
    fn mumble_16_absent_fields_never_reset_and_the_ear_set_is_a_running_delta() {
        let mut c = Core::new(None);
        c.on_data(&server_sync(1, "", None));
        c.events.clear();
        let first = frame(
            msg::USER_STATE,
            &Writer::new()
                .uvarint(1, 5)
                .string(3, "bob")
                .uvarint(5, 2)
                .bool(9, true)
                .uvarint(21, 3)
                .finish(),
        );
        c.on_data(&first);
        c.on_data(&frame(
            msg::USER_STATE,
            &Writer::new().uvarint(1, 5).bool(6, true).finish(),
        ));
        c.events.pop_front();
        let Some(SessionEvent::User(u)) = c.events.pop_front() else {
            panic!()
        };
        assert_eq!(
            (u.name.as_str(), u.channel, u.self_mute, u.mute),
            ("bob", 2, true, true)
        );
        assert_eq!(u.listening, vec![3]);
        // a session never seen takes the defaults
        c.on_data(&frame(
            msg::USER_STATE,
            &Writer::new().uvarint(1, 9).finish(),
        ));
        let Some(SessionEvent::User(u)) = c.events.pop_back() else {
            panic!()
        };
        assert_eq!((u.name.as_str(), u.channel, u.user_id), ("user 9", 0, None));
    }

    #[test]
    fn mumble_30_sequence_grows_by_two_and_restarts_after_the_terminator() {
        let mut c = Core::new(None);
        c.send_audio(&[1], false);
        assert!(c.outbox.is_empty(), "nothing before the sync");
        c.on_data(&server_sync(1, "", None));
        c.send_audio(&[1], false);
        c.send_audio(&[2], false);
        c.send_audio(&[], true);
        c.send_audio(&[3], false);
        let seqs: Vec<u8> = c.outbox.iter().map(|f| f[7]).collect();
        assert_eq!(seqs, vec![0, 2, 4, 0]);
    }

    #[test]
    fn mumble_07_reject_oversized_and_fail_once() {
        let mut c = Core::new(None);
        c.on_data(&frame(msg::REJECT, &Writer::new().uvarint(1, 4).finish()));
        assert!(c.closed());
        assert_eq!(c.events.len(), 3);
        assert_eq!(c.events[0], SessionEvent::Rejected(4));
        assert_eq!(
            c.events[1],
            SessionEvent::Error("wrong user password".into())
        );
        c.fail("again");
        assert_eq!(c.events.len(), 3, "at most once");
        // A second Reject after the first changes nothing either.
        c.on_data(&frame(msg::REJECT, &Writer::new().uvarint(1, 9).finish()));
        assert_eq!(c.events.len(), 3);
        let mut c = Core::new(None);
        c.on_data(&[0, 1, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(
            c.events[0],
            SessionEvent::Error("the server sent an oversized message".into())
        );
        assert!(
            !c.events
                .iter()
                .any(|e| matches!(e, SessionEvent::Rejected(_))),
            "only a Reject is a refusal"
        );
    }

    #[test]
    fn mumble_22_permission_flush_has_no_channel_and_is_forwarded_as_such() {
        let mut c = Core::new(None);
        c.on_data(&frame(
            msg::PERMISSION_QUERY,
            &Writer::new().uvarint(1, 4).uvarint(2, 8).finish(),
        ));
        assert!(c.events.is_empty(), "dropped before the sync");
        c.on_data(&server_sync(1, "", None));
        c.events.clear();
        c.on_data(&frame(
            msg::PERMISSION_QUERY,
            &Writer::new().bool(3, true).finish(),
        ));
        c.on_data(&frame(
            msg::PERMISSION_QUERY,
            &Writer::new().uvarint(1, 4).finish(),
        ));
        assert_eq!(
            c.events.iter().cloned().collect::<Vec<_>>(),
            vec![
                SessionEvent::Permissions(PermissionsMsg {
                    channel: None,
                    permissions: None,
                    flush: true
                }),
                SessionEvent::Permissions(PermissionsMsg {
                    channel: Some(4),
                    permissions: Some(0),
                    flush: false
                }),
            ]
        );
    }

    #[test]
    fn mumble_32_non_opus_voice_is_dropped_and_opus_forwarded() {
        let mut c = Core::new(None);
        c.on_data(&frame(msg::UDP_TUNNEL, &[0x00, 5, 0, 0]));
        assert!(c.events.is_empty());
        c.on_data(&frame(msg::UDP_TUNNEL, &[0x80, 5, 4, 0xa0, 0x00]));
        assert!(
            matches!(c.events.pop_front(), Some(SessionEvent::Audio(a)) if a.session == 5 && a.terminator)
        );
    }

    #[test]
    fn listen_and_permission_asks_are_bounded_to_known_channels() {
        let mut c = Core::new(None);
        c.on_data(&chan(1, 0, "a"));
        c.on_data(&server_sync(7, "", None));
        c.set_listening(2, true);
        c.query_permissions(2);
        assert!(c.outbox.is_empty());
        c.set_listening(1, true);
        c.query_permissions(1);
        assert_eq!(c.outbox.len(), 2);
    }
}
