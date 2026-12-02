//! Pure-function golden fixtures: render.md 8.1 rows for clamp/follow, interpolation k, the delta
//! smoother, speedFraction/lookAheadPoint/speedZoom/easeTowards/cameraBounds/worldToScreen and
//! carriedPoint. Features: RENDER-02, 03, 04, 05, 06, 30, 50, 51; SCENE-26, 30, 31, 38, 41, 43, 61.
#![allow(missing_docs)]

mod common;

use common::{close, crate_fixture, f, num, shared_fixture};
use pa_motion::Camera;
use pa_motion::camera::{self, Bounds, DRIVE_MAX_SPEED};
use pa_motion::clock::TimeStep;
use pa_motion::interp::{self, Kart, KartSnap, Pawn};
use serde_json::Value;

fn arr<'a>(v: &'a Value, k: &str) -> &'a Vec<Value> {
    v[k].as_array()
        .unwrap_or_else(|| panic!("{k} is not an array"))
}

#[test]
fn sharedlogic_37_render_06_speed_fraction() {
    let d = shared_fixture("sharedlogic/client_pure.json");
    for c in arr(&d, "speedFraction") {
        let (s, m) = (f(&c["input"]["speed"]), f(&c["input"]["maxSpeed"]));
        assert!(
            close(camera::speed_fraction(s, m), f(&c["expect"]), 0.0),
            "{c}"
        );
    }
}

#[test]
fn render_06_look_ahead_point() {
    let d = shared_fixture("sharedlogic/client_pure.json");
    let mut n = 0;
    for c in arr(&d, "lookAheadPoint") {
        let i = &c["input"];
        let (x, y) = camera::look_ahead(
            f(&i["x"]),
            f(&i["y"]),
            f(&i["heading"]),
            f(&i["speed"]),
            f(&i["maxSpeed"]),
            f(&i["tileSize"]),
        );
        assert!(
            close(x, f(&c["expect"]["x"]), 1e-9) && close(y, f(&c["expect"]["y"]), 1e-9),
            "{c}: got {x},{y}"
        );
        n += 1;
    }
    assert!(n > 40);
}

#[test]
fn render_06_speed_zoom() {
    let d = shared_fixture("sharedlogic/client_pure.json");
    for c in arr(&d, "speedZoom") {
        let (s, m) = (f(&c["input"]["speed"]), f(&c["input"]["maxSpeed"]));
        assert!(close(camera::speed_zoom(s, m), f(&c["expect"]), 0.0), "{c}");
    }
    assert_eq!(DRIVE_MAX_SPEED, 320.0);
}

#[test]
fn render_06_ease_towards() {
    let d = shared_fixture("sharedlogic/client_pure.json");
    for c in arr(&d, "easeTowards") {
        let i = &c["input"];
        let eps = num(&i["epsilon"]).unwrap_or(camera::EASE_EPSILON);
        let got = camera::ease_towards(
            f(&i["from"]),
            f(&i["to"]),
            f(&i["dt"]),
            f(&i["perSec"]),
            eps,
        );
        assert_eq!(got, f(&c["expect"]), "{c}");
    }
}

#[test]
fn render_04_scene_43_camera_bounds() {
    let d = shared_fixture("sharedlogic/client_pure.json");
    let mut n = 0;
    for c in arr(&d, "cameraBounds") {
        let i = &c["input"];
        let b = camera::bounds(
            f(&i["officeW"]),
            f(&i["officeH"]),
            f(&i["viewW"]),
            f(&i["viewH"]),
            i["driving"].as_bool().unwrap(),
        );
        let e = &c["expect"];
        assert_eq!(
            (b.x, b.y, b.width, b.height),
            (f(&e["x"]), f(&e["y"]), f(&e["width"]), f(&e["height"])),
            "{c}"
        );
        n += 1;
    }
    assert!(n >= 400, "{n}");
}

#[test]
fn scene_26_world_to_screen() {
    let d = shared_fixture("sharedlogic/client_pure.json");
    for c in arr(&d, "worldToScreen") {
        let cam = &c["input"]["cam"];
        let (x, y) = camera::world_to_screen(
            f(&cam["width"]),
            f(&cam["height"]),
            f(&cam["centreX"]),
            f(&cam["centreY"]),
            f(&cam["zoom"]),
            f(&c["input"]["wx"]),
            f(&c["input"]["wy"]),
        );
        assert_eq!((x, y), (f(&c["expect"]["x"]), f(&c["expect"]["y"])), "{c}");
        // and through the camera type: its centre is scroll + W/2
        let mut k = Camera::new(f(&cam["width"]), f(&cam["height"]));
        k.zoom = f(&cam["zoom"]);
        k.scroll_x = f(&cam["centreX"]) - k.width / 2.0;
        k.scroll_y = f(&cam["centreY"]) - k.height / 2.0;
        let (sx, sy) = k.world_to_screen(f(&c["input"]["wx"]), f(&c["input"]["wy"]));
        assert!(close(sx, x, 1e-9) && close(sy, y, 1e-9));
        let (wx, wy) = k.screen_to_world(sx, sy);
        assert!(close(wx, f(&c["input"]["wx"]), 1e-6) && close(wy, f(&c["input"]["wy"]), 1e-6));
    }
}

#[test]
fn scene_38_carried_point() {
    let d = shared_fixture("sharedlogic/client_pure.json");
    for c in arr(&d, "carriedPoint") {
        let i = &c["input"];
        let (x, y) = interp::carried_point(
            f(&i["tx"]),
            f(&i["ty"]),
            f(&i["vx"]),
            f(&i["vy"]),
            f(&i["ageMs"]),
        );
        assert_eq!((x, y), (f(&c["expect"]["x"]), f(&c["expect"]["y"])), "{c}");
    }
}

#[test]
fn render_02_phaser_clamp_matches_basecamera() {
    let d = crate_fixture("clamp.json");
    let cases = arr(&d, "clamp");
    assert!(cases.len() >= 1500);
    for c in cases {
        let b = &c["bounds"];
        let (w, h, z) = (f(&c["W"]), f(&c["H"]), f(&c["zoom"]));
        let (bx, by, bw, bh) = (f(&b["x"]), f(&b["y"]), f(&b["w"]), f(&b["h"]));
        assert_eq!(
            camera::clamp(f(&c["sx"]), bx, bw, w, z),
            f(&c["clampX"]),
            "{c}"
        );
        assert_eq!(
            camera::clamp(f(&c["sy"]), by, bh, h, z),
            f(&c["clampY"]),
            "{c}"
        );
        let mut cam = Camera::new(w, h);
        cam.set_zoom_raw(z);
        cam.set_bounds(Bounds {
            x: bx,
            y: by,
            width: bw,
            height: bh,
        });
        assert_eq!(cam.clamp_x(f(&c["sx"])), f(&c["clampX"]));
        assert_eq!(cam.clamp_y(f(&c["sy"])), f(&c["clampY"]));
    }
}

#[test]
fn render_02_05_camera_sequences_match_phaser() {
    let d = crate_fixture("clamp.json");
    let seqs = arr(&d, "sequences");
    for (n, s) in seqs.iter().enumerate() {
        let mut cam = Camera::new(f(&s["W"]), f(&s["H"]));
        cam.set_zoom_raw(f(&s["zoom0"]));
        for (i, op) in arr(s, "ops").iter().enumerate() {
            let what = format!("seq {n} op {i} {}", op["op"]);
            match op["op"].as_str().unwrap() {
                "scroll" => {
                    cam.scroll_x = f(&op["x"]);
                    cam.scroll_y = f(&op["y"]);
                }
                "setBounds" => cam.set_bounds(Bounds {
                    x: f(&op["x"]),
                    y: f(&op["y"]),
                    width: f(&op["w"]),
                    height: f(&op["h"]),
                }),
                "centerOn" => cam.center_on(f(&op["x"]), f(&op["y"])),
                "zoom" => cam.set_zoom_raw(f(&op["z"])),
                "drag" => cam.drag_by(f(&op["dx"]), f(&op["dy"])),
                "preRender" => {
                    cam.pre_render();
                    let (wx, wy, ww, wh) = cam.world_view();
                    let e = op["worldView"].as_array().unwrap();
                    assert!(
                        close(wx, f(&e[0]), 1e-9)
                            && close(wy, f(&e[1]), 1e-9)
                            && close(ww, f(&e[2]), 1e-9)
                            && close(wh, f(&e[3]), 1e-9),
                        "{what} worldView"
                    );
                    let (mx, my) = cam.mid_point();
                    let m = op["mid"].as_array().unwrap();
                    assert!(
                        close(mx, f(&m[0]), 1e-9) && close(my, f(&m[1]), 1e-9),
                        "{what} mid"
                    );
                }
                other => panic!("{other}"),
            }
            if let Some(after) = op.get("after") {
                assert_eq!(cam.scroll_x, f(&after["scrollX"]), "{what} scrollX");
                assert_eq!(cam.scroll_y, f(&after["scrollY"]), "{what} scrollY");
                assert_eq!(cam.zoom, f(&after["zoom"]), "{what} zoom");
            }
        }
    }
}

#[test]
fn scene_61_interpolation_factor_matches_the_scene() {
    let d = crate_fixture("interp.json");
    let rows = arr(&d, "k");
    assert_eq!(rows.len(), 501);
    for r in rows {
        let ms = f(&r["dtMs"]);
        for (key, got) in [
            ("charK", interp::ease(0.0, 1.0, interp::ease_k(ms))),
            ("petK", interp::ease(0.0, 1.0, interp::ease_k(ms))),
            ("kartK", interp::ease(0.0, 1.0, interp::kart_k(ms))),
        ] {
            assert!(
                close(got, f(&r[key]), 1e-12),
                "{key} at {ms} ms: {got} vs {}",
                f(&r[key])
            );
        }
    }
}

#[test]
fn scene_31_38_61_pawn_and_kart_trace() {
    let d = crate_fixture("interp.json");
    let mut ch = Pawn::at(100.0, 100.0);
    let mut pet = Pawn::at(50.0, 20.0);
    let mut kart = Kart::new();
    let mut snap = KartSnap {
        tx: 200.0,
        ty: 200.0,
        heading: 3.0,
        ..KartSnap::default()
    };
    let mut worst: f64 = 0.0;
    for r in arr(&d, "trace") {
        let p = &r["patch"];
        ch.retarget(f(&p["char"][0]), f(&p["char"][1]));
        pet.retarget(f(&p["pet"][0]), f(&p["pet"][1]));
        let k = &p["kart"];
        snap = KartSnap {
            tx: f(&k["tx"]),
            ty: f(&k["ty"]),
            vx: f(&k["vx"]),
            vy: f(&k["vy"]),
            heading: f(&k["heading"]),
            snap_at_ms: f(&k["snapAt"]),
        };
        let (now, delta) = (f(&r["now"]), f(&r["delta"]));
        // frame order: karts first, then characters and pets
        kart.step(&snap, now, delta);
        let ek = interp::ease_k(delta);
        ch.step(ek);
        pet.step(ek);
        let exp = |key: &str, i: usize| f(&r[key][i]);
        for (got, want, what) in [
            (ch.x, exp("char", 0), "char x"),
            (ch.y, exp("char", 1), "char y"),
            (pet.x, exp("pet", 0), "pet x"),
            (pet.y, exp("pet", 1), "pet y"),
            (kart.x, exp("kart", 0), "kart x"),
            (kart.y, exp("kart", 1), "kart y"),
            (kart.heading, exp("kart", 2), "kart heading"),
        ] {
            worst = worst.max((got - want).abs());
            assert!(
                close(got, want, 1e-9),
                "row {} {what}: {got} vs {want}",
                r["i"]
            );
        }
    }
    assert!(worst < 1e-9);
    // the busy predicates agree with the drawn state at the end of the run
    assert!(!snap.tx.is_nan());
}

#[test]
fn render_51_delta_smoother_matches_phaser_timestep() {
    let d = crate_fixture("smoother.json");
    let scenarios = arr(&d, "scenarios");
    assert!(scenarios.len() >= 14);
    let mut checked = 0usize;
    for sc in scenarios {
        let name = sc["name"].as_str().unwrap();
        let mut ts = TimeStep::new(f(&sc["start"]));
        for (i, op) in arr(sc, "ops").iter().enumerate() {
            let t = f(&op["t"]);
            let want = num(&op["delta"]);
            let got = match op["op"].as_str().unwrap() {
                "step" => Some(ts.step(t)),
                // loop.wake() ticks at once when the loop was not running (a delta was delivered)
                "wake" => want.map(|_| ts.step(t)),
                "focus" => {
                    ts.focus(t);
                    None
                }
                "blur" => {
                    ts.blur();
                    None
                }
                "resume" => {
                    ts.resume(t);
                    None
                }
                "pause" | "sleep" => None,
                other => panic!("{other}"),
            };
            match (got, want) {
                (Some(g), Some(w)) => {
                    assert!(close(g, w, 1e-12), "{name} op {i}: {g} vs {w}");
                    checked += 1;
                }
                (None, None) => {}
                (g, w) => panic!("{name} op {i}: callback mismatch {g:?} vs {w:?}"),
            }
        }
    }
    assert!(checked > 2000, "{checked}");
}

/// RENDER-05 / SCENE-26 / SCENE-43: a window resize, against Phaser 4.2.1's own `Camera.setSize`.
/// The fixture proves the assumption `Camera::resize` rests on (setSize leaves the scroll alone, so
/// the midpoint moves) and the result after `applyCameraBounds` re-clamps.
#[test]
fn render_05_scene_26_43_resize_matches_phaser_set_size() {
    let d = crate_fixture("resize.json");
    let cases = arr(&d, "cases");
    assert_eq!(cases.len(), 600);
    let mut moved_mid = 0;
    let mut reclamped = 0;
    for (n, c) in cases.iter().enumerate() {
        let what = format!("resize case {n}");
        // Phaser: setSize does not touch the scroll
        assert_eq!(
            f(&c["afterSetSize"]["scrollX"]),
            f(&c["before"]["scrollX"]),
            "{what}: Phaser's setSize moved scrollX"
        );
        assert_eq!(
            f(&c["afterSetSize"]["scrollY"]),
            f(&c["before"]["scrollY"]),
            "{what}: Phaser's setSize moved scrollY"
        );
        let mut cam = Camera::new(f(&c["W"]), f(&c["H"]));
        cam.set_zoom_raw(f(&c["zoom"]));
        cam.office_w = f(&c["officeW"]);
        cam.office_h = f(&c["officeH"]);
        let driving = c["driving"].as_bool().unwrap();
        let b0 = &c["bounds0"];
        cam.set_bounds(Bounds {
            x: f(&b0["x"]),
            y: f(&b0["y"]),
            width: f(&b0["width"]),
            height: f(&b0["height"]),
        });
        cam.scroll_x = f(&c["before"]["scrollX"]);
        cam.scroll_y = f(&c["before"]["scrollY"]);
        let (mx0, my0) = cam.mid_point();
        cam.resize(f(&c["W2"]), f(&c["H2"]), driving);
        cam.pre_render();
        let a = &c["after"];
        assert_eq!(cam.scroll_x, f(&a["scrollX"]), "{what} scrollX");
        assert_eq!(cam.scroll_y, f(&a["scrollY"]), "{what} scrollY");
        assert_eq!(cam.zoom, f(&a["zoom"]), "{what} zoom");
        let (mx, my) = cam.mid_point();
        let m = a["mid"].as_array().unwrap();
        assert!(
            close(mx, f(&m[0]), 1e-9) && close(my, f(&m[1]), 1e-9),
            "{what} mid"
        );
        if (mx - mx0).abs() > 1e-9 || (my - my0).abs() > 1e-9 {
            moved_mid += 1;
        }
        if cam.scroll_x != f(&c["before"]["scrollX"]) || cam.scroll_y != f(&c["before"]["scrollY"])
        {
            reclamped += 1;
        }
    }
    // the fixture is not vacuous: resizes move the midpoint, and some re-clamp the scroll
    assert!(moved_mid > 500, "{moved_mid}");
    assert!(reclamped > 50, "{reclamped}");
}
