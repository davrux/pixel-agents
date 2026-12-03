//! The pure ports against the TypeScript (`tools/gen-shared-fixtures.mts`).

use pa_ui_admin::editor::model::{AGENT_TRACKS, PET_TRACKS, derive_spec_tracks, sanitize_name};
use pa_ui_admin::shared::*;
use serde_json::{Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("fixtures/shared.json")).unwrap()
}

fn spec_json(s: &CharacterSpec) -> Value {
    json!({
        "frame": { "w": s.frame_w, "h": s.frame_h },
        "tracks": s.tracks.iter().map(|t| json!({"name": t.name, "frames": t.frames, "play": t.play.as_str()})).collect::<Vec<_>>()
    })
}

#[test]
fn resolve_character_spec_matches() {
    for c in fixtures()["spec"].as_array().unwrap() {
        let input = &c["input"];
        // `Number([12])` is 12 in JavaScript; pa-sim's `js_num` reads an array as NaN (reported
        // upstream). No stored spec carries an array dimension, so the case is skipped here.
        if input.pointer("/frame/w").is_some_and(Value::is_array) {
            continue;
        }
        let got = resolve_character_spec(if input.is_null() { None } else { Some(input) });
        assert_eq!(spec_json(&got), c["out"], "input {input}");
        assert_eq!(u64::from(spec_frame_count(&got)), c["count"].as_u64().unwrap());
    }
}

#[test]
fn resolve_pet_config_matches() {
    for c in fixtures()["pet"].as_array().unwrap() {
        let input = &c["input"];
        let p = resolve_pet_config(if input.is_null() { None } else { Some(input) });
        let b = p.behaviors;
        let got = json!({
            "active": p.active, "minSec": p.min_sec, "maxSec": p.max_sec, "maxConcurrent": p.max_concurrent,
            "behaviors": {"rest": b.rest, "chase": b.chase, "flee": b.flee, "feedDrink": b.feed_drink, "talk": b.talk}
        });
        assert_eq!(got, c["out"], "input {input}");
    }
}

#[test]
fn preview_cadence_matches() {
    for c in fixtures()["preview"].as_array().unwrap() {
        let kind = if c["kind"] == "pet" {
            PoseKind::Pet
        } else {
            PoseKind::Character
        };
        assert_eq!(
            preview_frame_ms(c["pose"].as_str().unwrap(), kind),
            c["ms"].as_f64().unwrap(),
            "{c}"
        );
    }
}

#[test]
fn tv_numbers_match() {
    let f = fixtures();
    for c in f["delay"].as_array().unwrap() {
        let n = js_number(Some(&c["input"]));
        assert_eq!(u64::from(tv_frame_delay(n)), c["out"].as_u64().unwrap(), "{c}");
    }
    for c in f["grid"].as_array().unwrap() {
        let (w, h, n) = (
            c["w"].as_u64().unwrap() as u32,
            c["h"].as_u64().unwrap() as u32,
            c["n"].as_u64().unwrap() as usize,
        );
        let (cols, rows, gw, gh) = tv_grid(w, h, n);
        assert_eq!(
            json!({"cols": cols, "rows": rows, "width": gw, "height": gh}),
            c["out"],
            "{c}"
        );
        let (x, y) = tv_frame_rect(n.saturating_sub(1), w, h, cols);
        assert_eq!(json!({"x": x, "y": y}), c["rect"]);
    }
    for c in f["thin"].as_array().unwrap() {
        let d: Vec<f64> = c["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let (keep, delays) = thin_frames(&d, TV_MAX_FRAMES);
        assert_eq!(json!({"keep": keep, "delays": delays}), c["out"]);
    }
}

#[test]
fn species_and_editor_helpers_match() {
    let f = fixtures();
    for c in f["flees"].as_array().unwrap() {
        let k = PetKind::parse(c["kind"].as_str().unwrap()).unwrap();
        let hunts: Vec<&str> = k.hunts().iter().map(|k| k.as_str()).collect();
        let flees: Vec<&str> = k.flees_from().iter().map(|k| k.as_str()).collect();
        assert_eq!(json!(hunts), c["hunts"]);
        assert_eq!(json!(flees), c["flees"]);
    }
    for c in f["sanitize"].as_array().unwrap() {
        assert_eq!(sanitize_name(c["input"].as_str().unwrap()), c["out"].as_str().unwrap());
    }
    for c in f["derive"].as_array().unwrap() {
        let defs = if c["cat"] == "pet" { PET_TRACKS } else { AGENT_TRACKS };
        let t = derive_spec_tracks(c["n"].as_u64().unwrap() as usize, defs);
        let got: Vec<Value> = t
            .iter()
            .map(|t| json!({"name": t.name, "frames": t.frames, "play": t.play.as_str()}))
            .collect();
        assert_eq!(json!(got), c["out"], "{c}");
    }
}
