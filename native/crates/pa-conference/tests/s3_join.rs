#![allow(clippy::print_stderr, clippy::field_reassign_with_default)]
//! Gate S3 (ARCHITECTURE.md 12) and the live half of conference.md 8.2: two native clients join a
//! local `livekit-server --dev` with tokens minted by an isolated world server, over pa-net's
//! transports and the pre-fetched libwebrtc, with a null audio engine and synthetic video.
//!
//! Run through `tools/s3.sh`, which starts both servers and writes the tokens. Without
//! `PA_S3_TOKENS` the test panics saying so, and it is `#[ignore]`d, so a plain `cargo test` reports
//! it as ignored rather than as a pass that did nothing.
//!
//! What it asserts, each against the SFU or the other client, not against itself:
//! publish parameters (CONFERENCE-130) read from the SFU's track info AND the sender's statistics,
//! media arriving (camera frames at the peer, the speaking flag from a tone, a screen share as its
//! own tile), chat/reaction/mute through the data channel with `destinationIdentities`, the
//! reaction gap, malformed packets ignored, a failed connect, teardown.

mod common;

use std::time::Duration;

use common::*;
use pa_audio::{AudioEngine, EngineConfig};
use pa_conference::{Call, CallEvent, CallOptions, DataPacket, ScreenSource, TokenReply};

use serde_json::Value;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "live: needs the servers of tools/s3.sh (PA_S3_TOKENS)"]
async fn gate_s3_two_native_clients_in_one_room() {
    let Ok(path) = std::env::var("PA_S3_TOKENS") else {
        panic!(
            "s3_join: PA_S3_TOKENS is not set; this live test is ignored by default, run it with tools/s3.sh"
        );
    };
    let sfu = std::env::var("PA_S3_LIVEKIT").expect("PA_S3_LIVEKIT");
    let tokens: Vec<Value> =
        serde_json::from_slice(&std::fs::read(&path).expect("tokens file")).expect("tokens json");
    assert!(
        tokens.iter().all(|t| t["token"].is_string()),
        "the world server minted tokens: {tokens:?}"
    );
    pa_net::livekit_transports(pa_net::tls::tofu_client_config_for(
        &pa_net::tls::TrustHandle::default(),
    ));
    let room = tokens[0]["room"].as_str().expect("room").to_owned();

    // ---- A joins: signalling, then microphone and camera ------------------------------------
    let a = start(&tokens[0], true, |_| {});
    assert!(
        a.log
            .wait(0, 30, |e| matches!(e, CallEvent::Connected))
            .await
            .is_some(),
        "A connected"
    );
    assert!(
        a.log
            .wait(0, 30, state_is(|s| s.connected && s.mic_on && s.cam_on))
            .await
            .is_some(),
        "A publishes mic and camera: {:?}",
        a.log
            .snapshot()
            .iter()
            .filter(|e| matches!(e, CallEvent::State(_) | CallEvent::Notice(_)))
            .collect::<Vec<_>>()
    );

    // ---- B joins: both see both, with the right names ---------------------------------------
    let b = start(&tokens[1], true, |_| {});
    assert!(
        b.log
            .wait(0, 30, state_is(|s| s.connected && s.mic_on && s.cam_on))
            .await
            .is_some(),
        "B publishes"
    );
    let seen = |log: &EventLog, other: &str| {
        participants(log)
            .iter()
            .any(|p| !p.is_local && p.identity == other)
    };
    assert!(
        eventually(20, || seen(&a.log, &b.identity).then_some(()))
            .await
            .is_some(),
        "A sees B"
    );
    assert!(
        eventually(20, || seen(&b.log, &a.identity).then_some(()))
            .await
            .is_some(),
        "B sees A"
    );
    let pa = participants(&b.log);
    assert!(
        pa[0].is_local && pa[0].name == "You",
        "the local row is first and called You"
    );
    let remote_a = pa
        .iter()
        .find(|p| p.identity == a.identity)
        .expect("A in B's list");
    assert_eq!(remote_a.name, a.name, "remote rows carry the LiveKit name");

    // ---- SFU view of A's publication (conference.md 8.2) ------------------------------------
    let info = twirp(
        &sfu,
        "ListParticipants",
        &room,
        serde_json::json!({"room": room}),
    )
    .await;
    let parts = info["participants"].as_array().expect("participants");
    assert_eq!(parts.len(), 2, "two participants on the SFU: {info}");
    let pa_sfu = parts
        .iter()
        .find(|p| p["identity"] == a.identity.as_str())
        .expect("A on the SFU");
    println!(
        "SFU track info of A:\n{}",
        serde_json::to_string_pretty(&pa_sfu["tracks"]).unwrap()
    );
    let tracks = pa_sfu["tracks"].as_array().expect("tracks");
    let mic = tracks
        .iter()
        .find(|t| t["source"] == "MICROPHONE")
        .expect("a microphone track");
    assert_eq!(mic["type"], "AUDIO");
    assert!(
        !mic["disable_dtx"].as_bool().unwrap_or(false),
        "DTX on (the SFU reports it disabled otherwise)"
    );
    assert!(!mic["disable_red"].as_bool().unwrap_or(false), "RED on");
    let cam = tracks
        .iter()
        .find(|t| t["source"] == "CAMERA")
        .expect("a camera track");
    assert_eq!(cam["type"], "VIDEO");
    assert_eq!(cam["simulcast"], true, "simulcast on");
    let layers: Vec<(u64, u64, u64)> = cam["layers"]
        .as_array()
        .expect("layers")
        .iter()
        .map(|l| {
            (
                l["width"].as_u64().unwrap(),
                l["height"].as_u64().unwrap(),
                l["bitrate"].as_u64().unwrap(),
            )
        })
        .collect();
    let mut sorted = layers.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        vec![
            (320, 180, 160_000),
            (640, 360, 450_000),
            (1280, 720, 1_700_000)
        ],
        "h180 / h360 / h720 with livekit-client's bitrates"
    );
    let mime = cam["mime_type"].as_str().unwrap_or_default().to_lowercase();
    assert!(mime.contains("vp8"), "VP8: {mime}");

    // ---- sender-side statistics: fps, codec parameters, dynacast ----------------------------
    // Let B ask for the full size so the high layer runs, then read what A really sends.
    let b_view_of_a = b.call.video(Some(&a.identity));
    b_view_of_a.set_wanted(1280, 720);
    let frame = eventually(30, || b_view_of_a.latest().filter(|f| f.width > 0)).await;
    let frame = frame.expect("B receives A's camera frames");
    println!("B got a camera frame of {}x{}", frame.width, frame.height);
    assert_eq!(
        frame.pixels.len(),
        frame.width as usize * frame.height as usize * 4
    );
    assert!(
        frame.pixels.iter().skip(3).step_by(4).all(|&x| x == 255),
        "opaque"
    );
    // The test pattern has a white bar on the far left and a blue one on the far right.
    let px = |f: &pa_conference::RgbaFrame, x: u32, y: u32| {
        let i = ((y * f.width + x) * 4) as usize;
        [f.pixels[i], f.pixels[i + 1], f.pixels[i + 2]]
    };
    let (l, r) = (px(&frame, 4, 20), px(&frame, frame.width - 5, 20));
    assert!(
        l.iter().all(|&c| c > 180),
        "the left bar is white-ish: {l:?}"
    );
    assert!(r[2] > 150 && r[0] < 100, "the right bar is blue: {r:?}");

    let report = a.call.publish_report().await;
    println!("sender-side report of A: {report:#?}");
    let cam_info = report
        .iter()
        .find(|p| p.source == "camera")
        .expect("camera in the report");
    let mic_info = report
        .iter()
        .find(|p| p.source == "microphone")
        .expect("microphone in the report");
    assert!(
        cam_info.mime_type.to_lowercase().contains("vp8"),
        "{}",
        cam_info.mime_type
    );
    assert_eq!(cam_info.layers.len(), 3, "three simulcast layers sent");
    assert!(
        mic_info.mime_type.to_lowercase().contains("opus")
            || mic_info.mime_type.to_lowercase().contains("red")
    );
    assert!(
        mic_info.fmtp.contains("usedtx=1"),
        "Opus DTX is negotiated: {:?}",
        mic_info.fmtp
    );
    let active: Vec<&str> = cam_info
        .layers
        .iter()
        .filter(|l| l.active)
        .map(|l| l.rid.as_str())
        .collect();
    assert!(
        active.contains(&"f"),
        "dynacast: the layer B subscribed to is on: {:?}",
        cam_info.layers
    );

    // ---- audio: a tone into A's capture makes A the active speaker at B ---------------------
    let feeder = {
        let audio = a.audio.clone();
        tokio::spawn(async move {
            let mut at = 0usize;
            loop {
                let chunk = speechy_tone(480, at);
                at += 480;
                let mut left = &chunk[..];
                while !left.is_empty() {
                    let n = audio.inject_capture(left);
                    left = &left[n..];
                    if n == 0 {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }
                tokio::time::sleep(Duration::from_millis(9)).await;
            }
        })
    };
    let speaking = eventually(30, || {
        participants(&b.log)
            .iter()
            .any(|p| p.identity == a.identity && p.speaking)
            .then_some(())
    })
    .await;
    assert!(
        speaking.is_some(),
        "B hears A speak (ActiveSpeakersChanged)"
    );
    assert!(
        b.audio.mixer().voices() >= 1,
        "A's audio plays through B's mixer"
    );
    let levels: Vec<f32> = a
        .log
        .snapshot()
        .iter()
        .filter_map(|e| {
            if let CallEvent::MicLevel(l) = e {
                Some(*l)
            } else {
                None
            }
        })
        .collect();
    assert!(
        levels.iter().any(|&l| l > 0.3),
        "A's own meter moved: {:?}",
        &levels[levels.len().saturating_sub(5)..]
    );
    feeder.abort();

    // ---- data channel -------------------------------------------------------------------------
    let from = b.log.len();
    a.call.send_chat("hello from A \u{1f600}");
    let i = b
        .log
        .wait(from, 15, |e| {
            matches!(
                e,
                CallEvent::Data {
                    packet: DataPacket::Chat { .. },
                    local: false,
                    ..
                }
            )
        })
        .await
        .expect("B gets the chat");
    match &b.log.snapshot()[i] {
        CallEvent::Data {
            from,
            packet: DataPacket::Chat { text, at },
            ..
        } => {
            assert_eq!(text, "hello from A \u{1f600}");
            assert_eq!(from, &a.name, "the label is the LiveKit name");
            assert!(
                at.is_some_and(|t| t > 1.6e12),
                "at is the sender's epoch ms: {at:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(
        a.log.snapshot().iter().any(|e| matches!(e, CallEvent::Data { from, local: true, packet: DataPacket::Chat { .. }, .. } if from == "You")),
        "A echoes its own line as You"
    );

    let from = b.log.len();
    a.call.send_reaction("party");
    a.call.send_reaction("heart"); // inside 900 ms: dropped on the way out
    assert!(b.log.wait(from, 15, |e| matches!(e, CallEvent::Data { packet: DataPacket::Reaction { r }, .. } if r == "party")).await.is_some());
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        !b.log.snapshot()[from..].iter().any(|e| matches!(e, CallEvent::Data { packet: DataPacket::Reaction { r }, .. } if r == "heart")),
        "the second reaction inside the gap never left A"
    );
    a.call.send_reaction("boo"); // not one of the five
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!b.log.snapshot()[from..].iter().any(
        |e| matches!(e, CallEvent::Data { packet: DataPacket::Reaction { r }, .. } if r == "boo")
    ));

    // A raw participant of the test's own writes what a real client never would.
    let raw_tok = join_token("raw", "Raw", &room, 600);
    let mut ro = livekit::RoomOptions::default();
    ro.auto_subscribe = false;
    let (raw, _rev) = livekit::Room::connect(tokens[0]["url"].as_str().unwrap(), &raw_tok, ro)
        .await
        .expect("raw joins");
    assert!(
        eventually(20, || participants(&b.log)
            .iter()
            .any(|p| p.identity == "raw")
            .then_some(()))
        .await
        .is_some(),
        "B knows the raw participant (a packet from an unknown sender is labelled ?)"
    );
    let from = b.log.len();
    for junk in [
        &b"\xff\xfe not json"[..],
        br#"{"t":"chat"}"#,
        br#"{"t":"chat","text":5}"#,
        br#"{"t":"wave"}"#,
        br#"[1,2]"#,
        br#"{"t":"react","r":"boo"}"#,
        br#"{"t":"mute"}"#,
    ] {
        raw.local_participant()
            .publish_data(livekit::DataPacket {
                payload: junk.to_vec(),
                reliable: true,
                ..Default::default()
            })
            .await
            .expect("raw publish");
    }
    // ... followed by one good one, which proves the junk was delivered and dropped.
    raw.local_participant()
        .publish_data(livekit::DataPacket {
            payload: DataPacket::Chat {
                text: "after the junk".into(),
                at: Some(1.7e12),
            }
            .encode(),
            reliable: true,
            ..Default::default()
        })
        .await
        .expect("raw publish");
    let i = b.log.wait(from, 15, |e| matches!(e, CallEvent::Data { packet: DataPacket::Chat { text, .. }, .. } if text == "after the junk")).await.expect("the good packet arrives");
    let between: Vec<_> = b.log.snapshot()[from..=i]
        .iter()
        .filter(|e| matches!(e, CallEvent::Data { .. }))
        .cloned()
        .collect();
    assert_eq!(
        between.len(),
        1,
        "malformed packets produced no event: {between:?}"
    );
    // The sender label with no name is the identity ("Raw" here has a name; a nameless packet is `?`).
    assert!(
        matches!(&between[0], CallEvent::Data { from, .. } if from == "Raw"),
        "{:?}",
        between[0]
    );

    // mute request: only the target hears it, and it complies.
    let from_a = a.log.len();
    let from_b = b.log.len();
    a.call.request_mute(&b.identity);
    assert!(
        a.log
            .wait(
                from_a,
                5,
                |e| matches!(e, CallEvent::Notice(t) if t == &format!("Asked {} to mute.", b.name))
            )
            .await
            .is_some(),
        "A is told"
    );
    assert!(
        b.log
            .wait(from_b, 15, state_is(|s| !s.mic_on))
            .await
            .is_some(),
        "B's mic goes off"
    );
    assert!(
        b.log.wait(from_b, 5, |e| matches!(e, CallEvent::Notice(t) if t == &format!("{} muted you. Press 🎙 Mic to unmute.", a.name))).await.is_some(),
        "B is told who"
    );
    assert!(
        eventually(15, || participants(&a.log)
            .iter()
            .any(|p| p.identity == b.identity && p.mic_muted)
            .then_some(()))
        .await
        .is_some(),
        "A sees B's mic badge"
    );
    // The third client was not the destination: no notice there (it has no call object at all),
    // and A itself is not muted.
    assert!(
        a.log
            .snapshot()
            .iter()
            .filter_map(|e| if let CallEvent::State(s) = e {
                Some(s)
            } else {
                None
            })
            .next_back()
            .unwrap()
            .mic_on
    );
    // B unmutes by its own button: same publication, no republish.
    let sid_before = b
        .call
        .publish_report()
        .await
        .iter()
        .find(|p| p.source == "microphone")
        .map(|p| p.muted);
    assert_eq!(sid_before, Some(true));
    b.call.set_mic(true);
    assert!(
        b.log
            .wait(from_b, 15, state_is(|s| s.mic_on))
            .await
            .is_some(),
        "B unmutes"
    );
    assert_eq!(
        b.call
            .publish_report()
            .await
            .iter()
            .find(|p| p.source == "microphone")
            .map(|p| p.muted),
        Some(false)
    );
    raw.close().await.ok();

    // ---- screen share arrives as its own tile ------------------------------------------------
    let from_b = b.log.len();
    a.call.set_screen(Some(ScreenSource::Picker));
    assert!(
        a.log.wait(0, 30, state_is(|s| s.screen_on)).await.is_some(),
        "A is sharing"
    );
    let tile = eventually(30, || {
        b.log.last(|e| match e {
            CallEvent::Tiles(t) => t
                .iter()
                .find(|t| t.screen && t.identity == a.identity)
                .cloned(),
            _ => None,
        })
    })
    .await
    .expect("B has a screen tile");
    assert!(
        tile.key.starts_with("s:"),
        "keyed by track sid: {}",
        tile.key
    );
    tile.slot.set_wanted(1920, 1080);
    let sf = eventually(30, || tile.slot.latest())
        .await
        .expect("B receives screen frames");
    println!("B got a screen frame of {}x{}", sf.width, sf.height);
    let info = twirp(
        &sfu,
        "ListParticipants",
        &room,
        serde_json::json!({"room": room}),
    )
    .await;
    let tr = info["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["identity"] == a.identity.as_str())
        .unwrap()["tracks"]
        .as_array()
        .unwrap()
        .clone();
    let screen = tr
        .iter()
        .find(|t| t["source"] == "SCREEN_SHARE")
        .expect("a ScreenShare track at the SFU");
    println!(
        "SFU screen track: {}",
        serde_json::to_string_pretty(screen).unwrap()
    );
    assert!(screen["simulcast"] == true);
    let sr = a.call.publish_report().await;
    let scr = sr
        .iter()
        .find(|p| p.source == "screen")
        .expect("screen in report");
    assert_eq!(
        scr.layers.len(),
        2,
        "q + h at the share's two sizes: {:?}",
        scr.layers
    );
    assert!(
        b.log
            .wait(from_b, 5, |e| matches!(e, CallEvent::Screens(1)))
            .await
            .is_some()
    );
    a.call.set_screen(None);
    assert!(
        a.log
            .wait(0, 15, |e| matches!(e, CallEvent::State(s) if !s.screen_on))
            .await
            .is_some()
    );
    assert!(
        b.log
            .wait(from_b, 15, |e| matches!(e, CallEvent::Screens(0)))
            .await
            .is_some(),
        "the tile goes"
    );

    // ---- camera mute is a mute, not an unpublish (CONFERENCE-52) ------------------------------
    a.call.set_camera(false);
    assert!(a.log.wait(0, 15, state_is(|s| !s.cam_on)).await.is_some());
    assert!(
        eventually(15, || participants(&b.log)
            .iter()
            .any(|p| p.identity == a.identity && !p.camera)
            .then_some(()))
        .await
        .is_some(),
        "B sees the camera off"
    );
    let info = twirp(
        &sfu,
        "ListParticipants",
        &room,
        serde_json::json!({"room": room}),
    )
    .await;
    let tr = info["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["identity"] == a.identity.as_str())
        .unwrap()["tracks"]
        .as_array()
        .unwrap()
        .clone();
    let camtrack = tr
        .iter()
        .find(|t| t["source"] == "CAMERA")
        .expect("the camera track is still published");
    assert_eq!(camtrack["muted"], true);
    a.call.set_camera(true);
    assert!(
        a.log
            .wait(0, 15, |e| matches!(e, CallEvent::State(s) if s.cam_on))
            .await
            .is_some()
    );

    // ---- teardown (CONFERENCE-49) -------------------------------------------------------------
    let from_a = a.log.len();
    a.call.leave();
    assert!(
        a.log
            .wait(
                from_a,
                15,
                state_is(|s| !s.connected && !s.cam_on && !s.mic_on && !s.screen_on)
            )
            .await
            .is_some(),
        "flags reset"
    );
    assert!(
        eventually(20, || (!participants(&b.log)
            .iter()
            .any(|p| p.identity == a.identity))
        .then_some(()))
        .await
        .is_some(),
        "B drops A from the list"
    );
    b.call.leave();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "live: needs the servers of tools/s3.sh (PA_S3_TOKENS)"]
async fn gate_s3_a_bad_token_is_a_state_with_an_error_and_nothing_else() {
    let Ok(path) = std::env::var("PA_S3_TOKENS") else {
        panic!(
            "s3_join: PA_S3_TOKENS is not set; this live test is ignored by default, run it with tools/s3.sh"
        );
    };
    let tokens: Vec<Value> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    pa_net::livekit_transports(pa_net::tls::tofu_client_config_for(
        &pa_net::tls::TrustHandle::default(),
    ));
    let mut tok = tokens[0].clone();
    tok["token"] = Value::String("not.a.token".into());
    let c = start_raw(&tok);
    assert!(
        c.log
            .wait(
                0,
                30,
                |e| matches!(e, CallEvent::State(s) if !s.connected && s.error.is_some())
            )
            .await
            .is_some(),
        "the error is reported"
    );
    assert!(
        !c.log
            .snapshot()
            .iter()
            .any(|e| matches!(e, CallEvent::Connected))
    );
    // And a wrong URL.
    let mut tok = tokens[0].clone();
    tok["url"] = Value::String("ws://127.0.0.1:1".into());
    let c = start_raw(&tok);
    assert!(
        c.log
            .wait(
                0,
                40,
                |e| matches!(e, CallEvent::State(s) if s.error.is_some())
            )
            .await
            .is_some()
    );
}

fn start_raw(tok: &Value) -> Client {
    let (audio, _e) = AudioEngine::start(EngineConfig {
        null_devices: true,
        ..Default::default()
    })
    .unwrap();
    let reply = TokenReply {
        url: tok["url"].as_str().unwrap().to_owned(),
        token: tok["token"].as_str().unwrap().to_owned(),
        room: String::new(),
        video: true,
        source: String::new(),
        key: None,
    };
    let (call, ev) = Call::connect(reply, &audio, CallOptions::default()).unwrap();
    Client {
        name: String::new(),
        identity: String::new(),
        call,
        log: EventLog::collect(ev),
        audio,
    }
}
