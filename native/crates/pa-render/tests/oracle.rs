//! The pure parts of pa-render against fixtures generated from Phaser 4.2.1 and the TypeScript
//! (`native/oracle/pa-render/gen.sh`): projection and vertex rounding (RENDER-07), the quantised
//! cull (RENDER-26), and the display-list order (RENDER-25).

use pa_render::cull::{Culler, cull_key};
use pa_render::project::{WorldView, js_round, project_sprite};
use pa_render::{
    Camera, PageId, Sprite, SpriteFlags, SpriteKind, TexRef, phaser_stable_sort, sort_display,
};
use serde_json::Value;

fn load(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture {path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

/// A JSON number, or the fixtures' tagged form of what JSON cannot say (`-0`, NaN, infinities).
fn f(v: &Value) -> f64 {
    if let Some(x) = v.as_f64() {
        return x;
    }
    match v.get("$num").and_then(Value::as_str) {
        Some("-0") => -0.0,
        Some("NaN") => f64::NAN,
        Some("Infinity") => f64::INFINITY,
        Some("-Infinity") => f64::NEG_INFINITY,
        _ => panic!("not a number: {v}"),
    }
}
fn f32s(v: &Value) -> Vec<f32> {
    v.as_array().unwrap().iter().map(|x| f(x) as f32).collect()
}

fn camera_of(c: &Value) -> Camera {
    Camera {
        scroll_x: f(&c["scrollX"]),
        scroll_y: f(&c["scrollY"]),
        zoom: f(&c["zoom"]),
        width: f(&c["width"]) as u32,
        height: f(&c["height"]) as u32,
    }
}

fn sprite_of(case: &Value) -> Sprite {
    let w = case["world"].as_array().unwrap();
    let corner = |i: usize| {
        let p = f32s(&w[i]);
        [p[0], p[1]]
    };
    let src = f32s(&case["src"]);
    let flags = &case["sprite"];
    Sprite {
        tex: TexRef::Page(PageId(0)),
        src: [src[0], src[1], src[2], src[3]],
        quad: [corner(0), corner(1), corner(2), corner(3)],
        depth: 0.0,
        kind: SpriteKind::Furniture,
        id: 0,
        tint: [1.0; 3],
        alpha: 1.0,
        flags: SpriteFlags {
            flip_x: flags["flipX"].as_bool().unwrap(),
            flip_y: flags["flipY"].as_bool().unwrap(),
            ..SpriteFlags::default()
        },
    }
}

/// Phaser's quad is in local vertex order [TL, BL, BR, TR]; compare as an unordered set of corners.
fn corners_of_phaser(q: &[f32]) -> Vec<(f32, f32)> {
    let mut v: Vec<(f32, f32)> = (0..4).map(|i| (q[2 * i], q[2 * i + 1])).collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v
}

#[test]
fn render_07_view_matrix_is_phasers_bit_for_bit() {
    let fx = load("project.json");
    let mut n = 0;
    for case in fx["cases"].as_array().unwrap() {
        let cam = camera_of(&case["cam"]);
        let want = f32s(&case["view"]);
        let got = cam.view_matrix().0;
        for i in 0..6 {
            assert_eq!(
                got[i].to_bits() & 0x7fff_ffff == 0,
                want[i].to_bits() & 0x7fff_ffff == 0,
                "zero-ness {i}: {case}"
            );
            if want[i] != 0.0 {
                assert_eq!(
                    got[i].to_bits(),
                    want[i].to_bits(),
                    "view[{i}] of {}",
                    case["cam"]
                );
            }
        }
        n += 1;
    }
    assert!(n > 500);
}

#[test]
fn render_07_quads_and_vertex_rounding_match_phaser() {
    let fx = load("project.json");
    let (mut rounded_cases, mut free_cases, mut skipped_boundary) = (0, 0, 0);
    for case in fx["cases"].as_array().unwrap() {
        let cam = camera_of(&case["cam"]);
        let sprite = sprite_of(case);
        let got = project_sprite(&sprite, &cam.view_matrix());
        let want_rounded = case["rounded"].as_bool().unwrap();
        let pre = f32s(&case["preRound"]);
        let want = f32s(&case["quad"]);
        // Whether the sprite gets snapped is decided by the camera's and the sprite's linear parts:
        // the native side derives it from the quad and must agree with Phaser's `onlyTranslate`.
        let translation = cam.view_matrix().is_translation()
            && pa_render::project::sprite_is_translation(&sprite);
        assert_eq!(translation, want_rounded, "snap decision: {case}");
        let mut got_pts: Vec<(f32, f32)> = got.iter().map(|c| (c[0], c[1])).collect();
        got_pts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let want_pts = corners_of_phaser(&want);
        if want_rounded {
            rounded_cases += 1;
            // A corner EXACTLY on a .5 boundary must match (both sides round it up, like JS). Skip only the
            // (rare) case where one sits within a hair of it without being on it: there the
            // world corners (f32, derived by the producer) and Phaser's matrix chain can round
            // either way by one ulp before the rounding. Everything else must be exact.
            let near_half = pre.iter().any(|v| {
                let d = ((f64::from(*v) - f64::from(*v).floor()) - 0.5).abs();
                d > 0.0 && d < 1e-3
            });
            if near_half {
                skipped_boundary += 1;
                continue;
            }
            assert_eq!(got_pts, want_pts, "rounded quad: {case}");
            for (x, y) in &got_pts {
                assert_eq!(x.fract(), 0.0);
                assert_eq!(y.fract(), 0.0);
            }
        } else {
            free_cases += 1;
            for (g, w) in got_pts.iter().zip(want_pts.iter()) {
                let tol = 2e-3_f32.max(w.0.abs().max(w.1.abs()) * 2e-6);
                assert!(
                    (g.0 - w.0).abs() <= tol && (g.1 - w.1).abs() <= tol,
                    "free quad {g:?} vs {w:?}: {case}"
                );
            }
        }
    }
    assert!(
        rounded_cases > 100 && free_cases > 100,
        "{rounded_cases} {free_cases}"
    );
    assert!(
        skipped_boundary * 20 < rounded_cases,
        "too many boundary skips: {skipped_boundary}"
    );
}

#[test]
fn render_07_half_boundaries_round_up_like_js() {
    // The explicit boundary cases of the fixture (screen coordinate exactly .5): none may be skipped.
    let fx = load("project.json");
    let cases = fx["cases"].as_array().unwrap();
    for case in &cases[cases.len() - 16..] {
        let cam = camera_of(&case["cam"]);
        let sprite = sprite_of(case);
        let got = project_sprite(&sprite, &cam.view_matrix());
        let want = f32s(&case["quad"]);
        let mut got_pts: Vec<(f32, f32)> = got.iter().map(|c| (c[0], c[1])).collect();
        got_pts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(got_pts, corners_of_phaser(&want), "{case}");
    }
    assert_eq!(js_round(-0.5), 0.0);
    assert_eq!(js_round(699.5), 700.0);
}

#[test]
fn render_26_cull_matches_cull_statics() {
    let fx = load("cull.json");
    let mut recomputes = 0;
    let mut holds = 0;
    for case in fx["cases"].as_array().unwrap() {
        let flat = f32s(&case["boxes"]);
        let boxes: Vec<[f32; 4]> = flat.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        let mut culler = Culler::new();
        culler.reset(boxes.len());
        let steps = case["steps"].as_array().unwrap();
        let expect = case["expect"].as_array().unwrap();
        for (step, want) in steps.iter().zip(expect) {
            let view = WorldView {
                x: f(&step["x"]),
                y: f(&step["y"]),
                width: f(&step["w"]),
                height: f(&step["h"]),
            };
            let key = cull_key(&view);
            let key_text = format!("{},{},{},{}", key[0], key[1], key[2], key[3]);
            assert_eq!(key_text, want["key"].as_str().unwrap(), "key");
            let recomputed = culler.update(&view, &boxes);
            if want["recomputed"].as_bool().unwrap() {
                recomputes += 1;
            } else {
                holds += 1;
            }
            // The TS compares `culledView` strings; with no boxes there is nothing to flag but the key rule holds.
            assert_eq!(
                recomputed,
                want["recomputed"].as_bool().unwrap(),
                "recompute decision at {step}"
            );
            let flags: String = culler
                .flags()
                .iter()
                .map(|b| if *b { '1' } else { '0' })
                .collect();
            assert_eq!(
                flags,
                want["visible"].as_str().unwrap(),
                "visible flags at {step}"
            );
            assert_eq!(f64::from(culler.drawn()), f(&want["drawn"]), "drawn count");
        }
    }
    assert!(
        recomputes > 100 && holds > 20,
        "{recomputes} recomputes, {holds} holds"
    );
}

fn sprite(id: u64, kind: SpriteKind, depth: f64) -> Sprite {
    Sprite {
        tex: TexRef::Page(PageId(0)),
        src: [0.0; 4],
        quad: [[0.0; 2]; 4],
        depth,
        kind,
        id,
        tint: [1.0; 3],
        alpha: 1.0,
        flags: SpriteFlags::default(),
    }
}

#[test]
fn render_25_phaser_stable_sort_replays_the_scripted_move_sequence() {
    let fx = load("sort.json");
    let h = &fx["history"];
    let mut list: Vec<(u64, f64)> = h["initial"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| (f(&o["id"]) as u64, f(&o["depth"])))
        .collect();
    let frames = h["frames"].as_array().unwrap();
    for (n, frame) in frames.iter().enumerate() {
        for m in frame["moves"].as_array().unwrap() {
            let (id, depth) = (f(&m[0]) as u64, f(&m[1]));
            list.iter_mut().find(|o| o.0 == id).unwrap().1 = depth;
        }
        phaser_stable_sort(&mut list, |o| o.1);
        let got: Vec<u64> = list.iter().map(|o| o.0).collect();
        let want: Vec<u64> = frame["order"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| f(x) as u64)
            .collect();
        assert_eq!(got, want, "frame {n}");
    }
    // The point of the replay: ties really are history-dependent (otherwise the test proves nothing).
    let last: Vec<u64> = list.iter().map(|o| o.0).collect();
    let mut by_id = last.clone();
    by_id.sort_by(|a, b| {
        let da = list.iter().find(|o| o.0 == *a).unwrap().1;
        let db = list.iter().find(|o| o.0 == *b).unwrap().1;
        da.partial_cmp(&db).unwrap().then(a.cmp(b))
    });
    assert_ne!(
        last, by_id,
        "the scripted sequence never produced a history-dependent tie"
    );
}

#[test]
fn render_25_statics_ties_are_creation_order_under_kind_then_id() {
    let fx = load("sort.json");
    let s = &fx["statics"];
    let kinds = fx["meta"]["kinds"].as_array().unwrap();
    let kind_of = |name: &str| match kinds.iter().position(|k| k == name).unwrap() {
        0 => SpriteKind::Ground,
        1 => SpriteKind::Decal,
        2 => SpriteKind::Image,
        3 => SpriteKind::Wall,
        _ => SpriteKind::Label,
    };
    let mut items: Vec<Sprite> = s["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            sprite(
                f(&o["id"]) as u64,
                kind_of(o["kind"].as_str().unwrap()),
                f(&o["depth"]),
            )
        })
        .collect();
    // Scramble the input: the deterministic order must not depend on it.
    items.reverse();
    sort_display(&mut items);
    let got: Vec<u64> = items.iter().map(|x| x.id).collect();
    let want: Vec<u64> = s["expect"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| f(x) as u64)
        .collect();
    assert_eq!(got, want);
}

#[test]
fn render_01_world_to_screen_matches_the_recorded_fixture() {
    let path = format!(
        "{}/../../fixtures/sharedlogic/client_pure.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let cases = v["worldToScreen"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let cam = &c["input"]["cam"];
        let (w, h) = (f(&cam["width"]), f(&cam["height"]));
        let camera = Camera {
            scroll_x: f(&cam["centreX"]) - w / 2.0,
            scroll_y: f(&cam["centreY"]) - h / 2.0,
            zoom: f(&cam["zoom"]),
            width: w as u32,
            height: h as u32,
        };
        let (x, y) = camera.world_to_screen(f(&c["input"]["wx"]), f(&c["input"]["wy"]));
        assert_eq!((x, y), (f(&c["expect"]["x"]), f(&c["expect"]["y"])), "{c}");
    }
}
