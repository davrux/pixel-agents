//! Golden fixtures for the small pure modules: constants, commands, text helpers, work time,
//! arcade, race tables, zones. Every fixture was produced by running the TypeScript original
//! (`native/tools/gen-sharedlogic.mts`); nothing here is written by hand.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_shared::{arcade, commands, consts, enums, js, names, race, worktime};
use serde_json::{Value, json};

/// SHAREDLOGIC-01/31/32: every numeric constant of `constants.ts` that the crate defines equals
/// the TS value, by name; the protocol module's values likewise.
#[test]
fn sharedlogic_01_constants_equal_the_ts_by_name() {
    let root = load("sharedlogic/constants.json");
    let c = &root["modules"]["office/constants"];
    let mut checked = 0;
    for (name, value) in consts::NUMERIC_TABLE {
        let want = c
            .get(*name)
            .and_then(Value::as_f64)
            .unwrap_or_else(|| panic!("{name} not in the TS"));
        assert_eq!(*value, want, "{name}");
        checked += 1;
    }
    assert!(checked >= 120, "only {checked} constants compared");
    // Every numeric export of the TS module is defined here (nothing silently missing).
    let table: std::collections::HashSet<&str> =
        consts::NUMERIC_TABLE.iter().map(|(n, _)| *n).collect();
    for (k, v) in c.as_object().unwrap() {
        if v.is_number() {
            assert!(
                table.contains(k.as_str()),
                "constants.ts exports {k}, pa_shared::consts does not"
            );
        }
    }
    assert_eq!(
        c["CANVAS_ERROR_TILE_COLOR"],
        consts::CANVAS_ERROR_TILE_COLOR
    );
    assert_eq!(c["FUEL_COLOR_OK"], consts::FUEL_COLOR_OK);
    assert_eq!(c["FUEL_COLOR_WARN"], consts::FUEL_COLOR_WARN);
    assert_eq!(c["FUEL_COLOR_DANGER"], consts::FUEL_COLOR_DANGER);
    assert_eq!(c["FUEL_COLOR_CRITICAL"], consts::FUEL_COLOR_CRITICAL);
    assert_eq!(
        c["RACE_COUNTDOWN_CHOICES"],
        json!(consts::RACE_COUNTDOWN_CHOICES)
    );

    let p = &root["modules"]["protocol"];
    assert_eq!(p["PROTOCOL_VERSION"], consts::PROTOCOL_VERSION);
    assert_eq!(p["WORLD_ROOM"], consts::WORLD_ROOM);
    assert_eq!(p["DEFAULT_ZONE"], consts::DEFAULT_ZONE);
    assert_eq!(p["MAX_WS_PAYLOAD_BYTES"], consts::MAX_WS_PAYLOAD_BYTES);
    assert_eq!(p["MAX_NAME_LEN"], consts::MAX_NAME_LEN);
    assert_eq!(p["MAX_TEXT_LABEL_LEN"], consts::MAX_TEXT_LABEL_LEN);
    assert_eq!(p["MAX_TEXT_LABELS"], consts::MAX_TEXT_LABELS);
    assert_eq!(p["MAX_PLACED_IMAGES"], consts::MAX_PLACED_IMAGES);
    assert_eq!(
        p["MAX_IMAGE_FOOTPRINT_TILES"],
        consts::MAX_IMAGE_FOOTPRINT_TILES
    );
    assert_eq!(
        p["PLAYER_AVATAR_SKIN_PREFIX"],
        consts::PLAYER_AVATAR_SKIN_PREFIX
    );
    assert_eq!(
        p["TEXT_LABEL_DEFAULT_FONT_SIZE"],
        consts::TEXT_LABEL_DEFAULT_FONT_SIZE
    );
    assert_eq!(
        p["TEXT_LABEL_DEFAULT_FONT_FAMILY"],
        consts::TEXT_LABEL_DEFAULT_FONT_FAMILY
    );
    assert_eq!(c["MAX_CONTEXT_TOKENS"], consts::MAX_CONTEXT_TOKENS);
    let r = &root["modules"]["office/race/raceState"];
    assert_eq!(r["RACE_GREEN_MS"], consts::RACE_GREEN_MS);
    assert_eq!(r["FINAL_LAP_AT"], consts::FINAL_LAP_AT);
    let t = &root["modules"]["office/types"];
    assert_eq!(t["TILE_SIZE"], consts::TILE_SIZE);
    assert_eq!(t["DECAL_DEPTH"], pa_shared::layout::DECAL_DEPTH);
    assert_eq!(t["WALK_OVER_DEPTH"], pa_shared::layout::WALK_OVER_DEPTH);
}

/// SHAREDLOGIC-07, -09: enum tables, appliance matrix, species relation.
#[test]
fn sharedlogic_07_09_enums_appliances_and_species() {
    let root = load("sharedlogic/constants.json");
    let t = &root["modules"]["office/types"];
    let names_of = |o: &Value| -> Vec<String> {
        o.as_object()
            .unwrap()
            .values()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    };
    let have = |all: &[&str]| all.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    // The recorded objects come back key-sorted, so compare as sets; the declaration order of the
    // Rust tables is the TS order (checked by the `pose` fixtures that name poses in that order).
    let same = |want: Vec<String>, got: Vec<&str>| {
        let mut w = want;
        w.sort();
        let mut g = have(&got);
        g.sort();
        assert_eq!(w, g);
    };
    same(
        names_of(&t["CharacterPose"]),
        enums::CharacterPose::ALL
            .iter()
            .map(|p| p.as_str())
            .collect(),
    );
    same(
        names_of(&t["CharacterState"]),
        enums::CharacterState::ALL
            .iter()
            .map(|p| p.as_str())
            .collect(),
    );
    same(
        names_of(&t["PetState"]),
        enums::PetState::ALL.iter().map(|p| p.as_str()).collect(),
    );
    same(
        names_of(&t["PetKind"]),
        enums::PetKind::ALL.iter().map(|p| p.as_str()).collect(),
    );
    assert_eq!(
        t["SURFACE_KINDS"],
        json!(
            enums::SurfaceKind::ALL
                .iter()
                .map(|k| k.as_str())
                .collect::<Vec<_>>()
        )
    );
    assert_eq!(t["Direction"], json!({"DOWN":0,"LEFT":1,"RIGHT":2,"UP":3}));
    assert_eq!(enums::Direction::Left.as_i32(), 1);
    assert_eq!(t["ControllerKind"]["RACER"], 4);
    assert_eq!(
        enums::ControllerKind::from_synced(4),
        enums::ControllerKind::Racer
    );
    for kind in enums::ApplianceKind::ALL {
        let a = &t["APPLIANCES"][kind.as_str()];
        assert_eq!(a["pose"], kind.pose());
        assert_eq!(a["character"], kind.character_may());
        assert_eq!(a["pet"], kind.pet_may());
    }
    let names_vec =
        |list: &[enums::ApplianceKind]| json!(list.iter().map(|k| k.as_str()).collect::<Vec<_>>());
    assert_eq!(
        t["APPLIANCES_FOR"]["character"],
        names_vec(enums::ApplianceKind::FOR_CHARACTER)
    );
    assert_eq!(
        t["APPLIANCES_FOR"]["pet"],
        names_vec(enums::ApplianceKind::FOR_PET)
    );
    // The ring.
    for hunter in enums::PetKind::ALL {
        let want: Vec<&str> = t["CHASES"][hunter.as_str()]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            hunter
                .hunts()
                .iter()
                .map(|k| k.as_str())
                .collect::<Vec<_>>(),
            want
        );
        for quarry in enums::PetKind::ALL {
            assert_eq!(
                hunter.chases(*quarry),
                root["derived"]["chasesMatrix"][hunter.as_str()][quarry.as_str()],
                "{hunter:?} {quarry:?}"
            );
        }
        let flees: Vec<&str> = root["derived"]["fleesFrom"][hunter.as_str()]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            hunter
                .flees_from()
                .iter()
                .map(|k| k.as_str())
                .collect::<Vec<_>>(),
            flees
        );
    }
    let tt = &root["modules"]["timetracking"];
    for st in enums::WorkStatus::ALL {
        assert_eq!(tt["WORK_STATUS_ICON"][st.as_str()], st.icon(), "{st:?}");
        assert_eq!(tt["WORK_STATUS_LABEL"][st.as_str()], st.label(), "{st:?}");
    }
    assert_eq!(
        tt["WORK_STATUSES"].as_array().unwrap().len(),
        enums::WorkStatus::ALL.len()
    );
}

/// SHAREDLOGIC-04: the registry, `findCommand`, `commandsForGroup`, `mayRunCommand`.
#[test]
fn sharedlogic_04_commands() {
    let root = load("sharedlogic/commands.json");
    let reg = cases(&root, "commands");
    assert_eq!(reg.len(), commands::registry().len());
    for (want, got) in reg.iter().zip(commands::registry()) {
        assert_eq!(want["name"], got.name);
        assert_eq!(
            want["group"],
            if got.group == commands::CommandGroup::User {
                "user"
            } else {
                "admin"
            }
        );
        assert_eq!(want["usage"], got.usage);
        assert_eq!(want["summary"], got.summary);
    }
    let mut n = 0;
    for c in cases(&root, "findCommand") {
        let Some(input) = c["input"].as_str() else {
            continue;
        };
        let got = commands::lookup(input).map(|d| d.name);
        assert_eq!(got, c["expect"]["name"].as_str(), "findCommand({input:?})");
        n += 1;
    }
    assert!(n >= 50);
    for c in cases(&root, "commandsForGroup") {
        let is_admin = c["input"].as_bool().unwrap();
        let got: Vec<&str> = commands::commands_for_group(is_admin)
            .iter()
            .map(|d| d.name)
            .collect();
        let want: Vec<&str> = c["expect"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d.as_str().unwrap())
            .collect();
        assert_eq!(got, want, "commandsForGroup({is_admin})");
    }
    for c in cases(&root, "mayRunCommand") {
        let def = commands::lookup(c["input"]["name"].as_str().unwrap()).expect("command");
        assert_eq!(
            commands::may_run(def, c["input"]["isAdmin"].as_bool().unwrap()),
            c["expect"],
            "{}",
            c["input"]
        );
    }
}

/// SHAREDLOGIC-02/03: `cleanName` (including lone surrogates), slugs, conference labels, skins.
#[test]
fn sharedlogic_02_03_text_helpers() {
    let root = load("sharedlogic/text.json");
    let mut with_lone = 0;
    for c in cases(&root, "cleanName") {
        // Either a bare string (default max 32) or {s, max}.
        let (input, max) = match c["input"].get("s") {
            Some(s) => (s, c["input"]["max"].as_u64().map_or(32, |m| m as usize)),
            None => (&c["input"], 32),
        };
        let want = to_units(c["expect"].as_str().unwrap());
        let got = match input.as_str() {
            Some(s) => {
                let u = to_units(s);
                if u.iter().any(|x| (0xD800..=0xDFFF).contains(x))
                    && String::from_utf16(&u).is_err()
                {
                    with_lone += 1;
                }
                names::clean_name_utf16(&u, max)
            }
            // Not a string: the TS gives "".
            None => Vec::new(),
        };
        assert_eq!(got, want, "cleanName({input}, {max})");
    }
    assert!(
        with_lone >= 5,
        "the lone-surrogate cases must run ({with_lone})"
    );
    let opt = |v: &Value| v.as_str().map(str::to_owned);
    for c in cases(&root, "meetingSlug") {
        assert_eq!(
            names::meeting_slug(opt(&c["input"]).as_deref()),
            c["expect"].as_str().unwrap(),
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "conferenceKey") {
        let i = &c["input"];
        let got = names::conference_key(
            opt(&i["name"]).as_deref(),
            i["col"].as_i64().unwrap() as i32,
            i["row"].as_i64().unwrap() as i32,
        );
        assert_eq!(got, c["expect"].as_str().unwrap(), "{i}");
    }
    for c in cases(&root, "conferenceLabel") {
        let i = &c["input"];
        let got = names::conference_label(
            opt(&i["name"]).as_deref(),
            i["col"].as_i64().unwrap() as i32,
            i["row"].as_i64().unwrap() as i32,
        );
        assert_eq!(got, c["expect"].as_str().unwrap(), "{i}");
    }
    for c in cases(&root, "isPlayerAvatarSkin") {
        assert_eq!(
            names::is_player_avatar_skin(c["input"].as_str().unwrap_or("")),
            c["expect"],
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "playerAvatarSkinId") {
        assert_eq!(
            names::player_avatar_skin_id(c["input"].as_str().unwrap()),
            c["expect"].as_str().unwrap()
        );
    }
}

/// SHAREDLOGIC-01/39: the zone id rule and the skin migration, run from their own TS source.
#[test]
fn sharedlogic_01_zone_id_and_skin_migration() {
    let root = load("sharedlogic/zone.json");
    for c in cases(&root, "isZoneId") {
        assert_eq!(
            names::is_zone_id(c["input"].as_str().unwrap_or("")),
            c["expect"],
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "migrateSkin") {
        assert_eq!(
            names::migrate_skin(c["input"].as_str()).as_deref(),
            c["expect"].as_str(),
            "{}",
            c["input"]
        );
    }
    assert_eq!(root["meta"]["defaultZone"], consts::DEFAULT_ZONE);
}

/// SHAREDLOGIC-05, -34, -35: work time, race clock, points, work status.
#[test]
fn sharedlogic_05_34_worktime_raceclock_points() {
    let root = load("sharedlogic/worktime.json");
    for c in cases(&root, "formatWorkedTime") {
        let ms = js::to_number(&c["input"]);
        // `undefined` arrives as an absent value: Number(undefined) is NaN.
        let ms = if c["input"].is_null() && c.get("input").is_none() {
            f64::NAN
        } else {
            ms
        };
        assert_eq!(
            worktime::format_worked_time(ms),
            c["expect"].as_str().unwrap(),
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "raceClock") {
        assert_eq!(
            race::race_clock(js::to_number(&c["input"])),
            c["expect"].as_str().unwrap(),
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "pointsFor") {
        assert_eq!(
            f64::from(race::points_for(js::to_number(&c["input"]))),
            c["expect"].as_f64().unwrap(),
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "isWorkStatus") {
        assert_eq!(
            enums::is_work_status(c["input"].as_str().unwrap_or("\u{0}")),
            c["expect"],
            "{}",
            c["input"]
        );
    }
}

/// SHAREDLOGIC-06: the arcade catalog parser over adversarial lists.
#[test]
fn sharedlogic_06_arcade_catalog() {
    let root = load("sharedlogic/arcade.json");
    let mut n = 0;
    for c in cases(&root, "parseArcadeCatalog") {
        let got: Vec<Value> = arcade::parse_catalog(&c["input"])
            .into_iter()
            .map(|g| {
                let mut o = json!({
                    "id": g.id, "title": g.title, "blurb": g.blurb, "emulator": g.emulator.as_str(),
                    "file": g.file, "multiplayer": g.multiplayer, "maxPlayers": g.max_players,
                });
                if let Some(v) = g.version {
                    o["version"] = v.into();
                }
                if let Some(v) = g.core {
                    o["core"] = v.into();
                }
                o
            })
            .collect();
        // maxPlayers is a u32 here: a double past 4 billion saturates (no game has that many seats).
        let mut want = c["expect"].clone();
        if let Some(a) = want.as_array_mut() {
            for g in a {
                if let Some(m) = g["maxPlayers"].as_f64() {
                    g["maxPlayers"] = json!(m.min(f64::from(u32::MAX)));
                }
            }
        }
        assert_json_eq(
            &format!("parseArcadeCatalog({})", c["input"]),
            &Value::Array(got),
            &want,
        );
        n += 1;
    }
    assert_eq!(n, 24);
}

/// SHAREDLOGIC-34/35: kart specs, vehicle art, helmets, items, phases, start lights.
#[test]
fn sharedlogic_34_35_race_tables() {
    let root = load("sharedlogic/race.json");
    for c in cases(&root, "kartSpec") {
        let k = race::kart_spec(c["input"].as_str().unwrap_or(""));
        let e = &c["expect"];
        assert_eq!(e["id"], k.id);
        assert_eq!(e["label"], k.label);
        for (key, v) in [
            ("maxSpeed", k.max_speed),
            ("accel", k.accel),
            ("brake", k.brake),
            ("grip", k.grip),
            ("turnRadius", k.turn_radius),
        ] {
            assert_eq!(e[key].as_f64().unwrap(), v, "{} {key}", k.id);
        }
    }
    for c in cases(&root, "vehicleArt") {
        let v = race::vehicle_art(js::to_number(&c["input"]));
        assert_eq!(
            (
                c["expect"]["id"].as_str().unwrap(),
                c["expect"]["w"].as_u64().unwrap(),
                c["expect"]["h"].as_u64().unwrap()
            ),
            (v.id, u64::from(v.w), u64::from(v.h)),
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "helmetStyle") {
        let got = c["input"].as_str().and_then(race::helmet_style);
        match (got, c["expect"].is_null()) {
            (None, true) => {}
            (Some(h), false) => {
                let e = &c["expect"];
                assert_eq!(
                    (
                        e["id"].as_str().unwrap(),
                        e["label"].as_str().unwrap(),
                        e["shell"].as_str().unwrap(),
                        e["trim"].as_str().unwrap(),
                        e["pattern"].as_str().unwrap()
                    ),
                    (h.id.as_str(), h.label.as_str(), h.shell, h.trim, h.pattern)
                );
            }
            (g, _) => panic!(
                "helmetStyle({}): got {g:?}, want {}",
                c["input"], c["expect"]
            ),
        }
    }
    for c in cases(&root, "isHelmetId") {
        // Only a string can be a helmet id (`isHelmetId(5)` is false).
        let got = c["input"].as_str().is_some_and(race::is_helmet_id);
        assert_eq!(got, c["expect"], "{}", c["input"]);
    }
    let consts_root = load("sharedlogic/constants.json");
    let helmets = consts_root["modules"]["office/race/helmets"]["HELMETS"]
        .as_array()
        .unwrap();
    assert_eq!(helmets.len(), race::helmets().len());
    for (w, g) in helmets.iter().zip(race::helmets()) {
        assert_eq!(w["id"], g.id);
        assert_eq!(w["label"], g.label);
    }
    for c in cases(&root, "kartItem") {
        let got = race::kart_item(js::to_number(&c["input"]));
        match got {
            None => assert!(c["expect"].is_null(), "{}", c["input"]),
            Some(i) => {
                assert_eq!(c["expect"]["label"], i.label);
                assert_eq!(c["expect"]["glyph"], i.glyph);
                assert_eq!(c["expect"]["kind"], i.kind);
            }
        }
    }
    for c in cases(&root, "racePhaseOf") {
        assert_eq!(
            race::RacePhase::of(js::to_number(&c["input"])).as_str(),
            c["expect"].as_str().unwrap(),
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "lights") {
        let phase = match c["input"]["phase"].as_str().unwrap() {
            "countdown" => race::RacePhase::Countdown,
            "racing" => race::RacePhase::Racing,
            "done" => race::RacePhase::Done,
            _ => race::RacePhase::Idle,
        };
        let (lit, go) = race::lights(phase, js::to_number(&c["input"]["timerMs"]));
        assert_eq!(
            (u64::from(lit), go),
            (
                c["expect"]["lit"].as_u64().unwrap(),
                c["expect"]["go"].as_bool().unwrap()
            ),
            "{}",
            c["input"]
        );
    }
    let karts = &consts_root["modules"]["office/race/kartSpec"]["KART_SPECS"];
    assert_eq!(karts.as_array().unwrap().len(), race::kart_specs().len());
    let pts = &consts_root["modules"]["office/race/championship"]["POINTS"];
    assert_eq!(*pts, json!(race::POINTS));
    let phases = &consts_root["modules"]["office/race/raceState"]["RACE_PHASES"];
    assert_eq!(*phases, json!(["idle", "countdown", "racing", "done"]));
    let art = consts_root["modules"]["office/race/kartArt"]["VEHICLE_ART"]
        .as_array()
        .unwrap();
    assert_eq!(art.len(), race::VEHICLE_ART.len());
}
