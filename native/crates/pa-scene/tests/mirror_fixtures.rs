//! scene.md fixtures 1 and 6: the synced-field conversions of `applyChar`, `applyPet` and
//! `applyKart` (SCENE-10..12, WIRE-12) and the chime edges of `checkSounds` (SCENE-37, WIRE-53),
//! recorded from the TypeScript methods run from their own source.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_motion::clock::VirtualStep;
use pa_motion::frame::Hooks;
use pa_scene::{Scene, SceneIntent, SoundCue};
use pa_wire::{
    CharacterSync, Collection, KartSync, PetSync, RoomState, ServerMsg, StateEvent, ViewerIdentity,
};
use serde_json::Value;

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_owned()
}

fn char_from_ts(id: i32, cs: &Value) -> CharacterSync {
    let raw_dir = cs["dir"].as_i64().unwrap();
    CharacterSync {
        id,
        x: cs["x"].as_f64().unwrap(),
        y: cs["y"].as_f64().unwrap(),
        // a negative number is not a uint8 on the wire; it is out of range all the same
        dir: u8::try_from(raw_dir).unwrap_or(255),
        state: s(cs, "state"),
        controller: cs["controller"].as_u64().unwrap() as u8,
        pose: s(cs, "pose"),
        skin: s(cs, "skin"),
        is_active: cs["isActive"].as_bool().unwrap(),
        reading: cs["reading"].as_bool().unwrap(),
        bubble: s(cs, "bubble"),
        bubble_timer: cs["bubbleTimer"].as_f64().unwrap(),
        matrix_effect: s(cs, "matrixEffect"),
        matrix_effect_timer: cs["matrixEffectTimer"].as_f64().unwrap(),
        warp_style: s(cs, "warpStyle"),
        helmet: s(cs, "helmet"),
        is_subagent: cs["isSubagent"].as_bool().unwrap(),
        folder_name: s(cs, "folderName"),
        team_name: s(cs, "teamName"),
        agent_name: s(cs, "agentName"),
        is_team_lead: cs["isTeamLead"].as_bool().unwrap(),
        activity: s(cs, "activity"),
        input_tokens: cs["inputTokens"].as_u64().unwrap() as u32,
        output_tokens: cs["outputTokens"].as_u64().unwrap() as u32,
        afk: cs["afk"].as_bool().unwrap(),
        work_status: s(cs, "workStatus"),
        voice_channel: s(cs, "voiceChannel"),
    }
}

fn opt(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

#[test]
fn scene_10_character_mirror_converts_like_apply_char() {
    let fx = load(&local_fixtures().join("mirror.json"));
    let mut patches = 0;
    for (n, trace) in fx["charTraces"].as_array().unwrap().iter().enumerate() {
        let mut scene = Scene::new("uponu");
        let mut state = RoomState::default();
        let mut reported_once = false;
        for (k, p) in trace.as_array().unwrap().iter().enumerate() {
            let cs = char_from_ts(1, &p["cs"]);
            state.characters.insert("1".into(), cs.clone());
            let ev = if k == 0 {
                StateEvent::Added(Collection::Characters, "1".into())
            } else {
                StateEvent::Changed(Collection::Characters, "1".into(), vec![])
            };
            let intents = scene.on_state(&state, &[ev]);
            let rc = &p["rc"];
            let got = scene.view().characters.get(1).unwrap();
            let at = format!("trace {n} patch {k}");
            assert_eq!(got.tx(), rc["tx"].as_f64().unwrap(), "{at}");
            assert_eq!(got.ty(), rc["ty"].as_f64().unwrap(), "{at}");
            let want_dir = rc["dir"].as_i64().unwrap();
            assert_eq!(
                got.dir.as_i32(),
                i32::try_from(want_dir).unwrap(),
                "{at} dir"
            );
            assert_eq!(
                got.state.map(|s| s.as_str().to_owned()),
                opt(&rc["state"]),
                "{at}"
            );
            assert_eq!(got.pose.as_str(), rc["pose"].as_str().unwrap(), "{at}");
            assert_eq!(got.skin, s(rc, "skin"), "{at}");
            assert_eq!(got.is_active, rc["isActive"].as_bool().unwrap(), "{at}");
            assert_eq!(
                got.reading,
                rc["currentTool"].as_str() == Some("Read"),
                "{at}"
            );
            assert_eq!(got.bubble_type, opt(&rc["bubbleType"]), "{at}");
            assert_eq!(
                got.bubble_timer,
                rc["bubbleTimer"].as_f64().unwrap(),
                "{at}"
            );
            assert_eq!(got.warp_style, opt(&rc["warpStyle"]), "{at}");
            assert_eq!(got.helmet, s(rc, "helmet"), "{at}");
            assert_eq!(got.is_subagent, rc["isSubagent"].as_bool().unwrap(), "{at}");
            assert_eq!(
                format!("{:?}", got.controller),
                match rc["controller"].as_u64().unwrap() {
                    0 => "None",
                    1 => "Human",
                    2 => "Agent",
                    4 => "Racer",
                    _ => unreachable!(),
                },
                "{at}"
            );
            assert_eq!(got.afk, rc["afk"].as_bool().unwrap(), "{at}");
            assert_eq!(got.work_status, s(rc, "workStatus"), "{at}");
            assert_eq!(got.voice_channel, s(rc, "voiceChannel"), "{at}");
            assert_eq!(got.folder_name, s(rc, "folderName"), "{at}");
            assert_eq!(got.team_name, s(rc, "teamName"), "{at}");
            assert_eq!(got.agent_name, s(rc, "agentName"), "{at}");
            assert_eq!(
                got.is_team_lead,
                rc["isTeamLead"].as_bool().unwrap(),
                "{at}"
            );
            assert_eq!(
                got.input_tokens,
                rc["inputTokens"].as_u64().unwrap() as u32,
                "{at}"
            );
            assert_eq!(
                got.output_tokens,
                rc["outputTokens"].as_u64().unwrap() as u32,
                "{at}"
            );
            assert_eq!(got.activity, s(rc, "activity"), "{at}");
            // the matrix effect and its timer, including the re-seed rule
            assert_eq!(
                got.warp.effect.is_some(),
                rc["matrixEffect"].is_string(),
                "{at} effect"
            );
            let want_timer = rc["matrixEffectTimer"].as_f64().unwrap();
            assert!(
                near(got.warp.timer_s, want_timer, 1e-9),
                "{at} timer {} != {want_timer}",
                got.warp.timer_s
            );
            // WIRE-12: the first out-of-range dir raises the flag, once, with the TS text
            let bad = p["cs"]["dir"].as_i64().unwrap();
            let raised: Vec<_> = intents
                .iter()
                .filter(|i| matches!(i, SceneIntent::StateMismatch(_)))
                .collect();
            if (0..=3).contains(&bad) || reported_once {
                assert!(raised.is_empty(), "{at}: a second report");
            } else {
                assert_eq!(raised.len(), 1, "{at}");
                reported_once = true;
                if bad >= 0 {
                    assert_eq!(
                        raised[0],
                        &SceneIntent::StateMismatch(format!("character.dir = {bad}")),
                        "{at}"
                    );
                }
                assert!(scene.view().mismatch_flag);
            }
            // the local timer ticks one frame between patches, as the frame update does
            scene.sync(
                &VirtualStep {
                    index: 1,
                    delta_ms: 50.0,
                    game_ms: 0.0,
                    wall_ms: 0.0,
                },
                false,
            );
            patches += 1;
        }
    }
    assert_eq!(patches, 240);
}

#[test]
fn scene_11_pet_mirror_reads_kind_state_and_partner_like_apply_pet() {
    let fx = load(&local_fixtures().join("mirror.json"));
    for (n, t) in fx["petTraces"].as_array().unwrap().iter().enumerate() {
        let (ps, rp) = (&t["ps"], &t["rp"]);
        let mut scene = Scene::new("uponu");
        let mut state = RoomState::default();
        state.pets.insert(
            "1000001".into(),
            PetSync {
                id: 1_000_001,
                x: ps["x"].as_f64().unwrap(),
                y: ps["y"].as_f64().unwrap(),
                dir: ps["dir"].as_u64().unwrap() as u8,
                state: s(ps, "state"),
                kind: ps["kind"].as_u64().unwrap() as u8,
                variant: ps["variant"].as_u64().unwrap() as u8,
                frame: ps["frame"].as_u64().unwrap() as u8,
                effect: s(ps, "effect"),
                effect_timer: ps["effectTimer"].as_f64().unwrap(),
                rest_lift: ps["restLift"].as_u64().unwrap() as u16,
                scuffle_partner_id: ps["scufflePartnerId"].as_i64().unwrap() as i32,
                ..Default::default()
            },
        );
        let intents = scene.on_state(
            &state,
            &[StateEvent::Added(Collection::Pets, "1000001".into())],
        );
        let got = scene.view().pets.get(1_000_001).unwrap();
        assert_eq!(
            got.kind.as_str(),
            rp["kind"].as_str().unwrap(),
            "pet {n}: kind index to name"
        );
        assert_eq!(got.variant as u64, rp["variant"].as_u64().unwrap());
        assert_eq!(got.dir.as_i32() as i64, rp["dir"].as_i64().unwrap());
        // an unknown state string reads idle (the TS keeps the raw string and draws idle)
        let known = [
            "spawn", "wander", "idle", "sit", "drink", "feed", "talk", "scuffle", "win", "lose",
            "despawn",
        ];
        let want_state = rp["state"].as_str().unwrap();
        assert_eq!(
            got.state.as_str(),
            if known.contains(&want_state) {
                want_state
            } else {
                "idle"
            }
        );
        assert_eq!(got.frame as u64, rp["frame"].as_u64().unwrap());
        assert_eq!(got.effect, opt(&rp["effect"]));
        assert_eq!(got.effect_timer, rp["effectTimer"].as_f64().unwrap());
        assert_eq!(got.rest_lift as u64, rp["restLift"].as_u64().unwrap());
        assert_eq!(
            got.scuffle_partner.map(i64::from),
            rp["scufflePartnerId"].as_i64()
        );
        assert_eq!(
            (got.pawn.tx, got.pawn.ty),
            (rp["tx"].as_f64().unwrap(), rp["ty"].as_f64().unwrap())
        );
        let bad = ps["dir"].as_u64().unwrap() > 3;
        assert_eq!(
            intents
                .iter()
                .any(|i| matches!(i, SceneIntent::StateMismatch(_))),
            bad,
            "pet {n}"
        );
        if bad {
            assert_eq!(
                t["reported"][0].as_str().unwrap(),
                format!("pet.dir = {}", ps["dir"])
            );
        }
    }
}

#[test]
fn scene_12_kart_mirror_converts_hundredths_and_stamps_the_snapshot() {
    let fx = load(&local_fixtures().join("mirror.json"));
    for (n, t) in fx["kartTraces"].as_array().unwrap().iter().enumerate() {
        let (ks, rk) = (&t["ks"], &t["rk"]);
        let mut scene = Scene::new("uponu");
        scene.set_now_ms(t["clock"].as_f64().unwrap());
        let mut state = RoomState::default();
        state.karts.insert(
            "3000001".into(),
            KartSync {
                id: 3_000_001,
                x: ks["x"].as_f64().unwrap(),
                y: ks["y"].as_f64().unwrap(),
                vx: ks["vx"].as_i64().unwrap() as i16,
                vy: ks["vy"].as_i64().unwrap() as i16,
                heading: ks["heading"].as_u64().unwrap() as u16,
                driver_id: ks["driverId"].as_i64().unwrap() as i32,
                lap: ks["lap"].as_u64().unwrap() as u8,
                gate: ks["gate"].as_u64().unwrap() as u8,
                finished: ks["finished"].as_bool().unwrap(),
                sliding: ks["sliding"].as_bool().unwrap(),
                place: ks["place"].as_u64().unwrap() as u8,
                last_lap_ms: ks["lastLapMs"].as_u64().unwrap() as u32,
                best_lap_ms: ks["bestLapMs"].as_u64().unwrap() as u32,
                total_ms: ks["totalMs"].as_u64().unwrap() as u32,
                art: ks["art"].as_u64().unwrap() as u8,
                wrong_way: ks["wrongWay"].as_bool().unwrap(),
                progress: ks["progress"].as_u64().unwrap() as u16,
                owner_id: ks["ownerId"].as_i64().unwrap() as i32,
                item: ks["item"].as_u64().unwrap() as u8,
                shield_tenths: ks["shieldTenths"].as_u64().unwrap() as u8,
                rescued: ks["rescued"].as_bool().unwrap(),
                ..Default::default()
            },
        );
        scene.on_state(
            &state,
            &[StateEvent::Added(Collection::Karts, "3000001".into())],
        );
        let k = scene.view().karts.get(3_000_001).unwrap();
        let at = format!("kart {n}");
        assert_eq!(
            (k.snap.tx, k.snap.ty),
            (rk["tx"].as_f64().unwrap(), rk["ty"].as_f64().unwrap()),
            "{at}"
        );
        assert_eq!(
            (k.snap.vx, k.snap.vy),
            (rk["vx"].as_f64().unwrap(), rk["vy"].as_f64().unwrap()),
            "{at}"
        );
        assert!(
            near(k.heading(), rk["heading"].as_f64().unwrap(), 1e-12),
            "{at} heading radians"
        );
        assert_eq!(
            k.snap.snap_at_ms,
            rk["snapAt"].as_f64().unwrap(),
            "{at}: stamped on the patch clock"
        );
        assert_eq!(k.driver_id as i64, rk["driverId"].as_i64().unwrap(), "{at}");
        assert_eq!(k.lap as u64, rk["lap"].as_u64().unwrap());
        assert_eq!(k.gate as u64, rk["gate"].as_u64().unwrap());
        assert_eq!(
            (k.finished, k.sliding, k.wrong_way, k.rescued),
            (
                rk["finished"].as_bool().unwrap(),
                rk["sliding"].as_bool().unwrap(),
                rk["wrongWay"].as_bool().unwrap(),
                rk["rescued"].as_bool().unwrap()
            )
        );
        assert_eq!(k.place as u64, rk["place"].as_u64().unwrap());
        assert_eq!(
            (
                k.last_lap_ms as u64,
                k.best_lap_ms as u64,
                k.total_ms as u64
            ),
            (
                rk["lastLapMs"].as_u64().unwrap(),
                rk["bestLapMs"].as_u64().unwrap(),
                rk["totalMs"].as_u64().unwrap()
            )
        );
        assert_eq!(k.art as u64, rk["art"].as_u64().unwrap());
        assert!(
            near(k.progress, rk["progress"].as_f64().unwrap(), 1e-12),
            "{at}: progress is laps (wire / 100)"
        );
        assert_eq!(k.owner_id as i64, rk["ownerId"].as_i64().unwrap());
        assert_eq!(
            (k.item as u64, k.shield_tenths as u64),
            (
                rk["item"].as_u64().unwrap(),
                rk["shieldTenths"].as_u64().unwrap()
            )
        );
        // x, y = tx, ty and drawHeading = heading at add: no slide-in
        assert_eq!((k.x(), k.y()), (k.snap.tx, k.snap.ty), "{at}");
        assert_eq!(k.draw_heading(), k.heading(), "{at}");
    }
}

#[test]
fn scene_37_chimes_fire_on_the_bubble_edge_for_my_agents_only() {
    let fx = load(&local_fixtures().join("mirror.json"));
    for run in fx["chimes"].as_array().unwrap() {
        let viewer = run["viewer"].as_str().unwrap();
        let mut scene = Scene::new("uponu");
        if !viewer.is_empty() {
            // The TS compares the viewer's display name with `folderName`; the fixture uses an
            // account whose two are the same, where both rules agree (DEV-26 covers the rest).
            scene.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
                user_id: viewer.to_owned(),
                username: viewer.to_owned(),
                ..Default::default()
            }));
        }
        let mut state = RoomState::default();
        let mut last_folder = String::from("\u{0}");
        for step in run["seq"].as_array().unwrap() {
            let folder = step["folder"].as_str().unwrap();
            let bubble = step["bubble"].as_str().unwrap();
            let mut cs = CharacterSync {
                id: 7,
                folder_name: folder.into(),
                ..Default::default()
            };
            if folder != last_folder {
                // a new character with no bubble showing: the baseline the harness resets to
                state.characters.insert("7".into(), cs.clone());
                scene.on_state(
                    &state,
                    &[StateEvent::Removed(Collection::Characters, "7".into())],
                );
                scene.on_state(
                    &state,
                    &[StateEvent::Added(Collection::Characters, "7".into())],
                );
                last_folder = folder.to_owned();
            }
            cs.bubble = bubble.into();
            state.characters.insert("7".into(), cs);
            let intents = scene.on_state(
                &state,
                &[StateEvent::Changed(
                    Collection::Characters,
                    "7".into(),
                    vec!["bubble"],
                )],
            );
            let got: Vec<&str> = intents
                .iter()
                .filter_map(|i| match i {
                    SceneIntent::Cue(SoundCue::DoneChime) => Some("done"),
                    SceneIntent::Cue(SoundCue::PermissionChime) => Some("permission"),
                    _ => None,
                })
                .collect();
            let want: Vec<&str> = step["sounds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert_eq!(
                got, want,
                "viewer {viewer:?} folder {folder:?} bubble {bubble:?}"
            );
        }
    }
}

#[test]
fn dev_26_chimes_match_by_account_id_so_a_display_name_that_differs_still_hears_its_agents() {
    let mut scene = Scene::new("uponu");
    scene.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
        user_id: "eric".into(),
        username: "Eric S.".into(),
        ..Default::default()
    }));
    let mut state = RoomState::default();
    let mk = |folder: &str, bubble: &str| CharacterSync {
        id: 3,
        folder_name: folder.into(),
        bubble: bubble.into(),
        ..Default::default()
    };
    state.characters.insert("3".into(), mk("eric", ""));
    scene.on_state(
        &state,
        &[StateEvent::Added(Collection::Characters, "3".into())],
    );
    state.characters.insert("3".into(), mk("eric", "waiting"));
    let mine = scene.on_state(
        &state,
        &[StateEvent::Changed(
            Collection::Characters,
            "3".into(),
            vec![],
        )],
    );
    assert_eq!(
        mine,
        vec![SceneIntent::Cue(SoundCue::DoneChime)],
        "an agent whose folder is my login id chimes"
    );
    state.characters.insert("3".into(), mk("someone-else", ""));
    scene.on_state(
        &state,
        &[StateEvent::Changed(
            Collection::Characters,
            "3".into(),
            vec![],
        )],
    );
    state
        .characters
        .insert("3".into(), mk("someone-else", "permission"));
    let theirs = scene.on_state(
        &state,
        &[StateEvent::Changed(
            Collection::Characters,
            "3".into(),
            vec![],
        )],
    );
    assert!(theirs.is_empty(), "someone else's agent is silent");
}

#[test]
fn a_character_added_with_a_bubble_already_showing_does_not_chime() {
    let mut scene = Scene::new("uponu");
    let mut state = RoomState::default();
    state.characters.insert(
        "3".into(),
        CharacterSync {
            id: 3,
            bubble: "waiting".into(),
            ..Default::default()
        },
    );
    let ev = scene.on_state(
        &state,
        &[StateEvent::Added(Collection::Characters, "3".into())],
    );
    assert!(
        ev.is_empty(),
        "joining a zone never chimes for bubbles already showing"
    );
    // the same bubble repeated in a later patch is not an edge
    let ev = scene.on_state(
        &state,
        &[StateEvent::Changed(
            Collection::Characters,
            "3".into(),
            vec![],
        )],
    );
    assert!(ev.is_empty());
}
