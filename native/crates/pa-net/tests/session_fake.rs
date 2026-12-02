//! The room session against scripted servers: join, kick, drops, reconnection, the health poll,
//! timeouts, the send buffer, the frame limit, teardown and the TLS path of the socket.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use futures_util::SinkExt;
use pa_net::{
    CloseReason, HealthSchedule, JoinFailure, JoinOptions, ReconnectPolicy, RoomSession,
    SessionConfig, SessionEvent, SessionHandle, tls,
};
use pa_wire::{ClientMsg, Frame, Tile};
use yawc::frame::{Frame as WsFrame, OpCode};

type Events = pa_net::EventRx<SessionEvent>;

const TOKEN: &str = "TOKEN123";

fn fast() -> SessionConfig {
    SessionConfig {
        health: HealthSchedule {
            first: Duration::from_millis(60),
            every: Duration::from_millis(60),
        },
        reconnect: ReconnectPolicy {
            min_uptime: Duration::ZERO,
            ..ReconnectPolicy::once()
        },
        ..SessionConfig::default()
    }
}

async fn next(rx: &mut Events) -> SessionEvent {
    tokio::time::timeout(Duration::from_secs(15), rx.recv())
        .await
        .expect("an event within 15 s")
        .expect("the stream ended")
}

/// Events until one matches; the ones before it are returned too.
async fn until(rx: &mut Events, pred: impl Fn(&SessionEvent) -> bool) -> Vec<SessionEvent> {
    let mut seen = Vec::new();
    loop {
        let e = next(rx).await;
        let hit = pred(&e);
        seen.push(e);
        if hit {
            return seen;
        }
    }
}

/// What the server saw from the client.
#[derive(Default, Clone)]
struct Seen {
    frames: Arc<Mutex<Vec<Vec<u8>>>>,
    closes: Arc<Mutex<Vec<Option<u16>>>>,
}

impl Seen {
    fn data_types(&self) -> Vec<String> {
        self.frames
            .lock()
            .unwrap()
            .iter()
            .filter_map(|b| match Frame::parse(b) {
                Ok(Frame::RoomData {
                    ty: pa_wire::MsgType::Str(s),
                    ..
                }) => Some(s),
                _ => None,
            })
            .collect()
    }
}

enum After {
    Hold,
    Close(u16),
    Drop,
}

/// Replays the recorded join: JOIN_ROOM, wait for the ack, the next `n_state` frames, then `after`.
fn transcript(n_state: usize, after: After, seen: Seen) -> WsHandler {
    let frames = Arc::new(recorded_join_frames());
    let after = Arc::new(after);
    Arc::new(move |mut ws: WsServerSocket, _path: String| {
        let (frames, after, seen) = (frames.clone(), after.clone(), seen.clone());
        Box::pin(async move {
            ws.send(WsFrame::binary(frames[0].clone())).await.unwrap();
            // the ack, then the rest
            let mut acked = false;
            loop {
                let f = match ws.next_frame().await {
                    Ok(f) => f,
                    Err(_) => return,
                };
                match f.opcode() {
                    OpCode::Binary => {
                        if !acked {
                            assert_eq!(
                                f.payload().as_ref(),
                                &[10u8],
                                "the first client frame is the JOIN_ROOM ack"
                            );
                            acked = true;
                            for fr in frames.iter().skip(1).take(n_state) {
                                ws.send(WsFrame::binary(fr.clone())).await.unwrap();
                            }
                            match &*after {
                                After::Hold => {}
                                After::Close(c) => {
                                    let _ = ws.send(WsFrame::close((*c).into(), b"fixture")).await;
                                    return;
                                }
                                After::Drop => return,
                            }
                        } else {
                            seen.frames.lock().unwrap().push(f.payload().to_vec());
                        }
                    }
                    OpCode::Close => {
                        seen.closes
                            .lock()
                            .unwrap()
                            .push(f.close_code().map(u16::from));
                        return;
                    }
                    _ => {}
                }
            }
        })
    })
}

struct Rig {
    http_srv: FakeHttp,
    ws: FakeWs,
    http: pa_net::Http,
}

async fn rig(handler: WsHandler) -> Rig {
    rig_with_health(handler, 200).await
}

async fn rig_with_health(handler: WsHandler, health: u16) -> Rig {
    let ws = FakeWs::start(handler).await;
    let port = ws.port;
    let http_srv = FakeHttp::start(move |r| match r.path.as_str() {
        "/matchmake/joinOrCreate/world" => Resp::json(
            200,
            &format!("{{\"name\":\"world\",\"sessionId\":\"SESS\",\"roomId\":\"ROOM\",\"processId\":\"PROC\",\"publicAddress\":\"127.0.0.1:{port}\"}}"),
        ),
        "/health" => Resp::json(health, "{\"ok\":true}"),
        _ => Resp::empty(404),
    })
    .await;
    let http = http_for(&http_srv.origin(), Some(TOKEN));
    Rig { http_srv, ws, http }
}

fn opts() -> JoinOptions {
    JoinOptions {
        zone: "uponu".into(),
        arrive: true,
        password: Some("pw".into()),
    }
}

fn connect(r: &Rig, cfg: SessionConfig) -> (SessionHandle, Events) {
    RoomSession::connect_with(&r.http, opts(), cfg)
}

#[tokio::test]
async fn wire_02_to_05_a_join_replays_the_recorded_transcript_into_the_mirror() {
    let seen = Seen::default();
    let r = rig(transcript(60, After::Hold, seen.clone())).await;
    let (h, mut rx) = connect(&r, fast());
    let evs = until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    assert_eq!(evs, [SessionEvent::Joined]);
    // the matchmake POST (WIRE-02, WIRE-03) and the socket URL (WIRE-04)
    let mm = r
        .http_srv
        .requests()
        .into_iter()
        .find(|q| q.path.starts_with("/matchmake"))
        .unwrap();
    assert_eq!(mm.method, "POST");
    assert_eq!(mm.header("authorization"), Some("Bearer TOKEN123"));
    assert_eq!(mm.header("accept"), Some("application/json"));
    assert_eq!(mm.header("content-type"), Some("application/json"));
    assert_eq!(
        String::from_utf8_lossy(&mm.body),
        "{\"zone\":\"uponu\",\"arrive\":true,\"zonePassword\":\"pw\"}"
    );
    assert_eq!(
        r.ws.upgrades.lock().unwrap().as_slice(),
        ["/PROC/ROOM?sessionId=SESS&_authToken=TOKEN123"]
    );
    // state arrives as events and the mirror holds it
    let mut got_state = false;
    let mut got_message = false;
    for _ in 0..80 {
        match tokio::time::timeout(Duration::from_millis(400), rx.recv()).await {
            Ok(Some(SessionEvent::State(e))) => {
                assert!(!e.is_empty());
                got_state = true;
            }
            Ok(Some(SessionEvent::Message(_))) => got_message = true,
            Ok(Some(SessionEvent::DecodeReport(d))) => panic!("unexpected decode report {d:?}"),
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    assert!(got_state && got_message);
    let n = h
        .mirror()
        .with(|d| d.state().characters.len())
        .expect("a decoder");
    assert!(
        n > 0,
        "the recorded session has characters by the end of its first patches ({n})"
    );
    h.close();
    h.closed().await;
}

#[tokio::test]
async fn wire_39_pings_are_answered() {
    let ponged = Arc::new(Mutex::new(false));
    let p2 = ponged.clone();
    let frames = Arc::new(recorded_join_frames());
    let handler: WsHandler = Arc::new(move |mut ws: WsServerSocket, _| {
        let (p2, frames) = (p2.clone(), frames.clone());
        Box::pin(async move {
            ws.send(WsFrame::binary(frames[0].clone())).await.unwrap();
            let _ = ws.next_frame().await; // the ack
            ws.send(WsFrame::ping("hello")).await.unwrap();
            let t0 = std::time::Instant::now();
            while t0.elapsed() < Duration::from_secs(5) {
                match tokio::time::timeout(Duration::from_millis(200), ws.next_frame()).await {
                    Ok(Ok(f)) if f.opcode() == OpCode::Pong => {
                        assert_eq!(f.payload().as_ref(), b"hello");
                        *p2.lock().unwrap() = true;
                        return;
                    }
                    Ok(Ok(_)) => {}
                    _ => {}
                }
            }
        })
    });
    let r = rig(handler).await;
    let (h, mut rx) = connect(&r, fast());
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    for _ in 0..50 {
        if *ponged.lock().unwrap() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        *ponged.lock().unwrap(),
        "the client answered the ping with the same payload"
    );
    h.close();
}

#[tokio::test]
async fn wire_13_join_failures_are_classified() {
    for (frame_message, want) in [
        ("unauthorized", JoinFailure::Auth),
        ("forbidden", JoinFailure::Forbidden),
        ("zone-locked", JoinFailure::ZoneLocked),
        ("boom", JoinFailure::Other("boom".into())),
    ] {
        // ERROR 526 <message>, then close 4002, as the server does
        let msg = frame_message.to_owned();
        let handler: WsHandler = Arc::new(move |mut ws: WsServerSocket, _| {
            let msg = msg.clone();
            Box::pin(async move {
                let mut f = vec![11u8, 0xCD, 0x0E, 0x02, 0xA0 | msg.len() as u8];
                f.extend_from_slice(msg.as_bytes());
                ws.send(WsFrame::binary(f)).await.unwrap();
                let _ = ws.send(WsFrame::close(4002.into(), b"")).await;
            })
        });
        let r = rig(handler).await;
        let (_h, mut rx) = connect(&r, fast());
        assert_eq!(
            next(&mut rx).await,
            SessionEvent::JoinFailed(want),
            "{frame_message}"
        );
        assert!(
            tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .is_none(),
            "the stream ends"
        );
    }
    // a close before JOIN_ROOM with no ERROR frame: the close code is the error code, the reason the message
    let handler: WsHandler = Arc::new(|mut ws: WsServerSocket, _| {
        Box::pin(async move {
            let _ = ws.send(WsFrame::close(4002.into(), b"")).await;
        })
    });
    let r = rig(handler).await;
    let (_h, mut rx) = connect(&r, fast());
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::Other(String::new()))
    );
}

#[tokio::test]
async fn wire_13_matchmake_failures_are_classified() {
    for (status, body, want) in [
        (
            522,
            "{\"code\":522,\"error\":\"room \\\"world\\\" has been disposed.\"}",
            JoinFailure::Other("room \"world\" has been disposed.".into()),
        ),
        (401, "{\"error\":\"nope\"}", JoinFailure::Auth),
        (
            503,
            "{\"code\":503,\"error\":\"forbidden zone\"}",
            JoinFailure::Forbidden,
        ),
        (500, "not json", JoinFailure::Other(String::new())),
    ] {
        let srv = FakeHttp::start(move |_| Resp::json(status, body)).await;
        let http = http_for(&srv.origin(), Some(TOKEN));
        let (_h, mut rx) = RoomSession::connect_with(&http, opts(), fast());
        assert_eq!(
            next(&mut rx).await,
            SessionEvent::JoinFailed(want),
            "{status}"
        );
    }
    // no TCP at all
    let http = http_for("http://127.0.0.1:1", Some(TOKEN));
    let (_h, mut rx) = RoomSession::connect_with(&http, opts(), fast());
    assert!(
        matches!(next(&mut rx).await, SessionEvent::JoinFailed(JoinFailure::Other(m)) if !m.is_empty())
    );
}

#[tokio::test]
async fn wire_14_a_kick_is_final() {
    let r = rig(transcript(2, After::Close(4100), Seen::default())).await;
    let (_h, mut rx) = connect(&r, fast());
    let evs = until(&mut rx, |e| matches!(e, SessionEvent::Closed(_))).await;
    assert_eq!(evs.last(), Some(&SessionEvent::Closed(CloseReason::Kicked)));
    assert!(
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .is_none(),
        "no reconnect, no poll"
    );
    assert_eq!(r.ws.upgrades.lock().unwrap().len(), 1);
    assert!(r.http_srv.requests().iter().all(|q| q.path != "/health"));
}

#[tokio::test]
async fn wire_15_an_unexpected_close_ends_in_the_overlay_and_the_health_poll_restarts_the_session()
{
    for code in [4001u16, 4002, 4000, 1009, 4003] {
        let r = rig(transcript(2, After::Close(code), Seen::default())).await;
        let (_h, mut rx) = connect(&r, fast());
        let evs = until(&mut rx, |e| matches!(e, SessionEvent::ServerBack)).await;
        assert!(
            evs.contains(&SessionEvent::Closed(CloseReason::ServerGone)),
            "{code}: {evs:?}"
        );
        assert!(
            !evs.contains(&SessionEvent::Reconnecting),
            "{code} is not a reconnect code"
        );
        assert!(r.http_srv.requests().iter().any(|q| q.path == "/health"));
        assert!(
            rx.recv().await.is_none(),
            "the stream ends after ServerBack"
        );
    }
    // 1000 is the server saying goodbye: nothing to show
    let r = rig(transcript(2, After::Close(1000), Seen::default())).await;
    let (_h, mut rx) = connect(&r, fast());
    let evs = until(&mut rx, |e| matches!(e, SessionEvent::Closed(_))).await;
    assert_eq!(
        evs.last(),
        Some(&SessionEvent::Closed(CloseReason::Code(1000)))
    );
    assert!(rx.recv().await.is_none());
}

#[tokio::test]
async fn wire_15_the_poll_keeps_going_until_health_answers() {
    // /health answers 503 twice, then 200
    let ws = FakeWs::start(transcript(1, After::Close(4001), Seen::default())).await;
    let port = ws.port;
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let http_srv = FakeHttp::start(move |r| match r.path.as_str() {
        "/health" => {
            if n2.fetch_add(1, Ordering::SeqCst) < 2 { Resp::json(503, "{}") } else { Resp::json(200, "{}") }
        }
        _ => Resp::json(200, &format!("{{\"sessionId\":\"S\",\"roomId\":\"R\",\"processId\":\"P\",\"publicAddress\":\"127.0.0.1:{port}\"}}")),
    })
    .await;
    let http = http_for(&http_srv.origin(), Some(TOKEN));
    let (_h, mut rx) = RoomSession::connect_with(&http, opts(), fast());
    until(&mut rx, |e| matches!(e, SessionEvent::ServerBack)).await;
    assert_eq!(n.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn wire_16_a_drop_tries_the_reconnection_token_once_and_gives_up_on_4003() {
    for drop in [After::Drop, After::Close(4010), After::Close(1001)] {
        let first = Arc::new(AtomicUsize::new(0));
        let f2 = first.clone();
        let inner = transcript(2, drop, Seen::default());
        // the second connection is the retry: refuse it the way the server does (ERROR 524, close 4003)
        let handler: WsHandler = Arc::new(move |ws: WsServerSocket, path: String| {
            if f2.fetch_add(1, Ordering::SeqCst) == 0 {
                inner(ws, path)
            } else {
                Box::pin(async move {
                    let mut ws = ws;
                    // ERROR 524 "expired" (the server's text is "seat reservation expired.")
                    let mut f = vec![11u8, 0xCD, 0x0C, 0x02, 0xA7];
                    f.extend_from_slice(b"expired");
                    let _ = ws.send(WsFrame::binary(f)).await;
                    let _ = ws.send(WsFrame::close(4003.into(), b"")).await;
                })
            }
        });
        let r = rig(handler).await;
        let (_h, mut rx) = connect(&r, fast());
        let evs = until(&mut rx, |e| matches!(e, SessionEvent::ServerBack)).await;
        let pos = |e: &SessionEvent| evs.iter().position(|x| x == e);
        assert!(
            pos(&SessionEvent::Reconnecting).unwrap()
                < pos(&SessionEvent::Closed(CloseReason::ServerGone)).unwrap()
        );
        let ups = r.ws.upgrades.lock().unwrap().clone();
        assert_eq!(ups.len(), 2);
        // the token of the JOIN_ROOM frame the first connection was given, the SDK's parameters
        let join = recorded_join_frames().remove(0);
        let Ok(Frame::JoinRoom {
            reconnection_token, ..
        }) = Frame::parse(&join)
        else {
            panic!()
        };
        assert_eq!(
            ups[1],
            format!(
                "/PROC/ROOM?sessionId=SESS&_authToken=TOKEN123&reconnectionToken={reconnection_token}&skipHandshake=true"
            )
        );
    }
}

#[tokio::test]
async fn wire_16_a_session_that_was_up_less_than_5_s_is_not_retried() {
    let cfg = SessionConfig {
        reconnect: ReconnectPolicy::once(),
        ..fast()
    };
    let r = rig(transcript(2, After::Drop, Seen::default())).await;
    let (_h, mut rx) = connect(&r, cfg);
    let evs = until(&mut rx, |e| matches!(e, SessionEvent::ServerBack)).await;
    assert!(!evs.contains(&SessionEvent::Reconnecting));
    assert_eq!(r.ws.upgrades.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn wire_16_a_reconnection_that_the_server_accepts_flushes_the_buffer_and_keeps_the_state() {
    let conn = Arc::new(AtomicUsize::new(0));
    let c2 = conn.clone();
    let seen = Seen::default();
    let seen2 = seen.clone();
    let first = transcript(30, After::Close(4010), Seen::default());
    let handler: WsHandler = Arc::new(move |mut ws: WsServerSocket, path: String| {
        if c2.fetch_add(1, Ordering::SeqCst) == 0 {
            return first(ws, path);
        }
        let seen = seen2.clone();
        Box::pin(async move {
            // accepted: JOIN_ROOM with a NEW token and an empty reflection (skipHandshake)
            let mut f = vec![10u8, 4];
            f.extend_from_slice(b"NEWT");
            f.push(6);
            f.extend_from_slice(b"schema");
            f.push(0);
            ws.send(WsFrame::binary(f)).await.unwrap();
            while let Ok(fr) = ws.next_frame().await {
                match fr.opcode() {
                    OpCode::Binary => seen.frames.lock().unwrap().push(fr.payload().to_vec()),
                    OpCode::Close => return,
                    _ => {}
                }
            }
        })
    });
    let r = rig(handler).await;
    // a policy with a visible delay, so messages sent during it are buffered
    let policy = ReconnectPolicy {
        delay: Duration::from_millis(100),
        min_delay: Duration::from_millis(300),
        max_delay: Duration::from_millis(300),
        ..fast().reconnect
    };
    let (h, mut rx) = connect(
        &r,
        SessionConfig {
            reconnect: policy,
            ..fast()
        },
    );
    until(&mut rx, |e| matches!(e, SessionEvent::Reconnecting)).await;
    h.send(ClientMsg::PlayerMove(Tile { col: 1, row: 2 }));
    h.send(ClientMsg::PlayerSit(true));
    until(&mut rx, |e| matches!(e, SessionEvent::Reconnected)).await;
    for _ in 0..50 {
        if seen.data_types().len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let frames = seen.frames.lock().unwrap().clone();
    assert_eq!(frames[0], [10u8], "the ack comes first");
    assert_eq!(
        seen.data_types(),
        ["playerMove", "playerSit"],
        "buffered messages follow, in order"
    );
    assert!(
        h.mirror().with(|d| d.state().characters.len()).unwrap() > 0,
        "the old decoder and state stayed"
    );
    h.close();
}

#[tokio::test]
async fn wire_40_the_send_buffer_keeps_ten_and_drops_the_oldest() {
    let seen = Seen::default();
    let r = rig(transcript(1, After::Hold, seen.clone())).await;
    let (h, mut rx) = connect(&r, fast());
    // sent before the session has even matchmade
    for i in 0..12 {
        h.send(ClientMsg::PlayerMove(Tile { col: i, row: 0 }));
    }
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    for _ in 0..60 {
        if seen.data_types().len() >= 10 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let frames = seen.frames.lock().unwrap().clone();
    assert_eq!(frames.len(), 10);
    let cols: Vec<i64> = frames
        .iter()
        .map(|b| match Frame::parse(b).unwrap() {
            Frame::RoomData {
                payload: Some(p), ..
            } => p
                .as_map()
                .unwrap()
                .iter()
                .find(|(k, _)| k.as_str() == Some("col"))
                .unwrap()
                .1
                .as_i64()
                .unwrap(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        cols,
        (2..12).collect::<Vec<_>>(),
        "the two oldest were dropped"
    );
    h.close();
}

#[tokio::test]
async fn wire_46_a_frame_over_12_mib_is_not_sent_and_5_mib_is_() {
    let seen = Seen::default();
    let r = rig(transcript(1, After::Hold, seen.clone())).await;
    let (h, mut rx) = connect(&r, fast());
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    h.send(ClientMsg::ArcadeSavePut {
        game: "g".into(),
        data: vec![7u8; 13 << 20],
    });
    let e = until(&mut rx, |e| matches!(e, SessionEvent::SendRefused { .. })).await;
    match e.last().unwrap() {
        SessionEvent::SendRefused { ty, bytes } => {
            assert_eq!(*ty, "arcadeSavePut");
            assert!(*bytes > 12 << 20);
        }
        _ => unreachable!(),
    }
    h.send(ClientMsg::ArcadeSavePut {
        game: "g".into(),
        data: vec![7u8; 5 << 20],
    });
    for _ in 0..100 {
        if !seen.frames.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let frames = seen.frames.lock().unwrap().clone();
    assert_eq!(frames.len(), 1, "only the 5 MiB save went out");
    assert!(frames[0].len() > 5 << 20);
    h.close();
    h.closed().await;
}

#[tokio::test]
async fn wire_45_a_deliberate_close_is_never_a_drop() {
    let seen = Seen::default();
    let r = rig(transcript(2, After::Hold, seen.clone())).await;
    let (h, mut rx) = connect(&r, fast());
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    h.close();
    let evs = until(&mut rx, |e| matches!(e, SessionEvent::Closed(_))).await;
    assert_eq!(
        evs.last(),
        Some(&SessionEvent::Closed(CloseReason::Deliberate))
    );
    tokio::time::timeout(Duration::from_secs(5), h.closed())
        .await
        .expect("the task ends");
    assert!(h.is_finished());
    assert_eq!(
        seen.closes.lock().unwrap().as_slice(),
        [Some(1000)],
        "the server saw a normal close frame"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        r.http_srv.requests().iter().all(|q| q.path != "/health"),
        "no overlay, no poll"
    );
    assert_eq!(r.ws.upgrades.lock().unwrap().len(), 1);
    // and a close during the connect wait
    let hole = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hport = hole.local_addr().unwrap().port();
    let _keep = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = hole.accept().await {
            held.push(s);
        }
    });
    let srv = FakeHttp::start(move |_| Resp::json(200, &format!("{{\"sessionId\":\"S\",\"roomId\":\"R\",\"processId\":\"P\",\"publicAddress\":\"127.0.0.1:{hport}\"}}"))).await;
    let http = http_for(&srv.origin(), Some(TOKEN));
    let (h, mut rx) = RoomSession::connect_with(&http, opts(), fast());
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.close();
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::Closed(CloseReason::Deliberate)
    );
    h.closed().await;
}

#[tokio::test]
async fn wire_45_dropping_every_handle_ends_the_session() {
    let seen = Seen::default();
    let r = rig(transcript(1, After::Hold, seen.clone())).await;
    let (h, mut rx) = connect(&r, fast());
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    drop(h);
    for _ in 0..60 {
        if !seen.closes.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(seen.closes.lock().unwrap().as_slice(), [Some(1000)]);
}

#[tokio::test]
async fn wire_51_each_wait_of_the_join_path_has_a_timeout() {
    let cfg = SessionConfig {
        join_timeout: Duration::from_millis(400),
        ..fast()
    };
    // 1: the matchmake POST never answers
    let hole = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hport = hole.local_addr().unwrap().port();
    let _keep = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = hole.accept().await {
            held.push(s);
        }
    });
    let http = http_for(&format!("http://127.0.0.1:{hport}"), Some(TOKEN));
    let (_h, mut rx) = RoomSession::connect_with(&http, opts(), cfg.clone());
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::Timeout)
    );
    // 2: the socket connects but the upgrade is never answered
    let srv = FakeHttp::start(move |_| Resp::json(200, &format!("{{\"sessionId\":\"S\",\"roomId\":\"R\",\"processId\":\"P\",\"publicAddress\":\"127.0.0.1:{hport}\"}}"))).await;
    let http = http_for(&srv.origin(), Some(TOKEN));
    let (_h, mut rx) = RoomSession::connect_with(&http, opts(), cfg.clone());
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::Timeout)
    );
    // 3: the upgrade completes and JOIN_ROOM never comes
    let handler: WsHandler = Arc::new(|mut ws: WsServerSocket, _| {
        Box::pin(async move { while ws.next_frame().await.is_ok() {} })
    });
    let r = rig(handler).await;
    let t0 = std::time::Instant::now();
    let (_h, mut rx) = connect(&r, cfg);
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::Timeout)
    );
    assert!(t0.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn wire_40_deflate_is_offered_and_the_session_works_with_it_off() {
    for deflate in [true, false] {
        let r = rig(transcript(5, After::Hold, Seen::default())).await;
        let (h, mut rx) = connect(&r, SessionConfig { deflate, ..fast() });
        until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
        let ext = r.ws.extensions.lock().unwrap().clone();
        match (deflate, &ext[0]) {
            (true, Some(e)) => assert!(e.contains("permessage-deflate"), "{e}"),
            (false, None) => {}
            other => panic!("{other:?}"),
        }
        h.close();
        h.closed().await;
    }
}

#[tokio::test]
async fn http_30_the_socket_goes_through_the_same_trust_decision() {
    // the matchmake server is trusted; the room's certificate is new
    let http_cert = self_signed(&["localhost"]);
    let ws_cert = self_signed(&["localhost"]);
    let ws = FakeWs::start_tls(
        transcript(2, After::Hold, Seen::default()),
        server_config(&ws_cert),
    )
    .await;
    let wsport = ws.port;
    let srv = FakeHttp::start_tls(
        move |_| Resp::json(200, &format!("{{\"sessionId\":\"S\",\"roomId\":\"R\",\"processId\":\"P\",\"publicAddress\":\"localhost:{wsport}\"}}")),
        server_config(&http_cert),
    )
    .await;
    let handle = tls::TrustHandle::default();
    handle.accept("localhost", &tls::fingerprint(http_cert.der.as_ref()));
    let http = tofu_http(
        &format!("https://localhost:{}", srv.port),
        &handle,
        Some(TOKEN),
    );
    let (_h, mut rx) = RoomSession::connect_with(&http, opts(), fast());
    let p = match next(&mut rx).await {
        SessionEvent::JoinFailed(JoinFailure::Untrusted(p)) => p,
        other => panic!("{other:?}"),
    };
    assert_eq!(p.fingerprint, tls::fingerprint(ws_cert.der.as_ref()));
    handle.accept(&p.host, &p.fingerprint);
    let (h, mut rx) = RoomSession::connect_with(&http, opts(), fast());
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    h.close();
    h.closed().await;
}

#[tokio::test]
async fn http_42_the_socket_is_tunnelled_through_an_http_proxy_from_the_environment() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let seen = Seen::default();
    let r = rig(transcript(2, After::Hold, seen)).await;
    let wsport = r.ws.port;
    let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pport = proxy.local_addr().unwrap().port();
    let connects = Arc::new(Mutex::new(Vec::<String>::new()));
    let c2 = connects.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = proxy.accept().await {
            let c2 = c2.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if c.read_exact(&mut b).await.is_err() {
                        return;
                    }
                    head.push(b[0]);
                }
                c2.lock().unwrap().push(
                    String::from_utf8_lossy(&head)
                        .lines()
                        .next()
                        .unwrap()
                        .to_owned(),
                );
                let mut up = tokio::net::TcpStream::connect(("127.0.0.1", wsport))
                    .await
                    .unwrap();
                c.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
            });
        }
    });
    let env: Arc<dyn Fn(&str) -> Option<String> + Send + Sync> =
        Arc::new(move |k| (k == "HTTP_PROXY").then(|| format!("http://127.0.0.1:{pport}")));
    // the HTTP side: reqwest reads its own environment, so the matchmake goes direct here; the
    // socket is what this checks
    let (h, mut rx) = RoomSession::connect_with_env(&r.http, opts(), fast(), env);
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    assert_eq!(
        connects.lock().unwrap().as_slice(),
        [format!("CONNECT 127.0.0.1:{wsport} HTTP/1.1")]
    );
    h.close();
    h.closed().await;
}

#[tokio::test]
async fn wire_39_a_silent_socket_is_dropped_after_the_idle_timeout() {
    // the server joins the client and then says nothing at all, not even a ping
    let r = rig(transcript(1, After::Hold, Seen::default())).await;
    let cfg = SessionConfig {
        idle_timeout: Duration::from_millis(500),
        reconnect: ReconnectPolicy::none(),
        ..fast()
    };
    let (_h, mut rx) = connect(&r, cfg);
    let t0 = std::time::Instant::now();
    let evs = until(&mut rx, |e| matches!(e, SessionEvent::Closed(_))).await;
    assert_eq!(
        evs.last(),
        Some(&SessionEvent::Closed(CloseReason::ServerGone))
    );
    assert!(t0.elapsed() >= Duration::from_millis(500) && t0.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn wire_15_the_default_schedule_in_real_time_first_1500_ms_then_every_2000_ms() {
    let ws = FakeWs::start(transcript(1, After::Close(4001), Seen::default())).await;
    let port = ws.port;
    let probes = Arc::new(Mutex::new(Vec::<std::time::Instant>::new()));
    let p2 = probes.clone();
    let http_srv = FakeHttp::start(move |r| match r.path.as_str() {
        "/health" => {
            let mut g = p2.lock().unwrap();
            g.push(std::time::Instant::now());
            if g.len() < 3 { Resp::json(503, "{}") } else { Resp::json(200, "{}") }
        }
        _ => Resp::json(200, &format!("{{\"sessionId\":\"S\",\"roomId\":\"R\",\"processId\":\"P\",\"publicAddress\":\"127.0.0.1:{port}\"}}")),
    })
    .await;
    let http = http_for(&http_srv.origin(), Some(TOKEN));
    // the default config: only the drop's reconnect policy is relaxed so the timing starts at once
    let cfg = SessionConfig {
        reconnect: ReconnectPolicy::none(),
        ..SessionConfig::default()
    };
    let (_h, mut rx) = RoomSession::connect_with(&http, opts(), cfg);
    let evs = until(&mut rx, |e| matches!(e, SessionEvent::Closed(_))).await;
    let gone = std::time::Instant::now();
    assert_eq!(
        evs.last(),
        Some(&SessionEvent::Closed(CloseReason::ServerGone))
    );
    until(&mut rx, |e| matches!(e, SessionEvent::ServerBack)).await;
    let at = probes.lock().unwrap().clone();
    assert_eq!(at.len(), 3);
    let first = at[0].duration_since(gone).as_millis();
    assert!(
        (1400..1800).contains(&first),
        "first probe {first} ms after the close"
    );
    for w in at.windows(2) {
        let gap = w[1].duration_since(w[0]).as_millis();
        assert!((1900..2400).contains(&gap), "probe gap {gap} ms");
    }
}
