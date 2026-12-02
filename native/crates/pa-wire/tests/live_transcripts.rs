//! wire.md §8.2: sessions recorded from an isolated MOCK=8 server with the real JS SDK
//! (`fixtures/wire/*/frames.jsonl`, raw bytes plus the SDK's `state.toJSON()` after every state
//! frame) decode here to identical JSON after every frame, every `ROOM_DATA` message decodes
//! into its typed form, and every client frame names a registered type.
//!
//! A longer recording (`native/oracle/pa-wire/record.sh`, 60 s) is replayed by
//! `sixty_second_transcript` when its file exists.
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use common::*;
use pa_wire::{
    Collection, Frame, JOIN_ACK, MsgType, REGISTERED_TYPES, SchemaDecoder, ServerMsg, StateEvent,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Default, Debug)]
struct Tally {
    states: usize,
    patches: usize,
    messages: BTreeMap<String, usize>,
    errors: usize,
    client_frames: BTreeMap<String, usize>,
    unknown_subtypes: BTreeSet<String>,
    events: usize,
}

fn c2s_type(bytes: &[u8]) -> String {
    // [13][string type][payload]: the SDK's records encoding is not plain msgpack, so only the
    // header is read.
    let (len, at) = match bytes[1] {
        b if (0xA1..0xC0).contains(&b) => (usize::from(b & 0x1F), 2),
        0xD9 => (usize::from(bytes[2]), 3),
        other => panic!("client type prefix {other:#x}"),
    };
    String::from_utf8(bytes[at..at + len].to_vec()).unwrap()
}

/// What the events say the collections contain, kept in step with the decoder.
#[derive(Default)]
struct Shadow {
    keys: BTreeSet<(&'static str, String)>,
}

impl Shadow {
    fn apply(&mut self, events: &[StateEvent]) {
        for e in events {
            match e {
                StateEvent::Added(c, k) => {
                    assert!(
                        self.keys.insert((c.wire_name(), k.clone())),
                        "Added twice: {c:?} {k}"
                    );
                }
                StateEvent::Removed(c, k) => {
                    assert!(
                        self.keys.remove(&(c.wire_name(), k.clone())),
                        "Removed unknown: {c:?} {k}"
                    );
                }
                StateEvent::Changed(c, k, _) => {
                    assert!(
                        self.keys.contains(&(c.wire_name(), k.clone())),
                        "Changed before Added: {c:?} {k}"
                    );
                }
                _ => {}
            }
        }
    }

    fn check(&self, dec: &SchemaDecoder) {
        let s = dec.state();
        let mut want = BTreeSet::new();
        for k in s.characters.keys() {
            want.insert((Collection::Characters.wire_name(), k.clone()));
        }
        for k in s.pets.keys() {
            want.insert((Collection::Pets.wire_name(), k.clone()));
        }
        for k in s.karts.keys() {
            want.insert((Collection::Karts.wire_name(), k.clone()));
        }
        for k in s.tv_screens.keys() {
            want.insert((Collection::TvScreens.wire_name(), k.clone()));
        }
        assert_eq!(self.keys, want, "the events add up to the state");
    }
}

fn replay(path: &Path, max_state_frames: Option<usize>) -> Tally {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut tally = Tally::default();
    let mut decoder: Option<SchemaDecoder> = None;
    let mut socket = String::new();
    let mut shadow = Shadow::default();
    for (n, line) in text.lines().enumerate() {
        let f: Value = serde_json::from_str(line).unwrap();
        let sock = f["socket"].to_string();
        if sock != socket {
            socket = sock;
            decoder = None;
            shadow = Shadow::default();
        }
        let bytes = b64(f["b64"].as_str().unwrap());
        let code = f["code"]
            .as_str()
            .map_or_else(|| f["code"].as_u64().unwrap(), |s| s.parse().unwrap());
        let dir = f["dir"].as_str().unwrap();
        let ctx = format!("{} frame {n} ({} {})", path.display(), dir, f["codeName"]);
        if dir == "c2s" {
            match code {
                10 => assert_eq!(bytes, JOIN_ACK, "{ctx}"),
                13 => {
                    let ty = c2s_type(&bytes);
                    assert!(
                        REGISTERED_TYPES.contains(&ty.as_str()),
                        "{ctx}: the JS client sent {ty:?}"
                    );
                    *tally.client_frames.entry(ty).or_default() += 1;
                }
                other => panic!("{ctx}: unexpected client code {other}"),
            }
            continue;
        }
        let frame = Frame::parse(&bytes).unwrap_or_else(|e| panic!("{ctx}: {e}"));
        match frame {
            Frame::JoinRoom {
                reconnection_token,
                serializer,
                handshake,
            } => {
                assert_eq!(
                    reconnection_token,
                    f["decoded"]["reconnectionToken"].as_str().unwrap(),
                    "{ctx}"
                );
                assert_eq!(serializer, f["decoded"]["serializerId"].as_str().unwrap());
                assert_eq!(
                    handshake.len() as u64,
                    f["decoded"]["handshakeLength"].as_u64().unwrap(),
                    "{ctx}"
                );
                decoder = (!handshake.is_empty()).then(|| {
                    SchemaDecoder::from_handshake(handshake)
                        .unwrap_or_else(|e| panic!("{ctx}: {e:?}"))
                });
                shadow = Shadow::default();
            }
            Frame::Error { code, message } => {
                assert_eq!(code, f["decoded"]["code"].as_i64().unwrap(), "{ctx}");
                assert_eq!(message, f["decoded"]["message"].as_str().unwrap(), "{ctx}");
                tally.errors += 1;
            }
            Frame::RoomState(body) | Frame::RoomStatePatch(body) => {
                let full = code == 14;
                let dec = decoder
                    .as_mut()
                    .unwrap_or_else(|| panic!("{ctx}: state before a handshake"));
                let events = if full {
                    dec.apply_full(body)
                } else {
                    dec.apply_patch(body)
                }
                .unwrap_or_else(|e| panic!("{ctx}: {e:?}"));
                tally.events += events.len();
                shadow.apply(&events);
                shadow.check(dec);
                let mut want = normalize(&f["decoded"]);
                normalise_dirs(&mut want);
                json_eq(&dec.state().to_json(), &want, 0.0, "state")
                    .unwrap_or_else(|e| panic!("{ctx}: {e}"));
                if full {
                    tally.states += 1;
                } else {
                    tally.patches += 1;
                }
                if max_state_frames.is_some_and(|m| tally.states + tally.patches >= m) {
                    break;
                }
            }
            Frame::RoomData { ty, payload } => {
                let decoded = &f["decoded"];
                let want_ty = decoded["type"].as_str().unwrap();
                assert_eq!(ty, MsgType::Str(want_ty.to_owned()), "{ctx}");
                assert_eq!(
                    payload.is_some(),
                    decoded["hasPayload"].as_bool().unwrap(),
                    "{ctx}"
                );
                if let Some(p) = &payload {
                    json_eq(
                        &pa_wire::to_json(p),
                        &normalize(&decoded["payload"]),
                        0.0,
                        "payload",
                    )
                    .unwrap_or_else(|e| panic!("{ctx}: {e}"));
                }
                let msg = ServerMsg::decode(&ty, payload.as_ref())
                    .unwrap_or_else(|e| panic!("{ctx}: {e:?}"));
                let label = if want_ty == "m" {
                    decoded["payload"]["type"].as_str().unwrap().to_owned()
                } else {
                    want_ty.to_owned()
                };
                if let ServerMsg::Unknown { ty } = &msg {
                    tally.unknown_subtypes.insert(ty.clone());
                }
                *tally.messages.entry(label).or_default() += 1;
            }
            Frame::Ping | Frame::LeaveRoom | Frame::Unknown(_) | Frame::RoomDataBytes { .. } => {}
        }
    }
    tally
}

fn session(name: &str) -> std::path::PathBuf {
    fixtures_dir().join("wire").join(name).join("frames.jsonl")
}

#[test]
fn wire_06_wire_07_join_uponu_matches_the_sdk_after_every_frame() {
    let t = replay(&session("join-uponu"), None);
    assert_eq!(t.states, 1);
    assert!(t.patches >= 200, "{t:?}");
    // The join messages of wire.md 4.2, all typed.
    for ty in [
        "providerCapabilities",
        "characterSpritesLoaded",
        "petSpritesLoaded",
        "furnitureAssetsLoaded",
        "layoutLoaded",
        "zoneList",
        "chatHistory",
        "onlineUsers",
        "playerAvatar",
        "viewerIdentity",
        "settingsLoaded",
    ] {
        assert!(t.messages.contains_key(ty), "no {ty} in {:?}", t.messages);
    }
    assert!(t.unknown_subtypes.is_empty(), "{:?}", t.unknown_subtypes);
    assert!(t.client_frames.contains_key("playerMove") && t.client_frames.contains_key("chat"));
    assert!(t.events > 0);
}

#[test]
fn wire_37_join_raceway_and_monza_carry_karts_and_the_race_record() {
    for zone in ["join-raceway", "join-monza"] {
        let t = replay(&session(zone), None);
        assert_eq!(t.states, 1, "{zone}");
        assert!(t.patches >= 20, "{zone}: {t:?}");
        assert!(
            t.unknown_subtypes.is_empty(),
            "{zone}: {:?}",
            t.unknown_subtypes
        );
    }
    // Karts really arrived, with a heading, in the raceway recording.
    let text = std::fs::read_to_string(session("join-raceway")).unwrap();
    assert!(
        text.contains("\"heading\""),
        "the raceway recording has karts"
    );
}

#[test]
fn wire_13_error_frames_decode_to_the_recorded_codes() {
    for (name, code, msg) in [
        ("error-no-token", 526, "unauthorized"),
        ("error-bad-token", 526, "unauthorized"),
        ("error-bad-seat", 524, "seat reservation expired."),
    ] {
        let t = replay(&session(name), None);
        assert_eq!(t.errors, 1, "{name}");
        let line = std::fs::read_to_string(session(name)).unwrap();
        let f: Value = serde_json::from_str(line.lines().next().unwrap()).unwrap();
        assert_eq!(f["decoded"]["code"].as_i64(), Some(code));
        assert_eq!(f["decoded"]["message"].as_str(), Some(msg));
    }
}

#[test]
fn wire_16_reconnect_attempt_and_rejoin_replay_cleanly() {
    let t = replay(&session("reconnect-attempt"), None);
    assert!(t.errors >= 1, "the 4003 path carries an ERROR frame: {t:?}");
    let t = replay(&session("rejoin-after-drop"), None);
    assert_eq!(t.states, 1);
    assert!(t.patches > 0);
}

#[test]
fn sixty_second_transcript() {
    let path = std::env::var_os("PA_WIRE_LIVE_FRAMES").map_or_else(
        || fixtures_dir().join("../target/test-data/wire-live/frames.jsonl"),
        Into::into,
    );
    if !path.exists() {
        eprintln!(
            "SKIPPED: {} does not exist; run native/oracle/pa-wire/record.sh",
            path.display()
        );
        return;
    }
    let t = replay(&path, None);
    eprintln!("60 s transcript: {t:?}");
    assert_eq!(t.states, 1);
    assert!(t.patches >= 100);
}
