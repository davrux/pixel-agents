//! scene.md fixtures 3, 4, 5 and 10: scripted pointer, wheel and key sequences recorded from the
//! TypeScript scene (`native/oracle/pa-scene/gen.sh`: OfficeScene's own `setupInput` and
//! `setupKeyboardMovement` closures, run from their source against the real Phaser camera) must
//! produce the same room messages, in the same order with the same payloads, and leave the same
//! selection, hover, camera and detach state after every event.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_scene::{DialogRequest, FocusState, InputEvent, Mods, Scene, SceneIntent};
use serde_json::Value;

fn as_input(ev: &Value) -> Option<InputEvent> {
    let f = |k: &str| ev[k].as_f64().unwrap_or(0.0);
    let button = ev["button"].as_u64().unwrap_or(0) as u8;
    Some(match ev["kind"].as_str().unwrap() {
        "down" => InputEvent::PointerDown {
            x: f("x"),
            y: f("y"),
            button,
        },
        "move" => InputEvent::PointerMove {
            x: f("x"),
            y: f("y"),
        },
        "up" => InputEvent::PointerUp {
            x: f("x"),
            y: f("y"),
            button,
            click_count: ev["detail"].as_u64().unwrap_or(0) as u32,
        },
        "wheel" => InputEvent::Wheel {
            x: f("x"),
            y: f("y"),
            dx: 0.0,
            dy: f("dy"),
        },
        "keydown" => InputEvent::KeyDown {
            code: ev["code"].as_str().unwrap().to_owned(),
            repeat: ev["repeat"].as_bool().unwrap_or(false),
            mods: Mods {
                ctrl: ev["ctrl"].as_bool().unwrap_or(false),
                meta: ev["meta"].as_bool().unwrap_or(false),
                alt: ev["alt"].as_bool().unwrap_or(false),
                shift: false,
            },
        },
        "keyup" => InputEvent::KeyUp(ev["code"].as_str().unwrap().to_owned()),
        "blur" => InputEvent::Blur,
        _ => return None,
    })
}

/// Follows a `Join the conference?` confirmation the way the harness's `confirmDialog` does.
fn settle(scene: &mut Scene, intents: Vec<SceneIntent>) -> Vec<SceneIntent> {
    let mut all = Vec::new();
    for i in intents {
        if let SceneIntent::Open(DialogRequest::ConfirmConference { col, row, name, .. }) = &i {
            all.extend(scene.confirm_conference(*col, *row, name.clone()));
        }
        all.push(i);
    }
    all
}

#[test]
fn scene_20_to_25_scripted_input_matches_the_typescript_scene() {
    let fx = load(&local_fixtures().join("input.json"));
    let mut checked_events = 0usize;
    let mut checked_sends = 0usize;
    for sc in fx["scenarios"].as_array().unwrap() {
        let name = sc["name"].as_str().unwrap();
        let mut w = make_world(sc);
        w.scene.set_focus(FocusState {
            arcade_open: sc["arcadeOpen"].as_bool().unwrap_or(false),
            ..Default::default()
        });
        for (i, (ev, step)) in sc["events"]
            .as_array()
            .unwrap()
            .iter()
            .zip(sc["steps"].as_array().unwrap())
            .enumerate()
        {
            let at = ev["t"].as_f64().unwrap();
            w.scene.set_now_ms(at);
            let mut intents = Vec::new();
            match ev["kind"].as_str().unwrap() {
                "focus" => {
                    let tag = ev["tag"].as_str().unwrap_or("BODY");
                    w.scene.set_focus(FocusState {
                        text_field: matches!(tag, "INPUT" | "TEXTAREA" | "SELECT")
                            || ev["editable"].as_bool().unwrap_or(false),
                        arcade_open: sc["arcadeOpen"].as_bool().unwrap_or(false),
                        matrix: false,
                    });
                }
                "arm" => intents.extend(w.scene.arm_arrival_pick()),
                "drive" => intents.extend(w.set_driver(
                    ev["kart"].as_i64().unwrap() as i32,
                    ev["driver"].as_i64().unwrap() as i32,
                )),
                "call" => w.scene.set_media_connected(ev["on"].as_bool().unwrap()),
                _ => {
                    let input = as_input(ev).unwrap();
                    let raised = w.scene.on_input(input);
                    intents.extend(settle(&mut w.scene, raised));
                }
            }
            let want: Vec<(String, Value)> = step["sent"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| (m["type"].as_str().unwrap().to_owned(), m["payload"].clone()))
                .collect();
            let got = sends(&intents);
            assert_eq!(got, want, "{name} event {i}: {ev}");
            checked_sends += got.len();
            let st = &step["state"];
            let v = w.scene.view();
            assert_eq!(
                v.selection.map(i64::from),
                st["selectedId"].as_i64(),
                "{name} #{i} selection"
            );
            assert_eq!(
                v.hover.map(i64::from),
                st["hoveredId"].as_i64(),
                "{name} #{i} hover"
            );
            assert_eq!(
                v.arrive_pick_active,
                st["arrive"].as_bool().unwrap(),
                "{name} #{i} arrive"
            );
            assert_eq!(
                v.camera.detached,
                st["detached"].as_bool().unwrap(),
                "{name} #{i} detached"
            );
            for (got, key) in [
                (v.camera.zoom, "zoom"),
                (v.camera.scroll_x, "scrollX"),
                (v.camera.scroll_y, "scrollY"),
            ] {
                let want = st[key].as_f64().unwrap();
                assert!(near(got, want, 1e-9), "{name} #{i} {key}: {got} != {want}");
            }
            match (v.camera.detach_at, st["detachAt"].as_object()) {
                (None, None) => {}
                (Some((x, y)), Some(o)) => {
                    assert!(
                        near(x, o["x"].as_f64().unwrap(), 1e-9)
                            && near(y, o["y"].as_f64().unwrap(), 1e-9),
                        "{name} #{i} detachAt"
                    );
                }
                (g, w) => panic!("{name} #{i} detachAt {g:?} != {w:?}"),
            }
            let pending = w.scene.calls().pending().map(|p| (p.col, p.row));
            let want_pending = st["pending"].as_object().map(|o| {
                (
                    o["col"].as_i64().unwrap() as i32,
                    o["row"].as_i64().unwrap() as i32,
                )
            });
            assert_eq!(pending, want_pending, "{name} #{i} pendingConference");
            let cursor = if v.cursor_pointer {
                Some("pointer")
            } else if st["cursor"].is_null() {
                None
            } else {
                Some("default")
            };
            assert_eq!(
                cursor.unwrap_or("default"),
                st["cursor"].as_str().unwrap_or("default"),
                "{name} #{i} cursor"
            );
            checked_events += 1;
        }
    }
    assert!(checked_events > 10_000, "{checked_events}");
    assert!(checked_sends > 2_500, "{checked_sends}");
}
