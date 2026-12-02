//! The chrome against the unchanged TypeScript: `linkify`, `fmtTime`, the history and TAB rules of
//! `chatUI.ts`, the real `RaceHud` class of `raceHud.ts` over 400 models, and the perf overlay line
//! of `OfficeScene.recordPerf` (fixtures/ui.json, `native/oracle/pa-ui-hud/gen.sh`).

use pa_scene::{RaceModel, RaceOwn, RaceSetupModel};
use pa_shared::race::{HudDriver, RacePhase};
use pa_ui_hud::chat::{ChatState, Now, utc_hhmm};
use pa_ui_hud::linkify::{linkify, to_html};
use pa_ui_hud::perf_overlay::{LoopState, PerfNumbers, format_line, rolling_ms};
use pa_ui_hud::race_hud::{BannerTone, content};
use serde_json::Value;

fn fixture() -> Value {
    let p = format!("{}/tests/fixtures/ui.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(
        &std::fs::read_to_string(&p)
            .unwrap_or_else(|_| panic!("{p}: run native/oracle/pa-ui-hud/gen.sh")),
    )
    .unwrap()
}

fn now() -> Now {
    Now {
        mono_ms: 0.0,
        epoch_ms: 0.0,
    }
}

#[test]
fn ui_57_linkify_matches_the_typescript_html() {
    let f = fixture();
    let cases = f["linkify"].as_array().unwrap();
    assert!(cases.len() >= 20);
    for c in cases {
        let text = c["text"].as_str().unwrap();
        assert_eq!(
            to_html(&linkify(text)),
            c["html"].as_str().unwrap(),
            "{text:?}"
        );
        // Every character lands in exactly one segment.
        let joined: String = linkify(text).iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, text);
    }
}

/// DEV-HUD-1: a match with no host left after the trailing punctuation is plain text, not a link
/// to `http://`; the TS fixture shows what it did.
#[test]
fn dev_hud_1_scheme_only_matches_are_not_links() {
    let f = fixture();
    for c in f["linkifyDev"].as_array().unwrap() {
        let text = c["text"].as_str().unwrap();
        assert!(
            c["html"].as_str().unwrap().contains("<a href"),
            "the TS linked {text:?}"
        );
        let segs = linkify(text);
        for s in &segs {
            if let Some(l) = &s.link {
                assert!(
                    l.len() > "https://".len() && !l.ends_with("://"),
                    "{text:?} -> {l}"
                );
            }
        }
        let joined: String = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, text);
    }
    assert!(linkify("http://.").iter().all(|s| s.link.is_none()));
    // A real URL later in the same line is still found.
    let s = linkify("http://. and http://b.c");
    assert_eq!(
        s.iter()
            .filter_map(|s| s.link.as_deref())
            .collect::<Vec<_>>(),
        ["http://b.c"]
    );
}

#[test]
fn ui_57_timestamps_match_fmt_time() {
    for c in fixture()["fmtTime"].as_array().unwrap() {
        let (h, m) = utc_hhmm(c["at"].as_f64().unwrap());
        assert_eq!(format!("{h:02}:{m:02}"), c["text"].as_str().unwrap(), "{c}");
    }
}

#[test]
fn ui_53_history_matches_the_typescript_step_by_step() {
    for case in fixture()["history"].as_array().unwrap() {
        let mut c = ChatState::default();
        for t in case["trace"].as_array().unwrap() {
            let step = t["step"].as_str().unwrap();
            if let Some(x) = step.strip_prefix("push:") {
                c.push_history(x);
            } else if let Some(x) = step.strip_prefix("type:") {
                c.input = x.to_owned();
            } else {
                c.nav_history(if step == "up" { -1 } else { 1 });
            }
            let ctx = format!("{:?} at {step}", case["steps"]);
            assert_eq!(c.input, t["value"].as_str().unwrap(), "{ctx}");
            assert_eq!(i64::from(c.hist_idx), t["idx"].as_i64().unwrap(), "{ctx}");
            assert_eq!(c.history.len() as u64, t["len"].as_u64().unwrap(), "{ctx}");
        }
    }
}

#[test]
fn ui_55_tab_completion_matches_the_typescript() {
    let cases = fixture()["autocomplete"].as_array().unwrap().clone();
    assert!(cases.len() >= 60);
    for c in cases {
        let admin = c["isAdmin"].as_bool().unwrap();
        let mut s = ChatState {
            input: c["input"].as_str().unwrap().to_owned(),
            ..ChatState::default()
        };
        s.autocomplete(admin, now());
        let ctx = format!("{} admin={admin}", c["input"]);
        assert_eq!(s.input, c["value"].as_str().unwrap(), "{ctx}");
        let sys: Vec<&str> = s.lines.iter().map(|l| l.text.as_str()).collect();
        let want: Vec<&str> = c["system"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(sys, want, "{ctx}");
    }
}

fn difficulty(s: &str) -> &'static str {
    match s {
        "easy" => "easy",
        "hard" => "hard",
        _ => "medium",
    }
}

fn model(m: &Value) -> RaceModel {
    let u = |v: &Value| v.as_u64().unwrap() as u32;
    let own = m["own"].as_object().map(|o| RaceOwn {
        lap: u(&o["lap"]),
        progress: o["progress"].as_f64().unwrap(),
        place: u(&o["place"]),
        last_lap_ms: u(&o["lastLapMs"]),
        best_lap_ms: u(&o["bestLapMs"]),
        wrong_way: o["wrongWay"].as_bool().unwrap(),
        item: u(&o["item"]) as u8,
        shield_sec: o["shieldSec"].as_f64().unwrap(),
        rescued: o["rescued"].as_bool().unwrap(),
    });
    RaceModel {
        phase: match m["phase"].as_str().unwrap() {
            "countdown" => RacePhase::Countdown,
            "racing" => RacePhase::Racing,
            "done" => RacePhase::Done,
            _ => RacePhase::Idle,
        },
        timer_ms: u(&m["timerMs"]),
        laps: u(&m["laps"]),
        sprint: m["sprint"].as_bool().unwrap(),
        setup: RaceSetupModel {
            laps: u(&m["setup"]["laps"]),
            bots: u(&m["setup"]["bots"]),
            countdown_sec: u(&m["setup"]["countdownSec"]),
            difficulty: difficulty(m["setup"]["difficulty"].as_str().unwrap()),
        },
        grid_slots: u(&m["gridSlots"]),
        humans_in_karts: m["humansInKarts"].as_u64().unwrap() as usize,
        here: m["here"].as_bool().unwrap(),
        sound: m["sound"].as_bool().unwrap(),
        kart_spec: m["kartSpec"].as_str().unwrap().to_owned(),
        gadgets: u(&m["gadgets"]),
        entries: u(&m["entries"]),
        lit: u(&m["lit"]),
        go: m["go"].as_bool().unwrap(),
        final_lap: m["finalLap"].as_bool().unwrap(),
        record_lap_ms: u(&m["recordLapMs"]),
        record_lap_by: m["recordLapBy"].as_str().unwrap().to_owned(),
        record_race_ms: u(&m["recordRaceMs"]),
        record_race_by: m["recordRaceBy"].as_str().unwrap().to_owned(),
        own,
        drivers: m["drivers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| HudDriver {
                name: d["name"].as_str().unwrap().to_owned(),
                place: u(&d["place"]),
                lap: u(&d["lap"]),
                finished_ms: u(&d["finishedMs"]),
                best_lap_ms: u(&d["bestLapMs"]),
                progress: d["progress"].as_f64().unwrap(),
                me: d["me"].as_bool().unwrap(),
                bot: d["bot"].as_bool().unwrap(),
            })
            .collect(),
    }
}

fn toks(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect()
}

/// ui.md 3.17 / scene.md 3.18: every block of the race HUD says what the TypeScript's `RaceHud` says.
#[test]
fn ui_72_race_hud_text_matches_the_real_race_hud() {
    let f = fixture();
    let cases = f["race"].as_array().unwrap();
    let mut seen = [0usize; 6];
    for (i, c) in cases.iter().enumerate() {
        let m = model(&c["model"]);
        let got = content(&m);
        let ctx = format!("case {i}: {}", c["model"]);

        // Lights.
        match (&got.lights, &c["lights"]) {
            (None, Value::Null) => {}
            (Some(l), want) if !want.is_null() => {
                seen[0] += 1;
                let lamps: Vec<&str> = (0..3)
                    .map(|k| {
                        if l.go {
                            "go"
                        } else if k < l.lit {
                            "on"
                        } else {
                            ""
                        }
                    })
                    .collect();
                let w: Vec<&str> = want["lamps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap())
                    .collect();
                assert_eq!(lamps, w, "{ctx}");
                assert_eq!(l.go, want["go"].as_bool().unwrap(), "{ctx}");
            }
            (g, w) => panic!("lights {g:?} vs {w} in {ctx}"),
        }
        // Banner.
        match (&got.banner, &c["banner"]) {
            (None, Value::Null) => {}
            (Some(b), want) if !want.is_null() => {
                seen[1] += 1;
                assert_eq!(b.text, want["text"].as_str().unwrap(), "{ctx}");
                let cls = match b.tone {
                    BannerTone::Plain => "",
                    BannerTone::Warn => "warn",
                    BannerTone::Bad => "bad",
                };
                assert_eq!(cls, want["cls"].as_str().unwrap(), "{ctx}");
            }
            (g, w) => panic!("banner {g:?} vs {w} in {ctx}"),
        }
        // Standings / practice.
        match (&got.hud, &c["hud"]) {
            (None, Value::Null) => {}
            (Some(h), want) if !want.is_null() => {
                seen[2] += 1;
                assert_eq!(h.tokens(), toks(want), "{ctx}");
            }
            (g, w) => panic!("hud {g:?} vs {w} in {ctx}"),
        }
        // Item slot.
        match (&got.item, &c["item"]) {
            (None, Value::Null) => {}
            (Some(it), want) if !want.is_null() => {
                seen[3] += 1;
                assert_eq!(it.tokens(), toks(&want["tokens"]), "{ctx}");
                assert_eq!(it.armed, want["armed"].as_bool().unwrap(), "{ctx}");
                assert_eq!(it.shield, want["shield"].as_bool().unwrap(), "{ctx}");
            }
            (g, w) => panic!("item {g:?} vs {w} in {ctx}"),
        }
        // Result board.
        match (&got.board, &c["board"]) {
            (None, Value::Null) => {}
            (Some(b), want) if !want.is_null() => {
                seen[4] += 1;
                assert_eq!(b.tokens(), toks(want), "{ctx}");
            }
            (g, w) => panic!("board {g:?} vs {w} in {ctx}"),
        }
        // Setup panel.
        match (&got.setup, &c["setup"]) {
            (None, Value::Null) => {}
            (Some(s), want) if !want.is_null() => {
                seen[5] += 1;
                assert_eq!(s.tokens(), toks(want), "{ctx}");
            }
            (g, w) => panic!("setup {g:?} vs {w} in {ctx}"),
        }
    }
    // The grid reaches every block, in both of its shapes.
    assert!(seen.iter().all(|n| *n > 40), "{seen:?}");
}

/// UI-83 / SCENE-64: the overlay line, padding included, and the rolling average.
#[test]
fn ui_83_perf_line_matches_record_perf() {
    for c in fixture()["perf"].as_array().unwrap() {
        let avg = rolling_ms(c["avg0"].as_f64().unwrap(), c["frameMs"].as_f64().unwrap());
        assert!((avg - c["avg1"].as_f64().unwrap()).abs() < 1e-12);
        let n = PerfNumbers {
            fps: c["fps"].as_f64().unwrap(),
            ms: avg,
            characters: c["chars"].as_u64().unwrap() as u32,
            textures: c["tex"].as_u64().unwrap() as u32,
            pages: c["pages"].as_u64().unwrap() as u32,
            frames: c["frames"].as_u64().unwrap() as u32,
            drawn: c["drawn"].as_u64().unwrap() as u32,
            total: c["total"].as_u64().unwrap() as u32,
            state: if c["asleep"].as_bool().unwrap() {
                LoopState::Asleep
            } else if c["idleFrames"].as_u64().unwrap() > 6 {
                LoopState::Idle
            } else {
                LoopState::Active
            },
            errors: c["errs"].as_u64().unwrap() as u32,
        };
        assert_eq!(format_line(&n), c["text"].as_str().unwrap(), "{c}");
    }
}
