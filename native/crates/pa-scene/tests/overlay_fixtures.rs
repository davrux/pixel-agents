//! scene.md fixtures 6 and 7: tooltip, name labels, bubbles and the race model, recorded from
//! `OfficeScene.updateTooltip`, `updateNameLabels`, `showBubble`, `updateChatBubbles`,
//! `onFurnitureSay` and `raceModel` run from their own source (SCENE-33..36, SCENE-50).
#![allow(missing_docs)]

mod common;

use common::*;
use pa_motion::frame::Hooks;
use pa_scene::{ChatEvent, InputEvent, Scene, SceneIntent};
use pa_wire::{Collection, KartSync, RaceSync, ServerMsg, StateEvent, ViewerSettings};
use serde_json::{Value, json};

/// Runs one overlay pass the way the frame loop does when the 20 Hz cadence is due.
fn overlay_pass(scene: &mut Scene, at_ms: f64) {
    scene.set_now_ms(at_ms);
    scene.sync(&step(at_ms), true);
}

fn hover_over(w: &mut World, id: i64) {
    let c = w.scene.view().characters.get(id as i32).unwrap();
    let (x, y) = (c.x(), c.y() - 4.0);
    let (sx, sy) = w.scene.view().camera.world_to_screen(x, y);
    w.scene.on_input(InputEvent::PointerMove { x: sx, y: sy });
    assert_eq!(w.scene.view().hover, Some(id as i32));
}

#[test]
fn scene_34_tooltip_content_and_placement_match_update_tooltip() {
    let fx = load(&local_fixtures().join("overlay.json"));
    let mut n = 0;
    for t in fx["tooltips"].as_array().unwrap() {
        if t.get("selectionOnly").is_some() {
            // a selected character shows the tooltip when nothing is hovered; clicking away clears it
            let c = json!({"id": 5, "x": 300.4, "y": 280.6, "skin": "char_0", "state": "idle", "controller": 2, "folderName": "a"});
            let sc = json!({"map": "uponu", "view": fx["view"], "me": 1, "chars": [c], "skins": fx["skins"]});
            let mut w = make_world(&sc);
            let (sx, sy) = w.scene.view().camera.world_to_screen(300.4, 276.6);
            w.scene.on_input(InputEvent::PointerDown {
                x: sx,
                y: sy,
                button: 0,
            });
            w.scene.on_input(InputEvent::PointerUp {
                x: sx,
                y: sy,
                button: 0,
                click_count: 0,
            });
            // move the pointer away so only the selection remains
            w.scene.on_input(InputEvent::PointerMove {
                x: sx + 400.0,
                y: sy,
            });
            overlay_pass(&mut w.scene, 100.0);
            let tip = w
                .scene
                .view()
                .overlays
                .tooltip
                .clone()
                .expect("selected: shown");
            assert_eq!(
                format!("{}px", tip.screen.0),
                t["selectionOnly"]["left"].as_str().unwrap()
            );
            w.scene.on_input(InputEvent::PointerDown {
                x: sx + 400.0,
                y: sy,
                button: 0,
            });
            w.scene.on_input(InputEvent::PointerUp {
                x: sx + 400.0,
                y: sy,
                button: 0,
                click_count: 0,
            });
            overlay_pass(&mut w.scene, 200.0);
            assert!(w.scene.view().overlays.tooltip.is_none());
            assert_eq!(t["cleared"], "none");
            continue;
        }
        let c = &t["char"];
        let sc = json!({"map": "uponu", "view": fx["view"], "me": 1, "chars": [c], "skins": fx["skins"]});
        let mut w = make_world(&sc);
        hover_over(&mut w, 5);
        overlay_pass(&mut w.scene, 100.0);
        let tip = w
            .scene
            .view()
            .overlays
            .tooltip
            .clone()
            .expect("hovered: shown");
        let at = format!("{c}");
        assert_eq!(
            format!("{}px", tip.screen.0),
            t["left"].as_str().unwrap(),
            "{at}"
        );
        assert_eq!(
            format!("{}px", tip.screen.1),
            t["top"].as_str().unwrap(),
            "{at}"
        );
        assert_eq!(tip.act.as_deref(), t["act"].as_str(), "{at}");
        assert_eq!(tip.name, t["name"].as_str().unwrap(), "{at}");
        assert_eq!(tip.dot, t["dot"].as_str(), "{at}");
        assert_eq!(tip.voice.as_deref(), t["voice"].as_str(), "{at}");
        assert_eq!(tip.work.map(|w| w.0), t["workIcon"].as_str(), "{at}");
        assert_eq!(tip.work.map(|w| w.1), t["workTitle"].as_str(), "{at}");
        match (tip.fuel, t["fuelWidth"].as_str()) {
            (None, None) => {}
            (Some((w, color)), Some(want)) => {
                let want_w: f64 = want.trim_end_matches('%').parse().unwrap();
                assert!(near(w, want_w, 1e-9), "{at}: {w} != {want_w}");
                assert_eq!(Some(color), t["fuelColor"].as_str(), "{at}");
            }
            (g, w) => panic!("fuel {g:?} != {w:?} for {at}"),
        }
        n += 1;
    }
    assert!(n > 40);
}

#[test]
fn scene_35_name_labels_only_for_humans_and_only_when_asked() {
    let fx = load(&local_fixtures().join("overlay.json"));
    let want: Vec<&Value> = fx["labels"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l.get("text").is_some())
        .collect();
    let chars = json!([
      {"id": 1, "x": 100, "y": 100, "skin": "char_0", "controller": 1, "folderName": "alice"},
      {"id": 2, "x": 140, "y": 100, "skin": "char_big", "controller": 1, "folderName": "", "agentName": "Bob", "state": "type"},
      {"id": 3, "x": 180, "y": 100, "skin": "char_0", "controller": 2, "folderName": "carol"},
      {"id": 4, "x": 220, "y": 100, "skin": "char_0", "controller": 1, "folderName": "", "agentName": ""},
      {"id": 5, "x": 260, "y": 100, "skin": "char_0", "controller": 4, "folderName": "Rocket"}
    ]);
    let sc =
        json!({"map": "uponu", "view": fx["view"], "me": 1, "chars": chars, "skins": fx["skins"]});
    let mut w = make_world(&sc);
    overlay_pass(&mut w.scene, 100.0);
    assert!(
        w.scene.view().overlays.name_labels.is_empty(),
        "off by default"
    );
    w.scene
        .on_message(ServerMsg::SettingsLoaded(ViewerSettings {
            always_show_labels: true,
            camera_follow: false,
            ..Default::default()
        }));
    overlay_pass(&mut w.scene, 200.0);
    let got = &w.scene.view().overlays.name_labels;
    assert_eq!(got.len(), want.len());
    for (g, e) in got.iter().zip(want) {
        assert_eq!(g.id as i64, e["id"].as_i64().unwrap());
        assert_eq!(g.text, e["text"].as_str().unwrap());
        assert_eq!(format!("{}px", g.screen.0), e["left"].as_str().unwrap());
        assert_eq!(format!("{}px", g.screen.1), e["top"].as_str().unwrap());
    }
}

fn chat(from: &str, text: &str, id: Option<i32>) -> ServerMsg {
    ServerMsg::Chat(pa_wire::ChatLine {
        from: from.into(),
        text: text.into(),
        id,
        at: 1.0,
        ambient: false,
    })
}

#[test]
fn scene_36_bubbles_cut_at_120_and_live_by_length_and_hang_over_the_head() {
    let fx = load(&local_fixtures().join("overlay.json"));
    let b = fx["bubbles"].as_array().unwrap();
    for case in b.iter().filter(|c| c.get("len").is_some()) {
        let len = case["len"].as_u64().unwrap() as usize;
        let id = case["id"].as_i64().unwrap() as i32;
        let chars = json!([{"id": 1, "x": 200, "y": 200, "skin": "char_0", "state": case["state"]}, {"id": 2, "x": 220, "y": 200, "skin": "char_big"}]);
        let sc = json!({"map": "uponu", "view": fx["view"], "me": 1, "chars": chars, "skins": fx["skins"]});
        let mut w = make_world(&sc);
        w.scene.set_now_ms(5000.0);
        w.scene
            .on_message(chat("a", &"\u{e9}".repeat(len), Some(id)));
        let bub = w.scene.view().bubbles[0].clone();
        assert_eq!(
            bub.until_ms - 5000.0,
            case["life"].as_f64().unwrap(),
            "len {len}"
        );
        assert_eq!(bub.text, case["shown"].as_str().unwrap(), "len {len}");
        overlay_pass(&mut w.scene, 5001.0);
        let placed = &w.scene.view().overlays.bubbles[0];
        assert_eq!(
            format!("{}px", placed.screen.0),
            case["left"].as_str().unwrap(),
            "len {len}"
        );
        assert_eq!(
            format!("{}px", placed.screen.1),
            case["top"].as_str().unwrap(),
            "len {len}"
        );
    }
    // a surrogate pair counts as two units on both limits
    let pairs = b.iter().find(|c| c.get("pairs").is_some()).unwrap();
    let sc = json!({"map": "uponu", "view": fx["view"], "me": 1, "chars": [{"id": 1, "x": 200, "y": 200, "skin": "char_0"}], "skins": fx["skins"]});
    let mut w = make_world(&sc);
    w.scene.set_now_ms(100.0);
    w.scene
        .on_message(chat("a", &"\u{1F600}".repeat(60), Some(1)));
    assert_eq!(
        w.scene.view().bubbles[0].until_ms - 100.0,
        pairs["life"].as_f64().unwrap()
    );
    assert_eq!(
        pa_shared::js::utf16_len(&w.scene.view().bubbles[0].text) as u64,
        pairs["shownUnits"].as_u64().unwrap()
    );
}

#[test]
fn scene_36_a_new_line_replaces_the_old_one_and_expiry_and_orphans_drop_it() {
    let fx = load(&local_fixtures().join("overlay.json"));
    let rec = fx["bubbles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c.get("seq").is_some())
        .unwrap();
    let sc = json!({"map": "uponu", "view": fx["view"], "me": 1, "chars": [{"id": 1, "x": 200, "y": 200, "skin": "char_0"}], "skins": fx["skins"]});
    let mut w = make_world(&sc);
    w.scene.set_now_ms(1000.0);
    w.scene.on_message(chat("a", "first", Some(1)));
    w.scene.set_now_ms(2000.0);
    w.scene.on_message(chat("a", "second", Some(1)));
    let seq = rec["seq"].as_array().unwrap();
    assert_eq!(w.scene.view().bubbles.len(), 1, "one bubble per key");
    assert_eq!(
        w.scene.view().bubbles[0].key,
        seq[0]["keys"][0].as_str().unwrap()
    );
    assert_eq!(
        w.scene.view().bubbles[0].text,
        seq[0]["text"].as_str().unwrap()
    );
    assert_eq!(
        w.scene.view().bubbles[0].until_ms,
        seq[0]["until"].as_f64().unwrap()
    );
    for s in &seq[1..5] {
        overlay_pass(&mut w.scene, s["t"].as_f64().unwrap());
        assert_eq!(
            w.scene.view().bubbles.len() as u64,
            s["n"].as_u64().unwrap(),
            "t={}",
            s["t"]
        );
    }
    // a bubble for a pawn that is not here is dropped at the next pass
    w.scene.on_message(chat("a", "ghost", Some(99)));
    overlay_pass(&mut w.scene, 8000.0);
    assert_eq!(
        w.scene.view().bubbles.len() as u64,
        seq[5]["afterGhost"].as_u64().unwrap()
    );
    // furniture: the anchor and the ambient chat lines
    let f = &rec["furniture"];
    let (col, row) = (
        f["col"].as_i64().unwrap() as i32,
        f["row"].as_i64().unwrap() as i32,
    );
    w.scene.set_now_ms(9000.0);
    let say = |w: &mut World, col: i32, row: i32, text: &str, from: &str| {
        w.scene.on_message(ServerMsg::FurnitureSay {
            at: pa_wire::Tile { col, row },
            text: text.into(),
            from: from.into(),
        })
    };
    let mut lines = Vec::new();
    for (c, r, text, from) in [
        (col, row, "quack", "  The Clock  "),
        (col, row, "", "x"),
        (9999, 9999, "orphan", ""),
        (col, row, "again", &"y".repeat(50)),
        (col, row, "again2", "   "),
    ] {
        for i in say(&mut w, c, r, text, from) {
            if let SceneIntent::Chat(ChatEvent::Line {
                from,
                text,
                ambient,
                ..
            }) = i
            {
                lines.push(json!({"from": from, "text": text, "ambient": ambient}));
            }
        }
    }
    assert_eq!(
        Value::Array(lines),
        f["lines"],
        "the chat lines of a talking object"
    );
    overlay_pass(&mut w.scene, 9001.0);
    let placed = &w.scene.view().overlays.bubbles;
    let want = f["bubbles"].as_array().unwrap();
    assert_eq!(
        placed.len(),
        want.len(),
        "the orphan is dropped, the replaced one is not duplicated"
    );
    assert_eq!(placed[0].key, want[0]["key"].as_str().unwrap());
    assert_eq!(placed[0].text, want[0]["text"].as_str().unwrap());
    assert_eq!(
        format!("{}px", placed[0].screen.0),
        want[0]["left"].as_str().unwrap()
    );
    assert_eq!(
        format!("{}px", placed[0].screen.1),
        want[0]["top"].as_str().unwrap()
    );
}

#[test]
fn scene_50_race_model_matches_race_model_and_stage_percent_is_real() {
    let fx = load(&local_fixtures().join("overlay.json"));
    let mut with_own = 0;
    for case in fx["races"].as_array().unwrap() {
        let c = &case["case"];
        let me = c["me"].as_i64();
        let chars = json!([
          {"id": 2000001, "x": 100, "y": 100, "skin": "char_0", "controller": 1, "folderName": "eric"},
          {"id": 2000002, "x": 100, "y": 100, "skin": "char_0", "controller": 1, "folderName": "ann"},
          {"id": 2000003, "x": 100, "y": 100, "skin": "char_0", "controller": 4, "folderName": "Rocket"}
        ]);
        let sc = json!({"map": "raceway", "view": fx["view"], "me": me, "chars": chars, "karts": c["karts"], "skins": fx["skins"]});
        let mut w = make_world(&sc);
        // the per-kart race fields and the synced race
        let mut events = Vec::new();
        for (i, kf) in case["kartFields"].as_array().unwrap().iter().enumerate() {
            let key = c["karts"][i]["id"].as_i64().unwrap().to_string();
            let k: &mut KartSync = w.state.karts.get_mut(&key).unwrap();
            k.lap = kf["lap"].as_u64().unwrap() as u8;
            k.place = kf["place"].as_u64().unwrap() as u8;
            k.last_lap_ms = kf["lastLapMs"].as_u64().unwrap() as u32;
            k.best_lap_ms = kf["bestLapMs"].as_u64().unwrap() as u32;
            k.total_ms = kf["totalMs"].as_u64().unwrap() as u32;
            k.progress = (kf["progress"].as_f64().unwrap() * 100.0).round() as u16;
            k.wrong_way = kf["wrongWay"].as_bool().unwrap();
            k.item = kf["item"].as_u64().unwrap() as u8;
            k.shield_tenths = kf["shieldTenths"].as_u64().unwrap() as u8;
            events.push(StateEvent::Changed(Collection::Karts, key, vec![]));
        }
        let r = &c["race"];
        let u = |k: &str| r[k].as_u64().unwrap();
        w.state.race = RaceSync {
            phase: u("phase") as u8,
            timer_ms: u("timerMs") as u32,
            laps: u("laps") as u8,
            sprint: r["sprint"].as_bool().unwrap(),
            entries: u("entries") as u8,
            final_lap: r["finalLap"].as_bool().unwrap(),
            record_lap_ms: u("recordLapMs") as u32,
            record_race_ms: u("recordRaceMs") as u32,
            record_lap_by: r["recordLapBy"].as_str().unwrap().into(),
            record_race_by: r["recordRaceBy"].as_str().unwrap().into(),
            setup_laps: u("setupLaps") as u8,
            setup_bots: u("setupBots") as u8,
            setup_countdown: u("setupCountdown") as u8,
            setup_difficulty: u("setupDifficulty") as u8,
            grid_slots: u("gridSlots") as u8,
            setup_gadgets: u("setupGadgets") as u8,
        };
        events.push(StateEvent::RaceChanged);
        w.scene.on_state(&w.state, &events);
        let got = w.scene.race_model();
        let want = &case["model"];
        if want.is_null() {
            assert!(got.is_none(), "{c}");
            continue;
        }
        let m = got.unwrap_or_else(|| panic!("no model for {c}"));
        assert_eq!(m.phase.as_str(), want["phase"].as_str().unwrap(), "{c}");
        assert_eq!(m.timer_ms as u64, want["timerMs"].as_u64().unwrap());
        assert_eq!(
            (m.laps as u64, m.sprint),
            (
                want["laps"].as_u64().unwrap(),
                want["sprint"].as_bool().unwrap()
            )
        );
        let su = &want["setup"];
        assert_eq!(
            (
                m.setup.laps as u64,
                m.setup.bots as u64,
                m.setup.countdown_sec as u64,
                m.setup.difficulty
            ),
            (
                su["laps"].as_u64().unwrap(),
                su["bots"].as_u64().unwrap(),
                su["countdownSec"].as_u64().unwrap(),
                su["difficulty"].as_str().unwrap()
            ),
            "{c}"
        );
        assert_eq!(m.grid_slots as u64, want["gridSlots"].as_u64().unwrap());
        assert_eq!(
            m.humans_in_karts as u64,
            want["humansInKarts"].as_u64().unwrap(),
            "{c}"
        );
        assert_eq!(m.here, want["here"].as_bool().unwrap());
        assert_eq!(m.sound, want["sound"].as_bool().unwrap());
        assert_eq!(m.kart_spec, want["kartSpec"].as_str().unwrap());
        assert_eq!(m.gadgets as u64, want["gadgets"].as_u64().unwrap());
        assert_eq!(m.entries as u64, want["entries"].as_u64().unwrap());
        assert_eq!(
            (m.lit as u64, m.go),
            (want["lit"].as_u64().unwrap(), want["go"].as_bool().unwrap()),
            "{c}"
        );
        assert_eq!(m.final_lap, want["finalLap"].as_bool().unwrap());
        assert_eq!(
            (m.record_lap_ms as u64, m.record_race_ms as u64),
            (
                want["recordLapMs"].as_u64().unwrap(),
                want["recordRaceMs"].as_u64().unwrap()
            )
        );
        assert_eq!(
            (m.record_lap_by.as_str(), m.record_race_by.as_str()),
            (
                want["recordLapBy"].as_str().unwrap(),
                want["recordRaceBy"].as_str().unwrap()
            )
        );
        match (&m.own, want["own"].as_object()) {
            (None, None) => {}
            (Some(o), Some(w)) => {
                with_own += 1;
                assert_eq!(
                    (
                        o.lap as u64,
                        o.place as u64,
                        o.last_lap_ms as u64,
                        o.best_lap_ms as u64
                    ),
                    (
                        w["lap"].as_u64().unwrap(),
                        w["place"].as_u64().unwrap(),
                        w["lastLapMs"].as_u64().unwrap(),
                        w["bestLapMs"].as_u64().unwrap()
                    )
                );
                assert_eq!(
                    (o.wrong_way, o.item as u64, o.rescued),
                    (
                        w["wrongWay"].as_bool().unwrap(),
                        w["item"].as_u64().unwrap(),
                        w["rescued"].as_bool().unwrap()
                    )
                );
                assert!(near(o.shield_sec, w["shieldSec"].as_f64().unwrap(), 1e-12));
                // DEV-25: the TypeScript divides the kart's laps by 100 a second time here
                assert!(
                    near(o.progress, w["progress"].as_f64().unwrap() * 100.0, 1e-9),
                    "{} vs ts {}",
                    o.progress,
                    w["progress"]
                );
            }
            (g, w) => panic!("own {g:?} != {w:?}"),
        }
        let wd = want["drivers"].as_array().unwrap();
        assert_eq!(m.drivers.len(), wd.len(), "{c}");
        for (g, e) in m.drivers.iter().zip(wd) {
            assert_eq!(g.name, e["name"].as_str().unwrap());
            assert_eq!(
                (
                    g.place as u64,
                    g.lap as u64,
                    g.finished_ms as u64,
                    g.best_lap_ms as u64
                ),
                (
                    e["place"].as_u64().unwrap(),
                    e["lap"].as_u64().unwrap(),
                    e["finishedMs"].as_u64().unwrap(),
                    e["bestLapMs"].as_u64().unwrap()
                )
            );
            assert!(near(g.progress, e["progress"].as_f64().unwrap(), 1e-9));
            assert_eq!(
                (g.me, g.bot),
                (e["me"].as_bool().unwrap(), e["bot"].as_bool().unwrap())
            );
        }
    }
    assert!(with_own >= 10);
}
