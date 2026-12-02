//! WIRE-10, WIRE-38, UI-92: every client message serialises byte for byte as msgpackr does, every
//! row of ui.md §3.22 and wire.md §3.10 has a variant with the same payload presence, and a type
//! the server does not register cannot be built.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_wire::{CallSource, ClientMsg as M, REGISTERED_TYPES, RaceSetup, Tile, WorkStatus, unpack};
use serde_json::Value;
use std::collections::BTreeSet;

fn t(col: i32, row: i32) -> Tile {
    Tile { col, row }
}

fn s(x: &str) -> String {
    x.to_owned()
}

/// The Rust twin of `native/oracle/pa-wire/gen-client.mts`, by sample name.
fn samples() -> Vec<(&'static str, M)> {
    vec![
        ("chat", M::Chat { text: s("hi") }),
        (
            "chat unicode",
            M::Chat {
                text: s("ä日😀")
            },
        ),
        (
            "command",
            M::Command {
                name: s("afk"),
                args: s(""),
            },
        ),
        (
            "command args",
            M::Command {
                name: s("kick"),
                args: s("bob now"),
            },
        ),
        ("playerMove", M::PlayerMove(t(3, 4))),
        ("playerMove wide", M::PlayerMove(t(-1, 70000))),
        ("playerWarp", M::PlayerWarp(t(55, 56))),
        ("playerDir 2", M::PlayerDir(Some(2))),
        ("playerDir null", M::PlayerDir(None)),
        ("playerSit", M::PlayerSit(true)),
        ("playerSitAt", M::PlayerSitAt(t(128, 255))),
        ("setPlayerName", M::SetPlayerName(s("Guest"))),
        ("actionApproach", M::ActionApproach(t(9, 10))),
        ("applianceApproach", M::ApplianceApproach(t(11, 12))),
        ("meetingRoomLeave", M::MeetingRoomLeave(t(13, 14))),
        (
            "meetingRoomCreate full",
            M::MeetingRoomCreate {
                at: t(5, 6),
                ttl_days: Some(7),
                password: Some(s("secret-pw")),
            },
        ),
        (
            "meetingRoomCreate minimal",
            M::MeetingRoomCreate {
                at: t(5, 6),
                ttl_days: None,
                password: None,
            },
        ),
        ("meetingRoomList", M::MeetingRoomList),
        ("meetingRoomDelete", M::MeetingRoomDelete(s("abc-def"))),
        (
            "meetingRoomToken tile",
            M::MeetingRoomToken {
                source: CallSource::Tile,
                at: t(5, 6),
            },
        ),
        (
            "meetingRoomToken furniture",
            M::MeetingRoomToken {
                source: CallSource::Furniture,
                at: t(20, 30),
            },
        ),
        ("requestUserList", M::RequestUserList),
        ("requestZones", M::RequestZones),
        (
            "zoneSetPrivate",
            M::ZoneSetPrivate {
                id: s("uponu"),
                private: true,
            },
        ),
        (
            "zoneSetOwner id",
            M::ZoneSetOwner {
                id: s("uponu"),
                owner_id: Some(s("alice")),
            },
        ),
        (
            "zoneSetOwner null",
            M::ZoneSetOwner {
                id: s("uponu"),
                owner_id: None,
            },
        ),
        ("zoneMembers", M::ZoneMembers(s("raceway"))),
        (
            "zoneAclAdd",
            M::ZoneAclAdd {
                id: s("uponu"),
                user_id: s("bob"),
            },
        ),
        (
            "zoneAclRemove",
            M::ZoneAclRemove {
                id: s("uponu"),
                user_id: s("bob"),
            },
        ),
        (
            "zoneInvite",
            M::ZoneInvite {
                id: s("uponu"),
                user_id: s("carol"),
            },
        ),
        (
            "zoneInviteRespond",
            M::ZoneInviteRespond {
                zone_id: s("uponu"),
                accept: false,
            },
        ),
        (
            "editZone label",
            M::EditZone {
                id: s("uponu"),
                label: Some(s("Uponu HQ")),
                arrive: None,
            },
        ),
        (
            "editZone arrive",
            M::EditZone {
                id: s("uponu"),
                label: None,
                arrive: Some(t(4, 5)),
            },
        ),
        (
            "editZone both",
            M::EditZone {
                id: s("uponu"),
                label: Some(s("x")),
                arrive: Some(t(1, 2)),
            },
        ),
        ("deleteZone", M::DeleteZone(s("old"))),
        (
            "setZonePets list",
            M::SetZonePets {
                id: s("uponu"),
                pets: Some(vec![s("dog_0"), s("cat_1")]),
            },
        ),
        (
            "setZonePets all",
            M::SetZonePets {
                id: s("uponu"),
                pets: None,
            },
        ),
        ("workStatus", M::WorkStatus(WorkStatus::HomeOffice)),
        ("workStatus empty", M::WorkStatus(WorkStatus::None)),
        ("voiceChannel", M::VoiceChannel(s("Lobby"))),
        ("setSoundEnabled", M::SetSoundEnabled(false)),
        ("setAlwaysShowLabels", M::SetAlwaysShowLabels(true)),
        ("setCameraFollow", M::SetCameraFollow(true)),
        ("setIframeOverlay", M::SetIframeOverlay(false)),
        ("setAlertVolume 0.5", M::SetAlertVolume(0.5)),
        ("setAlertVolume 1", M::SetAlertVolume(1.0)),
        ("setAlertVolume 0.3", M::SetAlertVolume(0.3)),
        (
            "setCharacter named",
            M::SetCharacter {
                skin: s("char_3"),
                name: Some(s("bob")),
            },
        ),
        (
            "setCharacter unpin",
            M::SetCharacter {
                skin: s(""),
                name: None,
            },
        ),
        ("setWarpStyle", M::SetWarpStyle(s("phoenix"))),
        ("setHelmet", M::SetHelmet(s("red-stripes"))),
        ("setKartSpec", M::SetKartSpec(s("sprinter"))),
        ("avatarFromTemplate", M::AvatarFromTemplate(s("char_2"))),
        ("avatarToTemplate", M::AvatarToTemplate(s("Ranger"))),
        (
            "deleteAsset",
            M::DeleteAsset {
                asset_type: s("pet"),
                name: s("dog_0"),
            },
        ),
        ("setPassword", M::SetPassword(s("correct horse battery"))),
        ("setUsername", M::SetUsername(s("Alice A."))),
        ("regenerateAgentToken", M::RegenerateAgentToken),
        ("portalGo", M::PortalGo(s("raceway"))),
        ("kartBoard", M::KartBoard),
        ("kartApproach", M::KartApproach(12)),
        (
            "kartInput",
            M::KartInput {
                throttle: 1,
                steer: -1,
            },
        ),
        (
            "kartInput idle",
            M::KartInput {
                throttle: 0,
                steer: 0,
            },
        ),
        ("useKartItem", M::UseKartItem),
        (
            "raceSetup laps",
            M::RaceSetup(RaceSetup {
                laps: Some(5),
                ..Default::default()
            }),
        ),
        (
            "raceSetup full",
            M::RaceSetup(RaceSetup {
                laps: Some(3),
                bots: Some(4),
                countdown_sec: Some(10),
                difficulty: Some(s("hard")),
                gadgets: Some(vec![1, 3]),
            }),
        ),
        (
            "raceSetup no gadgets",
            M::RaceSetup(RaceSetup {
                gadgets: Some(vec![]),
                ..Default::default()
            }),
        ),
        ("raceStart", M::RaceStart),
        ("raceStop", M::RaceStop),
        ("arcadeSaveGet", M::ArcadeSaveGet(s("doom"))),
        (
            "arcadeSavePut",
            M::ArcadeSavePut {
                game: s("doom"),
                data: vec![0, 1, 2, 255],
            },
        ),
        (
            "arcadeSavePut 300",
            M::ArcadeSavePut {
                game: s("doom"),
                data: vec![7; 300],
            },
        ),
        (
            "arcadeSavePut empty",
            M::ArcadeSavePut {
                game: s("doom"),
                data: vec![],
            },
        ),
        ("arcadeSaveReset", M::ArcadeSaveReset(s("doom"))),
        (
            "arcadeLobbyJoin",
            M::ArcadeLobbyJoin {
                game: s("ipx"),
                cabinet: s("12,34"),
            },
        ),
        ("arcadeLobbyLeave", M::ArcadeLobbyLeave(s("12,34"))),
        (
            "arcadeLobbyMode",
            M::ArcadeLobbyMode {
                cabinet: s("12,34"),
                mode: s("coop"),
            },
        ),
        ("arcadeLobbyStart", M::ArcadeLobbyStart(s("12,34"))),
    ]
}

fn fixture() -> Vec<Value> {
    load_json(&local_fixtures().join("client-messages.json"))["rows"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn wire_10_every_message_is_byte_identical_to_msgpackr() {
    let rows = fixture();
    let mine = samples();
    assert_eq!(
        rows.len(),
        mine.len(),
        "the Rust sample table and the generator list the same samples"
    );
    for row in &rows {
        let name = row["name"].as_str().unwrap();
        let (_, msg) = mine
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("no Rust sample {name:?}"));
        assert_eq!(
            msg.type_name(),
            row["type"].as_str().unwrap(),
            "{name}: type"
        );
        assert_eq!(
            msg.payload().is_some(),
            row["hasPayload"].as_bool().unwrap(),
            "{name}: payload presence"
        );
        let want_payload = b64(row["payloadB64"].as_str().unwrap());
        let got_payload = msg.payload().map(|p| pa_wire::pack(&p)).unwrap_or_default();
        assert_eq!(got_payload, want_payload, "{name}: payload bytes");
        assert_eq!(
            msg.encode(),
            b64(row["frameB64"].as_str().unwrap()),
            "{name}: frame bytes"
        );
        // And the server reads it as the intended object: unpack our bytes, compare with what
        // msgpackr's own unpack gave for the same JS object.
        if let Some(p) = msg.payload() {
            let back = pa_wire::to_json(&unpack(&pa_wire::pack(&p)).unwrap());
            let mut want = normalize(&row["unpacked"]);
            // An `undefined` member would be dropped by the server's JSON view too.
            if let Value::Object(_) = &want {
                want = normalize(&want);
            }
            json_eq(&back, &want, 0.0, name).unwrap();
        }
    }
}

#[test]
fn wire_10_the_js_clients_own_record_encoding_means_the_same_object() {
    // The SDK sends msgpackr's record extension; the server unpacks it to the object we send as
    // a plain map. The oracle records both and `unpacked` is what msgpackr's unpack gives for the
    // plain form, so the two forms differ only in bytes. This pins that the plain form begins
    // with the map16 marker and never with the record extension (D4 72).
    for row in fixture() {
        let name = row["name"].as_str().unwrap();
        let f = b64(row["frameB64"].as_str().unwrap());
        let sdk = b64(row["sdkFrameB64"].as_str().unwrap());
        if row["hasPayload"].as_bool().unwrap() {
            let head =
                1 + if row["type"].as_str().unwrap().len() < 32 {
                    1
                } else {
                    2
                } + row["type"].as_str().unwrap().len();
            assert_eq!(f[head], 0xDE, "{name}: a plain map16 follows the type");
            assert_ne!(
                f[head..head + 2],
                [0xD4, 0x72],
                "{name}: no record extension"
            );
        }
        assert_eq!(f[0], 13);
        assert_eq!(sdk[0], 13);
    }
}

#[test]
fn wire_38_the_enum_is_exactly_the_registered_set() {
    let wire_table: BTreeSet<String> = {
        let text = std::fs::read_to_string(fixtures_dir().join("../docs/spec/wire.md")).unwrap();
        let from = text.find("### 3.10 Client").unwrap();
        let to = text.find("#### 3.10.1").unwrap();
        text[from..to]
            .lines()
            .filter_map(|l| {
                let cells: Vec<&str> = l.split('|').collect();
                let first = cells.get(1)?.trim();
                if first.parse::<u32>().is_err() {
                    return None;
                }
                Some(cells.get(2)?.trim().trim_matches('`').to_owned())
            })
            .collect()
    };
    assert_eq!(
        wire_table.len(),
        59,
        "wire.md 3.10 lists 59 registered types"
    );
    let registered: BTreeSet<String> = REGISTERED_TYPES.iter().map(|x| (*x).to_owned()).collect();
    assert_eq!(
        registered, wire_table,
        "REGISTERED_TYPES is the table of wire.md 3.10"
    );
    // Every variant's name is registered, and every registered type has a variant (the sample
    // table builds one of each; `type_name` is an exhaustive match, so a variant added without a
    // name does not compile).
    let built: BTreeSet<String> = samples()
        .iter()
        .map(|(_, m)| m.type_name().to_owned())
        .collect();
    assert_eq!(
        built, registered,
        "one variant per registered type, none outside it"
    );
    // The types that must never be sent have no variant.
    for dead in [
        "saveAvatar",
        "saveAsset",
        "setZoneNpc",
        "meetingRoomJoin",
        "loadLayout",
        "saveLayout",
        "saveLayoutAs",
        "deleteLayout",
        "requestLayouts",
        "createZone",
        "setZoneAdmin",
        "__sound",
    ] {
        assert!(!built.contains(dead), "{dead} must not be constructible");
    }
}

#[test]
fn ui_92_every_row_of_the_outgoing_table_has_a_variant_with_the_same_payload_presence() {
    let text = std::fs::read_to_string(fixtures_dir().join("../docs/spec/ui.md")).unwrap();
    let from = text.find("### 3.22 Every room message").unwrap();
    let to = text[from..].find("\n---").map(|i| from + i).unwrap();
    let mut rows = 0;
    let mut seen = BTreeSet::new();
    let all = samples();
    for line in text[from..to].lines() {
        let cells: Vec<&str> = line.split('|').collect();
        if cells.len() < 4 || !cells[1].contains('`') || cells[1].contains("Type") {
            continue;
        }
        let payload = cells[2].trim();
        let none = payload == "—";
        // "`a` / `b` / `c`" is several types sharing one payload shape.
        for ty in cells[1]
            .split('/')
            .map(|x| x.trim().trim_matches('`'))
            .filter(|x| !x.is_empty())
        {
            let msgs: Vec<&M> = all
                .iter()
                .filter(|(_, m)| m.type_name() == ty)
                .map(|(_, m)| m)
                .collect();
            assert!(
                !msgs.is_empty(),
                "ui.md 3.22 names {ty}, which has no variant"
            );
            for m in &msgs {
                assert_eq!(
                    m.payload().is_none(),
                    none,
                    "{ty}: payload presence ({payload})"
                );
            }
            rows += 1;
            seen.insert(ty.to_owned());
        }
    }
    assert!(rows >= 50, "parsed {rows} types from the table");
    // The types the table leaves to other specs ("owned by other specs") are in 3.10 and tested above.
    for owned in [
        "meetingRoomToken",
        "meetingRoomLeave",
        "arcadeSaveGet",
        "arcadeSavePut",
        "arcadeSaveReset",
    ] {
        assert!(REGISTERED_TYPES.contains(&owned));
    }
    // Every type the table names is registered.
    for ty in &seen {
        assert!(REGISTERED_TYPES.contains(&ty.as_str()), "{ty}");
    }
}

#[test]
fn chat_helper_trims_cuts_and_refuses_empty() {
    assert_eq!(M::chat("  hi  "), Some(M::Chat { text: s("hi") }));
    assert_eq!(M::chat("   "), None);
    let long: String = "a".repeat(250);
    assert_eq!(
        M::chat(&long).map(|m| match m {
            M::Chat { text } => text.len(),
            _ => 0,
        }),
        Some(200)
    );
    // A surrogate pair at the cut is dropped whole.
    let s2 = format!("{}😀", "a".repeat(199));
    assert_eq!(
        M::chat(&s2).map(|m| match m {
            M::Chat { text } => text.chars().count(),
            _ => 0,
        }),
        Some(199)
    );
}
