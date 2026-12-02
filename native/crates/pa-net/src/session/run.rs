//! The session task: one tokio task per room connection.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use futures_util::SinkExt;
use pa_wire::{ClientMsg, DecodeReport, Frame, JOIN_ACK, SchemaDecoder, ServerMsg};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, timeout};
use yawc::frame::{Frame as WsFrame, OpCode};

use super::classify::{CloseClass, classify_close, classify_join_error};
use super::conn::{self, ConnectError, Ws, WsOptions};
use super::{
    CloseReason, JoinFailure, JoinOptions, SessionCommand, SessionConfig, SessionEvent,
    SessionHandle, StateMirror, health,
};
use crate::{EventRx, Http, NetError};

type Env = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub(super) fn spawn(
    http: Http,
    opts: JoinOptions,
    cfg: SessionConfig,
    env: Env,
) -> (SessionHandle, EventRx<SessionEvent>) {
    let (cmd_tx, cmds) = mpsc::unbounded_channel();
    let (tx, rx) = mpsc::unbounded_channel();
    let (done_tx, done_rx) = watch::channel(false);
    let mirror = StateMirror::default();
    let task = Task {
        http,
        opts,
        cfg,
        env,
        cmds,
        tx,
        mirror: mirror.clone(),
        buffer: VecDeque::new(),
        reported: HashSet::new(),
        consumer_gone: false,
    };
    tokio::spawn(async move {
        task.drive().await;
        let _ = done_tx.send(true);
    });
    (SessionHandle::new(cmd_tx, mirror, done_rx), rx)
}

/// The seat the matchmaker reserved.
#[derive(Debug, Clone)]
struct Seat {
    ws_url: url::Url,
}

/// A socket that completed the JOIN_ROOM exchange.
struct Live {
    ws: Ws,
    joined_at: Instant,
    reconnection_token: String,
}

/// How a pass over a live socket ended.
enum End {
    /// We closed it (or the consumer went away).
    Deliberate,
    /// The peer closed it, or it broke (`None`: no close frame).
    Closed(Option<u16>),
}

/// How an attempt to (re)join ended.
enum JoinEnd {
    Live(Box<Live>),
    /// A failed join with its class.
    Failed(JoinFailure),
    /// `close()` arrived meanwhile.
    Cancelled,
    /// The socket closed with this code before JOIN_ROOM (reconnection: 4003 is final).
    ClosedEarly(Option<u16>),
}

struct Task {
    http: Http,
    opts: JoinOptions,
    cfg: SessionConfig,
    env: Env,
    cmds: mpsc::UnboundedReceiver<SessionCommand>,
    tx: mpsc::UnboundedSender<SessionEvent>,
    mirror: StateMirror,
    /// Encoded frames kept while the socket is not open.
    buffer: VecDeque<Vec<u8>>,
    reported: HashSet<String>,
    consumer_gone: bool,
}

impl Task {
    fn emit(&mut self, ev: SessionEvent) {
        if self.tx.send(ev).is_err() {
            self.consumer_gone = true;
        }
    }

    fn report(&mut self, r: DecodeReport) {
        if self.reported.insert(format!("{}\u{0}{}", r.what, r.detail)) {
            self.emit(SessionEvent::DecodeReport(r));
        }
    }

    /// Encodes and either sends or buffers (oldest dropped past the cap, WIRE-40).
    fn queue(&mut self, msg: &ClientMsg) -> Option<Vec<u8>> {
        let bytes = msg.encode();
        if bytes.len() > self.cfg.max_send_frame {
            self.emit(SessionEvent::SendRefused {
                ty: msg.type_name(),
                bytes: bytes.len(),
            });
            return None;
        }
        Some(bytes)
    }

    fn buffer_frame(&mut self, bytes: Vec<u8>) {
        if self.cfg.send_buffer == 0 {
            return;
        }
        while self.buffer.len() >= self.cfg.send_buffer {
            self.buffer.pop_front();
        }
        self.buffer.push_back(bytes);
    }

    fn ws_options(&self) -> WsOptions {
        WsOptions {
            deflate: self.cfg.deflate,
            max_recv: self.cfg.max_recv_frame,
        }
    }

    // ---- the whole life of a session ------------------------------------------------------------

    async fn drive(mut self) {
        let Some(seat) = self.matchmake().await else {
            return;
        };
        let mut live = match self.join(&seat, None, self.cfg.join_timeout).await {
            JoinEnd::Live(l) => l,
            JoinEnd::Failed(f) => {
                self.emit(SessionEvent::JoinFailed(f));
                return;
            }
            JoinEnd::Cancelled => {
                self.emit(SessionEvent::Closed(CloseReason::Deliberate));
                return;
            }
            JoinEnd::ClosedEarly(code) => {
                self.emit(SessionEvent::JoinFailed(classify_join_error(
                    code.map(i64::from),
                    "",
                )));
                return;
            }
        };
        self.emit(SessionEvent::Joined);
        loop {
            if self.consumer_gone {
                self.close_socket(&mut live.ws).await;
                return;
            }
            let end = self.pump(&mut live).await;
            let code = match end {
                End::Deliberate => {
                    self.emit(SessionEvent::Closed(CloseReason::Deliberate));
                    return;
                }
                End::Closed(code) => code,
            };
            tracing::debug!(?code, "room socket closed");
            match classify_close(code, false) {
                CloseClass::Deliberate => return,
                CloseClass::Kicked => {
                    self.emit(SessionEvent::Closed(CloseReason::Kicked));
                    return;
                }
                CloseClass::Normal => {
                    self.emit(SessionEvent::Closed(CloseReason::Code(1000)));
                    return;
                }
                CloseClass::Gone => break,
                CloseClass::Reconnectable => match self.reconnect(&seat, &live).await {
                    Reconnected::Live(l) => {
                        live = l;
                        self.emit(SessionEvent::Reconnected);
                    }
                    Reconnected::Cancelled => {
                        self.emit(SessionEvent::Closed(CloseReason::Deliberate));
                        return;
                    }
                    Reconnected::GaveUp => break,
                },
            }
        }
        self.buffer.clear();
        self.emit(SessionEvent::Closed(CloseReason::ServerGone));
        self.health_poll().await;
    }

    async fn health_poll(&mut self) {
        let http = self.http.clone();
        let polling = health::poll(self.cfg.health, || {
            let http = http.clone();
            async move { probe_says_up(&crate::auth::health(&http).await) }
        });
        tokio::pin!(polling);
        loop {
            tokio::select! {
                _ = &mut polling => {
                    self.emit(SessionEvent::ServerBack);
                    return;
                }
                cmd = self.cmds.recv() => match cmd {
                    // messages to a dead session are dropped; a close (or every handle gone) ends the poll
                    Some(SessionCommand::Send(_)) => {}
                    Some(SessionCommand::Close) | None => return,
                },
                () = self.tx.closed() => return,
            }
        }
    }

    // ---- the matchmake POST --------------------------------------------------------------------

    async fn matchmake(&mut self) -> Option<Seat> {
        let (http, opts) = (self.http.clone(), self.opts.clone());
        let attempt = timeout(self.cfg.join_timeout, async move {
            matchmake(&http, &opts).await
        });
        tokio::pin!(attempt);
        let result = loop {
            tokio::select! {
                r = &mut attempt => break r,
                cmd = self.cmds.recv() => match cmd {
                    Some(SessionCommand::Send(m)) => {
                        if let Some(b) = self.queue(&m) { self.buffer_frame(b); }
                    }
                    Some(SessionCommand::Close) | None => {
                        self.emit(SessionEvent::Closed(CloseReason::Deliberate));
                        return None;
                    }
                },
            }
        };
        match result {
            Err(_) => {
                self.emit(SessionEvent::JoinFailed(JoinFailure::Timeout));
                None
            }
            Ok(Err(e)) => {
                self.emit(SessionEvent::JoinFailed(e));
                None
            }
            Ok(Ok(seat)) => Some(seat),
        }
    }

    // ---- connecting and the JOIN_ROOM exchange ---------------------------------------------------

    /// Opens the socket and waits for JOIN_ROOM. `reconnect` is the token part of a held
    /// reconnection token. `bound` limits the connect and the wait separately.
    async fn join(&mut self, seat: &Seat, reconnect: Option<&str>, bound: Duration) -> JoinEnd {
        let mut url = seat.ws_url.clone();
        if let Some(t) = reconnect {
            url.query_pairs_mut()
                .append_pair("reconnectionToken", t)
                .append_pair("skipHandshake", "true");
        }
        let o = self.ws_options();
        let tls = self.http.tls();
        let env = self.env.clone();
        let open = timeout(bound, async move {
            conn::open(&url, &tls, &o, &*env, &[]).await
        });
        tokio::pin!(open);
        let ws = loop {
            tokio::select! {
                r = &mut open => break r,
                cmd = self.cmds.recv() => match cmd {
                    Some(SessionCommand::Send(m)) => {
                        if let Some(b) = self.queue(&m) { self.buffer_frame(b); }
                    }
                    Some(SessionCommand::Close) | None => return JoinEnd::Cancelled,
                },
            }
        };
        let mut ws = match ws {
            Err(_) => return JoinEnd::Failed(JoinFailure::Timeout),
            Ok(Err(ConnectError::Trust(p))) => return JoinEnd::Failed(JoinFailure::Untrusted(p)),
            Ok(Err(ConnectError::Failed(m))) => {
                return if reconnect.is_some() {
                    JoinEnd::ClosedEarly(None)
                } else {
                    JoinEnd::Failed(classify_join_error(None, &m))
                };
            }
            Ok(Ok(ws)) => ws,
        };
        // the wait for JOIN_ROOM
        let deadline = Instant::now() + bound;
        loop {
            let frame = tokio::select! {
                f = timeout(deadline.saturating_duration_since(Instant::now()), ws.next_frame()) => f,
                cmd = self.cmds.recv() => match cmd {
                    Some(SessionCommand::Send(m)) => {
                        if let Some(b) = self.queue(&m) { self.buffer_frame(b); }
                        continue;
                    }
                    Some(SessionCommand::Close) | None => {
                        self.close_socket(&mut ws).await;
                        return JoinEnd::Cancelled;
                    }
                },
            };
            let frame = match frame {
                Err(_) => {
                    self.close_socket(&mut ws).await;
                    return JoinEnd::Failed(JoinFailure::Timeout);
                }
                Ok(Err(e)) => {
                    let text = crate::error::chain_text(&e);
                    return if reconnect.is_some() {
                        JoinEnd::ClosedEarly(None)
                    } else {
                        JoinEnd::Failed(classify_join_error(None, &text))
                    };
                }
                Ok(Ok(f)) => f,
            };
            match frame.opcode() {
                OpCode::Close => {
                    let code = frame.close_code().map(u16::from);
                    let reason = frame.close_reason().ok().flatten().unwrap_or("").to_owned();
                    return if reconnect.is_some() {
                        JoinEnd::ClosedEarly(code)
                    } else {
                        // The SDK reports a close before JOIN_ROOM with the close code as the
                        // error code and the reason as its message (wire.md 4.9).
                        JoinEnd::Failed(classify_join_error(code.map(i64::from), &reason))
                    };
                }
                OpCode::Binary => match Frame::parse(frame.payload()) {
                    Ok(Frame::JoinRoom {
                        reconnection_token,
                        handshake,
                        ..
                    }) => {
                        return self
                            .finish_join(ws, reconnection_token, handshake, reconnect.is_some())
                            .await;
                    }
                    Ok(Frame::Error { code, message }) => {
                        // the server closes right after; nothing more to read
                        return if reconnect.is_some() {
                            JoinEnd::ClosedEarly(Some(4003))
                        } else {
                            JoinEnd::Failed(classify_join_error(Some(code), &message))
                        };
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    async fn finish_join(
        &mut self,
        mut ws: Ws,
        token: String,
        handshake: &[u8],
        reconnecting: bool,
    ) -> JoinEnd {
        // a reconnection skips the handshake: the old decoder stays
        if !handshake.is_empty() || !reconnecting {
            match SchemaDecoder::from_handshake(handshake) {
                Ok(dec) => *self.mirror.lock() = Some(dec),
                Err(report) => {
                    *self.mirror.lock() = None;
                    self.report(report);
                }
            }
        }
        if ws.send(WsFrame::binary(JOIN_ACK.to_vec())).await.is_err() {
            return JoinEnd::ClosedEarly(None);
        }
        let queued: Vec<Vec<u8>> = self.buffer.drain(..).collect();
        for b in queued {
            if ws.send(WsFrame::binary(b)).await.is_err() {
                return JoinEnd::ClosedEarly(None);
            }
        }
        JoinEnd::Live(Box::new(Live {
            ws,
            joined_at: Instant::now(),
            reconnection_token: token,
        }))
    }

    // ---- reconnecting --------------------------------------------------------------------------

    async fn reconnect(&mut self, seat: &Seat, prev: &Live) -> Reconnected {
        let policy = self.cfg.reconnect;
        if policy.max_retries == 0 || prev.joined_at.elapsed() < policy.min_uptime {
            return Reconnected::GaveUp;
        }
        self.emit(SessionEvent::Reconnecting);
        for attempt in 1..=policy.max_retries {
            let wait = policy.backoff(attempt);
            let sleep = tokio::time::sleep(wait);
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    () = &mut sleep => break,
                    cmd = self.cmds.recv() => match cmd {
                        Some(SessionCommand::Send(m)) => {
                            if let Some(b) = self.queue(&m) { self.buffer_frame(b); }
                        }
                        Some(SessionCommand::Close) | None => return Reconnected::Cancelled,
                    },
                }
            }
            match self
                .join(seat, Some(&prev.reconnection_token), policy.attempt_timeout)
                .await
            {
                JoinEnd::Live(l) => return Reconnected::Live(l),
                JoinEnd::Cancelled => return Reconnected::Cancelled,
                // the connect failed or timed out (a 1006 to the SDK): retry
                JoinEnd::Failed(_) | JoinEnd::ClosedEarly(None) => {}
                // the room answered and refused (4003, an ERROR frame, any code): final
                JoinEnd::ClosedEarly(Some(_)) => return Reconnected::GaveUp,
            }
        }
        Reconnected::GaveUp
    }

    // ---- an established socket -----------------------------------------------------------------

    async fn pump(&mut self, live: &mut Live) -> End {
        let mut last_rx = Instant::now();
        loop {
            if self.consumer_gone {
                self.close_socket(&mut live.ws).await;
                return End::Deliberate;
            }
            tokio::select! {
                () = tokio::time::sleep_until(last_rx + self.cfg.idle_timeout) => {
                    tracing::debug!("room socket silent for {:?}: dropping it", self.cfg.idle_timeout);
                    return End::Closed(None);
                }
                cmd = self.cmds.recv() => match cmd {
                    Some(SessionCommand::Send(m)) => {
                        if let Some(bytes) = self.queue(&m)
                            && live.ws.send(WsFrame::binary(bytes.clone())).await.is_err()
                        {
                            self.buffer_frame(bytes);
                            return End::Closed(None);
                        }
                    }
                    Some(SessionCommand::Close) | None => {
                        self.close_socket(&mut live.ws).await;
                        return End::Deliberate;
                    }
                },
                f = live.ws.next_frame() => match f {
                    Err(e) => {
                        tracing::debug!("room socket error: {e}");
                        return End::Closed(None);
                    }
                    Ok(f) => {
                        last_rx = Instant::now();
                        match f.opcode() {
                            OpCode::Close => return End::Closed(f.close_code().map(u16::from)),
                            OpCode::Binary if self.on_binary(f.payload()) => {
                                return End::Closed(Some(4000));
                            }
                            // pings are answered by the socket; text and pongs carry nothing here
                            _ => {}
                        }
                    }
                },
            }
        }
    }

    /// Decodes one frame; `true` when the server asked the client to leave.
    fn on_binary(&mut self, bytes: &[u8]) -> bool {
        let parsed = match Frame::parse(bytes) {
            Ok(p) => p,
            Err(e) => {
                self.report(DecodeReport {
                    what: "frame".to_owned(),
                    detail: e.to_string(),
                });
                return false;
            }
        };
        match parsed {
            Frame::RoomState(b) => self.apply(b, true),
            Frame::RoomStatePatch(b) => self.apply(b, false),
            Frame::RoomData { ty, payload } => match ServerMsg::decode(&ty, payload.as_ref()) {
                Ok(m) => self.emit(SessionEvent::Message(m)),
                Err(r) => self.report(r),
            },
            Frame::LeaveRoom => return true,
            Frame::Error { code, message } => tracing::debug!(code, message, "room ERROR frame"),
            Frame::JoinRoom { .. }
            | Frame::RoomDataBytes { .. }
            | Frame::Ping
            | Frame::Unknown(_) => {}
        }
        false
    }

    fn apply(&mut self, bytes: &[u8], full: bool) {
        let (result, notes) = {
            let mut g = self.mirror.lock();
            let Some(dec) = g.as_mut() else { return };
            let r = if full {
                dec.apply_full(bytes)
            } else {
                dec.apply_patch(bytes)
            };
            (r, dec.take_reports())
        };
        match result {
            Ok(events) if !events.is_empty() => self.emit(SessionEvent::State(events)),
            Ok(_) => {}
            Err(r) => self.report(r),
        }
        for n in notes {
            self.report(n);
        }
    }

    /// A close frame, then up to two seconds for the peer's.
    async fn close_socket(&mut self, ws: &mut Ws) {
        let _ = ws
            .send(WsFrame::close(yawc::close::CloseCode::Normal, b""))
            .await;
        let _ = timeout(Duration::from_secs(2), async {
            while let Ok(f) = ws.next_frame().await {
                if f.opcode() == OpCode::Close {
                    break;
                }
            }
        })
        .await;
    }
}

/// Whether a `/health` probe means "the server is back". An answer that needs the user's trust
/// decision counts: the server completed a TLS handshake, so it is up, and restarting the session
/// is what puts the certificate prompt in front of the user (polling on would never show it).
fn probe_says_up(r: &Result<(), NetError>) -> bool {
    matches!(r, Ok(()) | Err(NetError::Trust(_)))
}

enum Reconnected {
    Live(Box<Live>),
    Cancelled,
    GaveUp,
}

// ---- the matchmake request itself -----------------------------------------------------------------

/// The seat reservation the matchmaker answers.
#[derive(Debug, serde::Deserialize)]
struct SeatReservation {
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(rename = "roomId")]
    room_id: String,
    #[serde(rename = "processId")]
    process_id: String,
    #[serde(rename = "publicAddress")]
    public_address: Option<String>,
}

/// The matchmake body: `{zone, arrive, zonePassword?}` (WIRE-03).
pub(crate) fn matchmake_body(opts: &JoinOptions) -> String {
    let mut s = format!(
        "{{\"zone\":{},\"arrive\":{}",
        serde_json::to_string(&opts.zone).unwrap_or_else(|_| "\"\"".into()),
        opts.arrive
    );
    if let Some(p) = &opts.password {
        s.push_str(",\"zonePassword\":");
        s.push_str(&serde_json::to_string(p).unwrap_or_else(|_| "\"\"".into()));
    }
    s.push('}');
    s
}

/// WIRE-04: `{ws|wss}://host[:port]/<processId>/<roomId>?sessionId=…&_authToken=…`, the SDK's
/// parameters in the SDK's order, the token appended raw (it is base64url, query-safe).
pub(crate) fn ws_url(
    origin: &crate::Origin,
    seat_process: &str,
    seat_room: &str,
    session_id: &str,
    token: Option<&str>,
    public_address: Option<&str>,
) -> Result<url::Url, String> {
    let base = match public_address {
        Some(a) => format!("{}://{a}", if origin.is_secure() { "wss" } else { "ws" }),
        None => origin.ws_base(),
    };
    let mut text = format!("{base}/{seat_process}/{seat_room}?sessionId={session_id}");
    if let Some(t) = token {
        text.push_str("&_authToken=");
        text.push_str(t);
    }
    url::Url::parse(&text).map_err(|e| format!("bad room address {text}: {e}"))
}

async fn matchmake(http: &Http, opts: &JoinOptions) -> Result<Seat, JoinFailure> {
    let rb = http
        .request(reqwest::Method::POST, "/matchmake/joinOrCreate/world")
        .map_err(|e| JoinFailure::Other(e.message_or("")))?
        .header("accept", "application/json")
        .header("content-type", "application/json")
        .body(matchmake_body(opts));
    let res = match http.send(rb).await {
        Ok(r) => r,
        Err(NetError::Trust(p)) => return Err(JoinFailure::Untrusted(p)),
        Err(NetError::Timeout(_)) => return Err(JoinFailure::Timeout),
        Err(e) => return Err(JoinFailure::Other(e.message_or(""))),
    };
    if !res.is_ok() {
        // The SDK raises ServerError(status, body.message ?? body.error): the HTTP status is
        // the `code`, the message what the server said.
        let body = res.json();
        let message = body
            .as_ref()
            .and_then(|b| {
                b.get("message")
                    .and_then(|m| m.as_str())
                    .or_else(|| b.get("error").and_then(|m| m.as_str()))
            })
            .unwrap_or("")
            .to_owned();
        return Err(classify_join_error(Some(i64::from(res.status)), &message));
    }
    let seat: SeatReservation = serde_json::from_slice(&res.body)
        .map_err(|e| JoinFailure::Other(format!("unreadable seat reservation: {e}")))?;
    let token = http.bearer();
    let ws_url = ws_url(
        &http.origin,
        &seat.process_id,
        &seat.room_id,
        &seat.session_id,
        token.as_deref(),
        seat.public_address.as_deref(),
    )
    .map_err(JoinFailure::Other)?;
    Ok(Seat { ws_url })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_34_a_probe_that_needs_a_trust_decision_counts_as_up() {
        let prompt = crate::tls::TrustPrompt {
            host: "h".into(),
            fingerprint: "sha256/x".into(),
            reason: String::new(),
            subject: String::new(),
            issuer: String::new(),
        };
        assert!(probe_says_up(&Ok(())));
        assert!(probe_says_up(&Err(NetError::Trust(prompt))));
        assert!(!probe_says_up(&Err(NetError::Status {
            status: 503,
            reason: String::new()
        })));
        assert!(!probe_says_up(&Err(NetError::Transport("refused".into()))));
        assert!(!probe_says_up(&Err(NetError::Timeout("health probe"))));
    }

    #[test]
    fn wire_03_the_matchmake_body() {
        let o = JoinOptions {
            zone: "uponu".into(),
            arrive: false,
            password: None,
        };
        assert_eq!(matchmake_body(&o), "{\"zone\":\"uponu\",\"arrive\":false}");
        let o = JoinOptions {
            zone: "x".into(),
            arrive: true,
            password: Some("p\"w".into()),
        };
        assert_eq!(
            matchmake_body(&o),
            "{\"zone\":\"x\",\"arrive\":true,\"zonePassword\":\"p\\\"w\"}"
        );
    }

    #[test]
    fn wire_04_the_socket_url() {
        let o = crate::Origin::parse("http://127.0.0.1:2700").unwrap();
        let u = ws_url(
            &o,
            "SaPFQ1lwz",
            "A-W1Vtc8R",
            "lzGJEemAV",
            Some("tok-en_1"),
            None,
        )
        .unwrap();
        assert_eq!(
            u.as_str(),
            "ws://127.0.0.1:2700/SaPFQ1lwz/A-W1Vtc8R?sessionId=lzGJEemAV&_authToken=tok-en_1"
        );
        let o = crate::Origin::parse("https://h.example").unwrap();
        let u = ws_url(&o, "p", "r", "s", None, None).unwrap();
        assert_eq!(u.as_str(), "wss://h.example/p/r?sessionId=s");
        let u = ws_url(&o, "p", "r", "s", Some("t"), Some("pub.example:2567")).unwrap();
        assert_eq!(
            u.as_str(),
            "wss://pub.example:2567/p/r?sessionId=s&_authToken=t"
        );
    }

    #[test]
    fn wire_16_the_reconnect_url_matches_the_recorded_one() {
        let o = crate::Origin::parse("http://127.0.0.1:2700").unwrap();
        let mut u = ws_url(&o, "SaPFQ1lwz", "A-W1Vtc8R", "lzGJEemAV", Some("TOK"), None).unwrap();
        u.query_pairs_mut()
            .append_pair("reconnectionToken", "oo8aXgJuy")
            .append_pair("skipHandshake", "true");
        assert_eq!(
            u.as_str(),
            "ws://127.0.0.1:2700/SaPFQ1lwz/A-W1Vtc8R?sessionId=lzGJEemAV&_authToken=TOK&reconnectionToken=oo8aXgJuy&skipHandshake=true"
        );
    }
}
