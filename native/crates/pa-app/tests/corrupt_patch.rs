//! Acceptance: a corrupt state patch exits 2 (PLAN.md exit codes), end to end.
//!
//! A scripted room speaks the real Colyseus protocol with the recorded join transcript, then sends
//! one garbage `ROOM_STATE_PATCH`. The path under test is the one a real server's bug would take:
//! socket -> pa-net session -> schema decoder -> `SessionEvent::DecodeReport` -> `Engine` verdicts ->
//! `smoke::classify` -> the exit code of `run_report_with`. `classify` alone is unit-tested in
//! `smoke.rs`; this proves a report actually REACHES it. No port of the live server is involved.
#![allow(missing_docs)]

use std::sync::Arc;

use base64::Engine as _;
use futures_util::SinkExt as _;
use pa_app::cli::SmokeArgs;
use pa_app::smoke;
use sha1::Digest as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use yawc::frame::{Frame as WsFrame, OpCode};

/// The server-to-client frames of the recorded `join-uponu` session (JOIN_ROOM first).
fn recorded_frames() -> Vec<Vec<u8>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/wire/join-uponu/frames.jsonl");
    let text = std::fs::read_to_string(path).expect("the recorded join transcript");
    text.lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|v| v["dir"] == "s2c")
        .map(|v| {
            base64::engine::general_purpose::STANDARD
                .decode(v["b64"].as_str().unwrap())
                .unwrap()
        })
        .collect()
}

async fn read_head<S: tokio::io::AsyncRead + Unpin>(s: &mut S) -> Option<String> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).await.ok()? == 0 || head.len() > 64 * 1024 {
            return None;
        }
        head.push(b[0]);
    }
    Some(String::from_utf8_lossy(&head).into_owned())
}

/// One port that answers `/matchmake/...` with a seat on itself and upgrades everything else.
async fn serve(corrupt: Option<Vec<u8>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let frames = Arc::new(recorded_frames());
    tokio::spawn(async move {
        loop {
            let Ok((mut tcp, _)) = listener.accept().await else {
                return;
            };
            let (frames, corrupt) = (frames.clone(), corrupt.clone());
            tokio::spawn(async move {
                let Some(head) = read_head(&mut tcp).await else {
                    return;
                };
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                let key = head.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("sec-websocket-key")
                        .then(|| v.trim().to_owned())
                });
                let Some(key) = key else {
                    let body = if path.starts_with("/matchmake/") {
                        format!(
                            "{{\"name\":\"world\",\"sessionId\":\"SESS\",\"roomId\":\"ROOM\",\"processId\":\"PROC\",\"publicAddress\":\"127.0.0.1:{port}\"}}"
                        )
                    } else {
                        "{\"ok\":true}".to_owned()
                    };
                    let _ = tcp
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .await;
                    return;
                };
                let mut sha = sha1::Sha1::new();
                sha.update(key.as_bytes());
                sha.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
                let accept = base64::engine::general_purpose::STANDARD.encode(sha.finalize());
                let _ = tcp
                    .write_all(
                        format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n")
                            .as_bytes(),
                    )
                    .await;
                let mut ws = yawc::WebSocket::from_stream(
                    tcp,
                    yawc::Role::Server,
                    yawc::Options::default().with_max_payload_read(64 << 20),
                )
                .unwrap();
                ws.send(WsFrame::binary(frames[0].clone())).await.unwrap();
                let mut acked = false;
                while let Ok(f) = ws.next_frame().await {
                    match f.opcode() {
                        OpCode::Binary if !acked => {
                            acked = true;
                            // The recorded state, then the garbage.
                            for fr in frames.iter().skip(1).take(3) {
                                ws.send(WsFrame::binary(fr.clone())).await.unwrap();
                            }
                            if let Some(c) = &corrupt {
                                ws.send(WsFrame::binary(c.clone())).await.unwrap();
                            }
                        }
                        OpCode::Close => return,
                        _ => {}
                    }
                }
            });
        }
    });
    port
}

fn run(corrupt: Option<Vec<u8>>) -> smoke::SmokeReport {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let port = rt.block_on(serve(corrupt));
    let args = SmokeArgs {
        server: format!("http://127.0.0.1:{port}"),
        zone: "uponu".into(),
        seconds: 5,
        png: std::env::temp_dir().join("pa-app-corrupt-patch.png"),
        size: (320, 240),
    };
    smoke::run_report_with(&args, "TOKEN123", false)
}

#[test]
fn a_corrupt_state_patch_exits_2_through_the_whole_path() {
    // ROOM_STATE_PATCH (15) followed by bytes no schema decoder accepts.
    let mut garbage = vec![15u8];
    garbage.extend(std::iter::repeat_n(0xFF, 64));
    let rep = run(Some(garbage));
    assert_eq!(
        rep.code,
        pa_app::exit::DECODE,
        "a garbage patch after a good join: {:?}",
        rep.notes
    );
}

#[test]
fn the_same_script_without_the_garbage_is_not_a_decode_failure() {
    // The control: the same transcript with nothing corrupt in it. It still cannot complete
    // loading against a scripted room (no art is served), so the code is the loading one; what is
    // asserted is that exit 2 is specific to the corrupt patch and not to the script.
    let rep = run(None);
    assert_ne!(rep.code, pa_app::exit::DECODE, "{:?}", rep.notes);
}
