//! WIRE-08, WIRE-09, WIRE-41, WIRE-47, WIRE-50: server messages decode tolerantly and typed.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_wire::{ChatLine, Frame, MsgType, MsgValue, ServerMsg, Tile};

fn s(x: &str) -> MsgValue {
    MsgValue::from(x)
}

fn map(pairs: Vec<(&str, MsgValue)>) -> MsgValue {
    MsgValue::Map(pairs.into_iter().map(|(k, v)| (s(k), v)).collect())
}

fn m(sub: &str, mut rest: Vec<(&str, MsgValue)>) -> Result<ServerMsg, pa_wire::DecodeReport> {
    rest.insert(0, ("type", s(sub)));
    ServerMsg::decode(&MsgType::Str("m".into()), Some(&map(rest)))
}

fn undefined() -> MsgValue {
    MsgValue::Ext(0, vec![0])
}

#[test]
fn wire_47_unknown_subtypes_unknown_fields_and_the_undefined_marker_are_not_errors() {
    assert!(
        matches!(m("someFutureSubtype", vec![]).unwrap(), ServerMsg::Unknown { ty } if ty == "someFutureSubtype")
    );
    assert!(matches!(
        m("playerSpawned", vec![("playerId", MsgValue::from(3))]).unwrap(),
        ServerMsg::Unknown { .. }
    ));
    // an unknown `actionReady` kind is still an ActionReady: ignoring the kind is the consumer's call
    match m(
        "actionReady",
        vec![
            ("kind", s("spawnPoint")),
            ("col", MsgValue::from(3)),
            ("row", MsgValue::from(4)),
            ("url", undefined()),
            ("extra", MsgValue::from(1)),
        ],
    )
    .unwrap()
    {
        ServerMsg::ActionReady { kind, at, url } => {
            assert_eq!(kind, "spawnPoint");
            assert_eq!(at, Tile { col: 3, row: 4 });
            assert_eq!(url, None, "undefined is absent");
        }
        other => panic!("{other:?}"),
    }
    // bare types the build does not know, and a numeric type
    assert!(
        matches!(ServerMsg::decode(&MsgType::Str("whatever".into()), None).unwrap(), ServerMsg::Unknown { ty } if ty == "whatever")
    );
    assert!(
        matches!(ServerMsg::decode(&MsgType::Num(7), None).unwrap(), ServerMsg::Unknown { ty } if ty == "7")
    );
}

#[test]
fn a_message_that_cannot_mean_anything_is_a_report() {
    assert_eq!(m("system", vec![]).unwrap_err().what, "message:system");
    assert_eq!(
        m("zoneTransition", vec![("zone", MsgValue::from(3))])
            .unwrap_err()
            .what,
        "message:zoneTransition"
    );
    assert!(ServerMsg::decode(&MsgType::Str("m".into()), None).is_err());
    assert!(ServerMsg::decode(&MsgType::Str("m".into()), Some(&MsgValue::from(3))).is_err());
    assert!(
        ServerMsg::decode(
            &MsgType::Str("m".into()),
            Some(&map(vec![("text", s("x"))]))
        )
        .is_err(),
        "no type"
    );
    assert!(ServerMsg::decode(&MsgType::Str("arcadeSaveData".into()), Some(&map(vec![]))).is_err());
}

#[test]
fn wire_50_a_chat_line_with_a_float64_timestamp_and_a_null_id() {
    let line = |at: MsgValue, id: MsgValue| {
        m(
            "chat",
            vec![
                ("from", s("bob")),
                ("text", s("yo")),
                ("id", id),
                ("at", at),
            ],
        )
        .unwrap()
    };
    assert_eq!(
        line(MsgValue::F64(1_732_700_000_000.0), MsgValue::Nil),
        ServerMsg::Chat(ChatLine {
            from: "bob".into(),
            text: "yo".into(),
            id: None,
            at: 1_732_700_000_000.0,
            ambient: false
        })
    );
    // the same instant in every other numeric encoding the msgpack grammar has
    for at in [
        MsgValue::from(1_732_700_000_000i64),
        MsgValue::from(1_732_700_000_000u64),
        MsgValue::F32(1.0),
    ] {
        let ServerMsg::Chat(c) = line(at.clone(), MsgValue::from(3)) else {
            panic!()
        };
        assert!(c.at > 0.0, "{at:?}");
        assert_eq!(c.id, Some(3));
    }
}

#[test]
fn wire_11_viewer_identity_distinguishes_a_missing_protocol() {
    let id = |extra: Vec<(&str, MsgValue)>| match m("viewerIdentity", extra).unwrap() {
        ServerMsg::ViewerIdentity(v) => v,
        other => panic!("{other:?}"),
    };
    let v = id(vec![
        ("userId", s("u")),
        ("username", s("U")),
        ("isAdmin", MsgValue::Boolean(true)),
        ("playerId", MsgValue::from(2_000_002)),
        ("protocol", MsgValue::from(31)),
        ("version", s("v1.2")),
        ("characterSkin", MsgValue::Nil),
        ("playerSkin", s("pa:u")),
    ]);
    assert!(v.is_admin && v.protocol_known && v.protocol == 31 && v.player_id == 2_000_002);
    assert_eq!(v.character_skin, None);
    assert_eq!(v.player_skin.as_deref(), Some("pa:u"));
    assert!(
        !id(vec![]).protocol_known,
        "no protocol: the version gate does nothing"
    );
    assert!(
        !id(vec![("protocol", s("31"))]).protocol_known,
        "not a number"
    );
    assert!(id(vec![("protocol", MsgValue::from(30))]).protocol_known);
    assert!(
        id(vec![("protocol", MsgValue::F64(32.0))]).protocol == 32,
        "a float64 integer"
    );
}

#[test]
fn settings_fall_back_field_by_field() {
    let ServerMsg::SettingsLoaded(v) = m(
        "settingsLoaded",
        vec![
            ("soundEnabled", MsgValue::Boolean(false)),
            ("alertVolume", s("loud")),
            ("warpStyle", s("beam")),
        ],
    )
    .unwrap() else {
        panic!()
    };
    assert!(!v.sound_enabled);
    assert_eq!(v.alert_volume, 1.0, "a non-number falls back");
    assert_eq!(v.warp_style, "beam");
    assert!(
        v.camera_follow && !v.iframe_overlay && v.kart_spec == "balanced" && v.helmet.is_empty()
    );
}

#[test]
fn zone_list_with_undefined_members_decodes_from_the_recorded_bytes() {
    let p = load_json(&fixtures_dir().join("wire-codec/payloads.json"));
    let row = p["serverToClient"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "zoneList entry with undefined members")
        .unwrap();
    let mut raw = vec![0x0D, 0xA1, b'm'];
    raw.extend(b64(row["bytesB64"].as_str().unwrap()));
    let Frame::RoomData { ty, payload } = Frame::parse(&raw).unwrap() else {
        panic!()
    };
    let ServerMsg::ZoneList { zones, current } = ServerMsg::decode(&ty, payload.as_ref()).unwrap()
    else {
        panic!()
    };
    assert_eq!(current, "uponu");
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].id, "uponu");
    assert_eq!(zones[0].cols, None);
    assert_eq!(zones[0].owner_id, None);
}

#[test]
fn arcade_messages_and_bin() {
    let got = ServerMsg::decode(
        &MsgType::Str("arcadeSaveData".into()),
        Some(&map(vec![
            ("game", s("doom")),
            ("data", MsgValue::Binary(vec![1, 2, 3])),
        ])),
    )
    .unwrap();
    assert_eq!(
        got,
        ServerMsg::ArcadeSaveData {
            game: "doom".into(),
            data: Some(vec![1, 2, 3])
        }
    );
    let none = ServerMsg::decode(
        &MsgType::Str("arcadeSaveData".into()),
        Some(&map(vec![("game", s("doom")), ("data", MsgValue::Nil)])),
    )
    .unwrap();
    assert_eq!(
        none,
        ServerMsg::ArcadeSaveData {
            game: "doom".into(),
            data: None
        }
    );
    assert!(
        matches!(ServerMsg::decode(&MsgType::Str("arcadeLobby".into()), Some(&map(vec![("cabinet", s("1,2")), ("closed", MsgValue::Boolean(true))]))).unwrap(), ServerMsg::ArcadeLobby(v) if v["closed"] == true)
    );
    assert!(matches!(
        ServerMsg::decode(
            &MsgType::Str("arcadeLaunch".into()),
            Some(&map(vec![("alias", s("ar-1"))]))
        )
        .unwrap(),
        ServerMsg::ArcadeLaunch(_)
    ));
}

#[test]
fn json_payloads_keep_the_whole_message_and_drop_undefined_members() {
    let ServerMsg::LayoutLoaded(v) = m(
        "layoutLoaded",
        vec![
            (
                "layout",
                map(vec![
                    ("version", MsgValue::from(3)),
                    ("cols", MsgValue::F64(56.0)),
                ]),
            ),
            ("force", MsgValue::Boolean(true)),
            ("gone", undefined()),
        ],
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(v["layout"]["version"], 3);
    assert_eq!(
        v["layout"]["cols"].as_i64(),
        Some(56),
        "a float64 integer is an integer in JSON"
    );
    assert!(v.get("gone").is_none());
    assert_eq!(v["type"], "layoutLoaded");
    let ServerMsg::PortalOptions(z) = m(
        "portalOptions",
        vec![(
            "zones",
            MsgValue::Array(vec![
                map(vec![("id", s("a")), ("label", s("A"))]),
                map(vec![("label", s("no id"))]),
            ]),
        )],
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(z, [("a".to_owned(), "A".to_owned())]);
    let ServerMsg::ChatHistory(h) = m(
        "chatHistory",
        vec![(
            "messages",
            MsgValue::Array(vec![
                map(vec![
                    ("from", s("a")),
                    ("text", s("t")),
                    ("at", MsgValue::F64(1.5e12)),
                    ("ambient", MsgValue::Boolean(true)),
                ]),
                MsgValue::from(1),
            ]),
        )],
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(h.len(), 1);
    assert!(h[0].ambient);
}

#[test]
fn wire_08_every_one_of_the_34_subtypes_has_a_typed_variant() {
    let text = std::fs::read_to_string(fixtures_dir().join("../docs/spec/wire.md")).unwrap();
    let from = text.find("### 3.11 Server").unwrap();
    let to = text.find("### 3.12").unwrap();
    let names: Vec<String> = text[from..to]
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('|').collect();
            c.get(1)?.trim().parse::<u32>().ok()?;
            Some(c.get(2)?.trim().trim_matches('`').to_owned())
        })
        .collect();
    assert_eq!(names.len(), 34);
    let one = || MsgValue::from(1);
    for name in &names {
        // the smallest payload that carries what each message cannot do without
        let msg = m(
            name,
            vec![
                ("id", s("x")),
                ("text", s("x")),
                ("token", s("x")),
                ("zone", s("x")),
                ("zoneId", s("x")),
                ("kind", s("x")),
                ("ticket", s("x")),
                ("col", one()),
                ("row", one()),
            ],
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(
            !matches!(msg, ServerMsg::Unknown { .. }),
            "{name} decodes to Unknown"
        );
    }
}

/// The first thing cargo-fuzz found (frame target, 2026-11-27): 3.4 KB of maps keyed by maps made
/// `to_json` write 1.9 GB, because each level stringified its key and escaped the escapes.
#[test]
fn fuzz_regression_nested_container_keys_stay_small() {
    let bytes =
        std::fs::read(local_fixtures().join("fuzz-regressions/frame-oom-nested-map-keys.bin"))
            .unwrap();
    let started = std::time::Instant::now();
    if let Ok(Frame::RoomData { ty, payload }) = Frame::parse(&bytes) {
        let _ = ServerMsg::decode(&ty, payload.as_ref());
        if let Some(p) = payload {
            let j = pa_wire::to_json(&p);
            assert!(
                j.to_string().len() < 100_000,
                "{} bytes of JSON",
                j.to_string().len()
            );
        }
    }
    assert!(started.elapsed().as_secs() < 2);
}
