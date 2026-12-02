//! scene.md fixture 5: character and kart hit tests over grids of world points, and the kart
//! prompt's choice, recorded from `OfficeScene.hitTest`, `kartHitTest` and `updateKartPrompt`
//! run from their own source (SCENE-33, SCENE-39, SCENE-40).
#![allow(missing_docs)]

mod common;

use common::*;
use pa_scene::KART_PROMPT_TEXT;
use serde_json::{Value, json};

#[test]
fn scene_33_character_hit_test_matches_over_every_point() {
    let fx = load(&local_fixtures().join("hit.json"));
    let sc = json!({"map": "uponu", "view": fx["view"], "me": 2000001, "chars": fx["chars"], "skins": fx["skins"]});
    let w = make_world(&sc);
    let want: std::collections::HashMap<(i64, i64), i64> = fx["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| {
            (
                (h[0].as_i64().unwrap(), h[1].as_i64().unwrap()),
                h[2].as_i64().unwrap(),
            )
        })
        .collect();
    let mut n = 0;
    for wy in 250..=460 {
        for wx in 280..=640 {
            let got = w
                .scene
                .hit_test(f64::from(wx), f64::from(wy))
                .map(i64::from);
            assert_eq!(
                got,
                want.get(&(i64::from(wx), i64::from(wy))).copied(),
                "({wx}, {wy})"
            );
            n += 1;
        }
    }
    assert!(n > 70_000 && !want.is_empty());
    // the front-most (greatest y) wins; on a tie the first inserted keeps it
    assert_eq!(
        w.scene.hit_test(310.0, 296.0),
        Some(2),
        "a typing character sits 6 px lower"
    );
}

#[test]
fn scene_39_kart_hit_test_matches_and_only_my_free_karts_answer() {
    let fx = load(&local_fixtures().join("hit.json"));
    let sc = json!({"map": "raceway", "view": fx["view"], "me": 2000001, "karts": fx["karts"], "skins": fx["skins"]});
    let w = make_world(&sc);
    let want: std::collections::HashMap<(i64, i64), i64> = fx["khits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| {
            (
                (h[0].as_i64().unwrap(), h[1].as_i64().unwrap()),
                h[2].as_i64().unwrap(),
            )
        })
        .collect();
    for wy in 860..=940 {
        for wx in 40..=660 {
            let got = w
                .scene
                .kart_hit_test(f64::from(wx), f64::from(wy))
                .map(i64::from);
            assert_eq!(
                got,
                want.get(&(i64::from(wx), i64::from(wy))).copied(),
                "({wx}, {wy})"
            );
        }
    }
    assert!(!want.is_empty());
}

#[test]
fn scene_40_kart_prompt_picks_the_last_of_equal_distances_and_never_while_driving() {
    let fx = load(&local_fixtures().join("hit.json"));
    for case in fx["prompts"].as_array().unwrap() {
        let me = case["me"].as_i64();
        let chars: Vec<Value> = me
            .map(|m| vec![json!({"id": m, "x": case["mx"], "y": case["my"], "skin": "char_0"})])
            .unwrap_or_default();
        let mut karts: Vec<Value> = case["karts"].as_array().unwrap().clone();
        if case["driving"].as_bool().unwrap_or(false) {
            karts[0]["driver"] = json!(me);
        }
        let sc = json!({"map": "raceway", "view": fx["view"], "me": me, "chars": chars, "karts": karts, "skins": fx["skins"]});
        let mut w = make_world(&sc);
        pre(&mut w.scene, 16.0);
        let got = w.scene.view().overlays.kart_prompt.clone();
        match (&got, case["prompt"].as_object()) {
            (None, None) => {}
            (Some(p), Some(want)) => {
                assert_eq!(p.text, want["text"].as_str().unwrap());
                assert_eq!(p.text, KART_PROMPT_TEXT);
                assert_eq!(
                    format!("{}px", p.screen.0),
                    want["left"].as_str().unwrap(),
                    "{case}"
                );
                assert_eq!(
                    format!("{}px", p.screen.1),
                    want["top"].as_str().unwrap(),
                    "{case}"
                );
            }
            _ => panic!("prompt {got:?} != {:?} for {case}", case["prompt"]),
        }
    }
}
