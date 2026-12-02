//! What a build costs on the real maps. The budget (ARCHITECTURE.md 4.3) is 0.10 ms for the
//! dynamic list of a world-only frame at 2560x1440 in a release build; these tests run in the
//! test profile (this crate at opt-level 0), so the bounds are generous and the numbers are
//! printed, not asserted tightly.
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use std::time::Instant;

use common::real::load_world;
use common::*;
use pa_render::DisplayList;

fn min_of<F: FnMut()>(n: usize, mut f: F) -> f64 {
    (0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e6
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_steady_frame_of_uponu_builds_without_touching_the_statics() {
    let u = load_world("inputs/layout-uponu.json");
    let mut text = text_system();
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    let cam = camera(1.5, 0.0, 0.0);
    let mut out = DisplayList::default();
    let first = Instant::now();
    draw.build_into(&u.view, &u.art, &mut text, &cam, &clocks(0.0), &mut out);
    let first_us = first.elapsed().as_secs_f64() * 1e6;
    let statics = out.statics.len();
    let steady = min_of(200, || {
        let n = draw.build_into(&u.view, &u.art, &mut text, &cam, &clocks(16.0), &mut out);
        assert!(!n.statics_changed);
    });
    eprintln!(
        "uponu: first build (statics {statics}, furniture {}) {first_us:.0} us, steady {steady:.0} us",
        out.sorted.len()
    );
    assert!(steady < 3000.0, "{steady} us");
}

#[test]
fn the_static_layer_of_a_big_circuit_rebuilds_in_milliseconds() {
    let u = load_world("inputs/layout-monza.json");
    let mut text = text_system();
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    let cam = camera(1.0, 0.0, 0.0);
    let mut out = DisplayList::default();
    let t = Instant::now();
    draw.build_into(&u.view, &u.art, &mut text, &cam, &clocks(0.0), &mut out);
    let first_ms = t.elapsed().as_secs_f64() * 1e3;
    let steady = min_of(100, || {
        draw.build_into(&u.view, &u.art, &mut text, &cam, &clocks(16.0), &mut out);
    });
    eprintln!(
        "monza: {} cells, {} statics, first build {first_ms:.1} ms, steady {steady:.0} us",
        u.view.layout.as_ref().unwrap().cell_count(),
        out.statics.len()
    );
    assert!(first_ms < 2000.0);
    assert!(steady < 3000.0, "{steady} us");
}

/// A populated uponu: twelve agents (some typing, one warping, one with a bubble and a marker), six pets and a
/// television. The dynamic list is what a world-only frame pays for, and it is the number the budget names.
#[test]
fn a_populated_uponu_frame_builds_within_the_dynamic_list_budget() {
    let mut u = load_world("inputs/layout-uponu.json");
    common::script::register_pawn_art(&u.art, &mut u.view);
    let mut chars = Vec::new();
    for i in 0..12 {
        chars.push(serde_json::json!({
            "id": i + 1, "x": 120 + i * 40, "y": 300 + (i % 3) * 40, "dir": i % 4,
            "state": if i % 2 == 0 { "type" } else { "idle" },
            "pose": if i % 2 == 0 { "typing" } else { "idle" },
            "frame": i % 2, "skin": format!("char_{}", i % 7),
            "afk": i == 3, "bubbleType": if i == 5 { "waiting" } else { "" }, "bubbleTimer": 5,
            "matrixEffect": if i == 7 { "spawn" } else { "" }, "matrixEffectTimer": 0.3, "warpStyle": "phoenix",
        }));
    }
    let mut pets = Vec::new();
    for i in 0..6 {
        let kind = ["dog", "cat", "bird"][i % 3];
        pets.push(serde_json::json!({ "id": 100 + i, "x": 200 + i * 30, "y": 500, "kind": kind, "state": "wander", "frame": i % 3 }));
    }
    common::script::apply(
        &mut u.view,
        &serde_json::json!({ "chars": chars, "pets": pets }),
    );
    let mut text = text_system();
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    let cam = pa_render::Camera {
        scroll_x: -900.0,
        scroll_y: -300.0,
        zoom: 1.5,
        width: 2560,
        height: 1440,
    };
    let mut out = DisplayList::default();
    draw.build_into(&u.view, &u.art, &mut text, &cam, &clocks(0.0), &mut out);
    let mut t = 1.0;
    let steady = min_of(300, || {
        t += 16.0;
        draw.build_into(&u.view, &u.art, &mut text, &cam, &clocks(t), &mut out);
    });
    eprintln!(
        "populated uponu at 2560x1440: dynamic list {} sprites, steady {steady:.1} us per build",
        out.sorted.len()
    );
    // The 0.10 ms budget is for an optimised build; this profile is opt-level 0.
    let bound = if cfg!(debug_assertions) {
        3000.0
    } else {
        100.0
    };
    assert!(steady < bound, "{steady} us against {bound}");
}
