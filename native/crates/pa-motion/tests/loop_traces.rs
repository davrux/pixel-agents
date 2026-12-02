//! Whole frame traces of `OfficeScene.update`, recorded from the TypeScript (sliced from its own
//! source) over Phaser's real `TimeStep`, `Camera` and `BaseCamera`, replayed tick by tick through
//! the virtual game clock, the idle machine, the camera, the animation clocks and the interpolation
//! of this crate. The scene below is the smallest thing that composes those pieces the way
//! `pa-scene` will; it owns no gameplay.
//!
//! render.md 8.2 traces 1 (character clock), 2 (warp re-seed), 5 (idle machine) and 7 (delta
//! smoother, through the deltas every trace consumes); scene.md 3.10 follow and wheel rules,
//! 4.1 frame order, 4.2 busy clauses and wake sources.
//!
//! Features: RENDER-02..06, 29, 30, 46, 50, 51; SCENE-18, 26, 30, 31, 38, 41..43, 60..63;
//! SHAREDLOGIC-37; UI-74.
#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;

use common::{close, crate_fixture, f, num};
use pa_motion::anim::{CharClock, WarpClock, WarpPhase, frame_ms};
use pa_motion::camera::{Bounds, Camera, DriveInput, FrameInput};
use pa_motion::clock::VirtualStep;
use pa_motion::frame::{Hooks, Loop};
use pa_motion::idle::BusyInputs;
use pa_motion::interp::{Kart, KartSnap, Pawn, ease_k};
use pa_shared::cadence::Animated;
use pa_shared::enums::CharacterPose;
use pa_shared::pose::pose_playback_length;
use pa_shared::spec::{CharacterSpec, resolve_character_spec};
use serde_json::Value;

struct Ch {
    pawn: Pawn,
    pose: CharacterPose,
    clock: CharClock,
    warp: WarpClock,
    bubble: bool,
    skin: String,
}

struct KartState {
    snap: KartSnap,
    kart: Kart,
    driver: i64,
}

#[derive(Default)]
struct Flags {
    furn: bool,
    tv: bool,
    race_phase: i64,
    tooltip: bool,
    bubble_until: Option<f64>,
}

struct Scene {
    chars: BTreeMap<i64, Ch>,
    pets: BTreeMap<i64, Pawn>,
    karts: BTreeMap<i64, KartState>,
    cam: Camera,
    me: Option<i64>,
    follow: bool,
    flags: Flags,
    skins: BTreeMap<String, Option<CharacterSpec>>,
    sheet_columns: u32,
    synced: u32,
    overlay_ran: bool,
}

impl Scene {
    fn my_kart(&self) -> Option<&KartState> {
        let me = self.me?;
        self.karts.values().find(|k| k.driver == me)
    }
    fn driving(&self) -> bool {
        self.my_kart().is_some()
    }
    fn player_pos(&self) -> Option<(f64, f64)> {
        let c = self.chars.get(&self.me?)?;
        Some((c.pawn.x, c.pawn.y))
    }
    fn spec(&self, skin: &str) -> Option<&CharacterSpec> {
        self.skins.get(skin).and_then(Option::as_ref)
    }
    /// The scene's busy answer, through the crate's own predicate: the scene only reports what it
    /// holds, `BusyInputs` decides.
    fn busy(&self, now: f64) -> bool {
        let fl = &self.flags;
        let mut b = BusyInputs {
            animated_furniture: fl.furn,
            tv_animating: fl.tv,
            tooltip_visible: fl.tooltip,
            race_phase: fl.race_phase,
            ..Default::default()
        };
        if let Some(u) = fl.bubble_until {
            b.note_bubble(u);
        }
        for c in self.chars.values() {
            b.note_character(&c.pawn, &c.warp, c.bubble, c.pose);
        }
        for p in self.pets.values() {
            b.note_pet(p);
        }
        for k in self.karts.values() {
            b.note_kart(&k.kart, &k.snap);
        }
        b.busy(now)
    }
}

impl Hooks for Scene {
    fn pre(&mut self, step: &VirtualStep) -> bool {
        // 1. kart interpolation, BEFORE the camera
        for k in self.karts.values_mut() {
            k.kart.step(&k.snap, step.wall_ms, step.delta_ms);
        }
        // 3-5. the camera
        let kart = self.my_kart().map(|k| DriveInput {
            x: k.kart.x,
            y: k.kart.y,
            draw_heading: k.kart.heading,
            vx: k.snap.vx,
            vy: k.snap.vy,
        });
        let input = FrameInput {
            dt_s: step.delta_ms / 1000.0,
            kart,
            player: self.player_pos(),
            player_id: self.me,
            follow_enabled: self.follow,
        };
        self.cam.update(&input);
        self.busy(step.wall_ms)
    }

    fn sync(&mut self, step: &VirtualStep, overlay_due: bool) {
        let k = ease_k(step.delta_ms);
        let cols = self.sheet_columns;
        let skins = self.skins.clone();
        for c in self.chars.values_mut() {
            c.pawn.step(k);
            c.warp.tick(step.delta_ms);
            let spec = skins.get(&c.skin).and_then(Option::as_ref);
            let pose = c.pose;
            c.clock.tick(pose, step.delta_ms, || {
                pose_playback_length(spec, pose.as_str(), cols)
            });
        }
        for p in self.pets.values_mut() {
            p.step(k);
        }
        self.synced += 1;
        self.overlay_ran = overlay_due;
    }
}

fn parse_bounds(v: &Value) -> Option<Bounds> {
    if v.is_null() {
        return None;
    }
    Some(Bounds {
        x: f(&v["x"]),
        y: f(&v["y"]),
        width: f(&v["width"]),
        height: f(&v["height"]),
    })
}

fn opt_pair(v: &Value) -> Option<(f64, f64)> {
    if v.is_null() {
        None
    } else {
        Some((f(&v["x"]), f(&v["y"])))
    }
}

fn check_cam(cam: &Camera, e: &Value, what: &str) {
    let tol = 1e-8;
    assert!(
        close(cam.zoom, f(&e["zoom"]), tol),
        "{what}: zoom {} vs {}",
        cam.zoom,
        f(&e["zoom"])
    );
    assert!(
        close(cam.scroll_x, f(&e["scrollX"]), tol),
        "{what}: scrollX {} vs {}",
        cam.scroll_x,
        f(&e["scrollX"])
    );
    assert!(
        close(cam.scroll_y, f(&e["scrollY"]), tol),
        "{what}: scrollY {} vs {}",
        cam.scroll_y,
        f(&e["scrollY"])
    );
    assert!(
        close(cam.base_zoom, f(&e["baseZoom"]), tol),
        "{what}: baseZoom"
    );
    assert!(
        close(cam.drive_zoom, f(&e["driveZoom"]), tol),
        "{what}: driveZoom {} vs {}",
        cam.drive_zoom,
        f(&e["driveZoom"])
    );
    assert!(
        close(cam.drive_speed, f(&e["driveSpeed"]), 1e-6),
        "{what}: driveSpeed"
    );
    assert_eq!(
        cam.detached,
        e["detached"].as_bool().unwrap(),
        "{what}: detached"
    );
    assert_eq!(
        cam.was_driving,
        e["wasDriving"].as_bool().unwrap(),
        "{what}: wasDriving"
    );
    match (cam.detach_at, opt_pair(&e["detachAt"])) {
        (None, None) => {}
        (Some(a), Some(b)) => assert!(
            close(a.0, b.0, tol) && close(a.1, b.1, tol),
            "{what}: detachAt"
        ),
        (a, b) => panic!("{what}: detachAt {a:?} vs {b:?}"),
    }
    match (cam.bounds, parse_bounds(&e["bounds"])) {
        (None, None) => {}
        (Some(a), Some(b)) => assert!(
            close(a.x, b.x, tol)
                && close(a.y, b.y, tol)
                && close(a.width, b.width, tol)
                && close(a.height, b.height, tol),
            "{what}: bounds {a:?} vs {b:?}"
        ),
        (a, b) => panic!("{what}: bounds {a:?} vs {b:?}"),
    }
}

/// The animation phase `frame * dur + timer` modulo the playback length. The TypeScript's smoothed
/// deltas carry ~1e-12 of timestamp noise (its raw delta is a difference of two big doubles) and the
/// cadences 300 and 500 ms are exact multiples of 1000/60 (18 and 30 frames), so at a tie the
/// TypeScript's discrete frame may change one step before or after ours; the phase is the same.
fn clock_phase_matches(
    c: &CharClock,
    pose: CharacterPose,
    len: u32,
    want_frame: f64,
    want_timer: f64,
) -> bool {
    let dur = f64::from(frame_ms(Animated::Character(pose)));
    if dur == 0.0 {
        return f64::from(c.frame) == want_frame;
    }
    let total = dur * f64::from(len.max(1));
    let a = f64::from(c.frame) * dur + c.timer_ms;
    let b = want_frame * dur + want_timer;
    let d = (a - b).rem_euclid(total);
    d.min(total - d) < 1e-6
}

fn pose_of(s: &str) -> CharacterPose {
    CharacterPose::parse(s).unwrap_or_else(|| panic!("pose {s}"))
}

fn apply_event(sc: &mut Scene, lp: &mut Loop, at: f64, ev: &Value, expect_cam: &Value) {
    let driving = sc.driving();
    match ev["kind"].as_str().unwrap() {
        "layout" => sc
            .cam
            .on_layout(f(&ev["cols"]) * 16.0, f(&ev["rows"]) * 16.0, driving),
        "patch" => {
            for c in ev["chars"].as_array().into_iter().flatten() {
                let id = f(&c["id"]) as i64;
                let (x, y) = (f(&c["x"]), f(&c["y"]));
                let ch = sc.chars.entry(id).or_insert_with(|| Ch {
                    pawn: Pawn::at(x, y),
                    pose: CharacterPose::Idle,
                    clock: CharClock::default(),
                    warp: WarpClock::default(),
                    bubble: false,
                    skin: String::new(),
                });
                ch.pawn.retarget(x, y);
                ch.pose = pose_of(c["pose"].as_str().unwrap_or("idle"));
                ch.skin = c["skin"].as_str().unwrap_or("char_0").to_owned();
                ch.bubble = !c["bubble"].as_str().unwrap_or("").is_empty();
                let eff = WarpPhase::from_synced(c["matrixEffect"].as_str().unwrap_or(""));
                ch.warp
                    .on_patch(eff, num(&c["matrixEffectTimer"]).unwrap_or(0.0));
            }
            for p in ev["pets"].as_array().into_iter().flatten() {
                let id = f(&p["id"]) as i64;
                let (x, y) = (f(&p["x"]), f(&p["y"]));
                sc.pets
                    .entry(id)
                    .or_insert_with(|| Pawn::at(x, y))
                    .retarget(x, y);
            }
            for k in ev["karts"].as_array().into_iter().flatten() {
                let id = f(&k["id"]) as i64;
                let snap = KartSnap {
                    tx: f(&k["x"]),
                    ty: f(&k["y"]),
                    vx: f(&k["vx"]),
                    vy: f(&k["vy"]),
                    heading: f(&k["heading"]) / 100.0,
                    snap_at_ms: at,
                };
                let driver = f(&k["driverId"]) as i64;
                let e = sc.karts.entry(id).or_insert_with(|| KartState {
                    snap,
                    kart: Kart::new(),
                    driver,
                });
                e.snap = snap;
                e.driver = driver;
            }
            for id in ev["removeChars"].as_array().into_iter().flatten() {
                sc.chars.remove(&(f(id) as i64));
            }
            for id in ev["removeKarts"].as_array().into_iter().flatten() {
                sc.karts.remove(&(f(id) as i64));
            }
            lp.wake(false);
        }
        "me" => sc.me = num(&ev["id"]).map(|v| v as i64),
        "setFollow" => {
            sc.follow = ev["enabled"].as_bool().unwrap();
            sc.cam.reattach();
        }
        "input" => lp.wake(true),
        "wake" => lp.wake(false),
        "hidden" => lp.hide(),
        "visible" => lp.show(),
        "focus" => lp.wake(false),
        "blur" => {}
        "flags" => {
            if let Some(fl) = ev["flags"].as_object() {
                if let Some(v) = fl.get("furn") {
                    sc.flags.furn = v.as_bool().unwrap();
                }
                if let Some(v) = fl.get("tv") {
                    sc.flags.tv = v.as_bool().unwrap();
                }
                if let Some(v) = fl.get("racePhase") {
                    sc.flags.race_phase = f(v) as i64;
                }
            }
            if let Some(v) = ev.get("tooltip") {
                sc.flags.tooltip = v.as_bool().unwrap();
            }
            if let Some(v) = ev.get("bubbleUntil") {
                sc.flags.bubble_until = num(v);
            }
        }
        "wheel" => {
            let dy = f(&ev["dy"]);
            let before = sc.cam;
            let changed = sc.cam.wheel((f(&ev["x"]), f(&ev["y"])), 0.0, dy, driving);
            lp.wake(true);
            if dy == 0.0 {
                // DEV-24: the TypeScript zooms in on a horizontal-only wheel, native does not. The
                // event must change nothing here; the camera then adopts the recorded state so the
                // rest of the trace stays comparable.
                assert!(
                    !changed && sc.cam == before,
                    "DEV-24: a horizontal-only wheel must not zoom"
                );
                sc.cam.zoom = f(&expect_cam["zoom"]);
                sc.cam.base_zoom = f(&expect_cam["baseZoom"]);
                sc.cam.scroll_x = f(&expect_cam["scrollX"]);
                sc.cam.scroll_y = f(&expect_cam["scrollY"]);
                sc.cam.bounds = parse_bounds(&expect_cam["bounds"]);
            }
        }
        "drag" => {
            if ev["detach"].as_bool().unwrap() {
                let p = sc.player_pos();
                sc.cam.detach(p);
            }
            sc.cam.drag_by(f(&ev["dx"]), f(&ev["dy"]));
            lp.wake(true);
        }
        "resize" => {
            sc.cam.resize(f(&ev["w"]), f(&ev["h"]), driving);
            lp.wake(true);
        }
        other => panic!("event {other}"),
    }
}

fn replay(name: &str) -> usize {
    let d = crate_fixture("loop.json");
    let s = d["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("scenario {name}"));
    let setup = &s["setup"];
    let mut skins = BTreeMap::new();
    for (k, v) in setup["skins"].as_object().unwrap() {
        skins.insert(
            k.clone(),
            if v.is_null() {
                None
            } else {
                Some(resolve_character_spec(Some(v)))
            },
        );
    }
    let mut sc = Scene {
        chars: BTreeMap::new(),
        pets: BTreeMap::new(),
        karts: BTreeMap::new(),
        cam: Camera::new(f(&setup["view"]["w"]), f(&setup["view"]["h"])),
        me: num(&setup["me"]).map(|v| v as i64),
        follow: setup["follow"].as_bool().unwrap(),
        flags: Flags::default(),
        skins,
        sheet_columns: f(&setup["sheetColumns"]) as u32,
        synced: 0,
        overlay_ran: false,
    };
    let mut lp = Loop::default();
    let mut frames = 0usize;
    for (n, e) in s["log"].as_array().unwrap().iter().enumerate() {
        let what = format!("{name} entry {n}");
        if e["k"] == "event" {
            let at = f(&e["at"]);
            apply_event(&mut sc, &mut lp, at, &e["ev"], &e["cam"]);
            check_cam(
                &sc.cam,
                &e["cam"],
                &format!("{what} after {}", e["ev"]["kind"]),
            );
            continue;
        }
        let t = f(&e["t"]);
        sc.synced = 0;
        sc.overlay_ran = false;
        let r = lp.run(t, &mut sc);
        assert_eq!(
            r.steps, 1,
            "{what}: one virtual frame per recorded frame at t={t}"
        );
        frames += 1;
        // the delta the scene consumed is the recorded one
        assert!(
            close(lp.clock.delta_ms, f(&e["delta"]), 1e-9),
            "{what}: delta {} vs {}",
            lp.clock.delta_ms,
            f(&e["delta"])
        );
        assert_eq!(
            lp.idle.idle_frames as f64,
            f(&e["idleFrames"]),
            "{what}: idleFrames"
        );
        assert_eq!(
            lp.idle.was_busy,
            e["wasBusy"].as_bool().unwrap(),
            "{what}: wasBusy"
        );
        assert_eq!(
            lp.idle.asleep,
            e["asleep"].as_bool().unwrap(),
            "{what}: asleep"
        );
        assert_eq!(
            sc.synced == 1,
            e["synced"].as_bool().unwrap(),
            "{what}: entity sync ran"
        );
        assert_eq!(
            sc.overlay_ran,
            e["overlay"].as_bool().unwrap(),
            "{what}: overlay ran"
        );
        check_cam(&sc.cam, &e["cam"], &format!("{what} (update)"));
        sc.cam.pre_render();
        let r = &e["rendered"];
        assert!(
            close(sc.cam.scroll_x, f(&r["scrollX"]), 1e-8)
                && close(sc.cam.scroll_y, f(&r["scrollY"]), 1e-8)
                && close(sc.cam.zoom, f(&r["zoom"]), 1e-8),
            "{what}: rendered camera"
        );
        // entities
        for (id, c) in e["chars"].as_object().unwrap() {
            let ch = sc
                .chars
                .get(&id.parse::<i64>().unwrap())
                .unwrap_or_else(|| panic!("{what}: char {id}"));
            if !c["x"].is_null() {
                assert!(
                    close(ch.pawn.x, f(&c["x"]), 1e-8) && close(ch.pawn.y, f(&c["y"]), 1e-8),
                    "{what}: char {id} at {},{} vs {},{}",
                    ch.pawn.x,
                    ch.pawn.y,
                    f(&c["x"]),
                    f(&c["y"])
                );
            }
            if c["animPose"].is_null() {
                continue; // never synced yet
            }
            assert_eq!(
                ch.clock.pose.map(CharacterPose::as_str),
                c["animPose"].as_str(),
                "{what}: char {id} animPose"
            );
            let len = pose_playback_length(sc.spec(&ch.skin), ch.pose.as_str(), sc.sheet_columns);
            assert!(
                clock_phase_matches(&ch.clock, ch.pose, len, f(&c["frame"]), f(&c["animTimer"])),
                "{what}: char {id} clock frame {} timer {} vs frame {} timer {}",
                ch.clock.frame,
                ch.clock.timer_ms,
                f(&c["frame"]),
                f(&c["animTimer"])
            );
            assert!(
                close(ch.warp.timer_s, f(&c["matrixEffectTimer"]), 1e-8),
                "{what}: char {id} warp timer {} vs {}",
                ch.warp.timer_s,
                f(&c["matrixEffectTimer"])
            );
            assert_eq!(
                ch.warp.effect.is_some(),
                !c["matrixEffect"].is_null(),
                "{what}: char {id} effect"
            );
        }
        for (id, p) in e["pets"].as_object().unwrap() {
            let pet = &sc.pets[&id.parse::<i64>().unwrap()];
            if !p["x"].is_null() {
                assert!(
                    close(pet.x, f(&p["x"]), 1e-8) && close(pet.y, f(&p["y"]), 1e-8),
                    "{what}: pet {id}"
                );
            }
        }
        for (id, k) in e["karts"].as_object().unwrap() {
            let ks = &sc.karts[&id.parse::<i64>().unwrap()];
            if !k["x"].is_null() {
                assert!(
                    close(ks.kart.x, f(&k["x"]), 1e-8)
                        && close(ks.kart.y, f(&k["y"]), 1e-8)
                        && close(ks.kart.heading, f(&k["drawHeading"]), 1e-8),
                    "{what}: kart {id}: {},{},{} vs {},{},{}",
                    ks.kart.x,
                    ks.kart.y,
                    ks.kart.heading,
                    f(&k["x"]),
                    f(&k["y"]),
                    f(&k["drawHeading"])
                );
            }
        }
    }
    frames
}

#[test]
fn render_29_51_trace_1_character_clock() {
    assert!(replay("trace1-char-clock") > 700);
}

#[test]
fn render_51_trace_2_warp_timer_reseeds_on_a_changed_effect() {
    assert!(replay("trace2-warp-reseed") > 200);
}

#[test]
fn render_46_scene_62_63_trace_5_idle_machine_and_wake_sources() {
    assert!(replay("trace5-idle-machine") > 2000);
}

#[test]
fn render_02_03_05_50_scene_26_42_43_camera_follow_wheel_drag() {
    assert!(replay("camera-follow-wheel-drag") > 1000);
}

#[test]
fn render_06_scene_41_drive_camera_look_ahead_and_speed_zoom() {
    assert!(replay("drive-camera") > 400);
}

#[test]
fn render_30_scene_31_38_kart_and_pet_interpolation() {
    assert!(replay("kart-pet-interpolation") > 500);
}

/// The same trace, but drawn only at the moments a scheduler would wake (every 300 ms) instead of
/// every frame: the virtual clock runs the missed frames in one go and ends in the same state.
#[test]
fn render_51_skipped_frames_do_not_change_the_result() {
    let mut a = Scene {
        chars: BTreeMap::new(),
        pets: BTreeMap::new(),
        karts: BTreeMap::new(),
        cam: Camera::new(1400.0, 813.0),
        me: Some(1),
        follow: true,
        flags: Flags::default(),
        skins: BTreeMap::new(),
        sheet_columns: 7,
        synced: 0,
        overlay_ran: false,
    };
    a.cam.on_layout(896.0, 912.0, false);
    a.chars.insert(
        1,
        Ch {
            pawn: Pawn::at(100.0, 100.0),
            pose: CharacterPose::Typing,
            clock: CharClock::default(),
            warp: WarpClock::default(),
            bubble: false,
            skin: String::new(),
        },
    );
    a.chars.insert(
        2,
        Ch {
            pawn: Pawn::at(200.0, 100.0),
            pose: CharacterPose::Walk,
            clock: CharClock::default(),
            warp: WarpClock::default(),
            bubble: false,
            skin: String::new(),
        },
    );
    a.chars.get_mut(&2).unwrap().pawn.step(0.0);
    a.chars.get_mut(&2).unwrap().pawn.retarget(260.0, 140.0);
    a.chars.get_mut(&1).unwrap().pawn.step(0.0);
    let mut b = Scene {
        chars: BTreeMap::new(),
        pets: BTreeMap::new(),
        karts: BTreeMap::new(),
        cam: a.cam,
        me: Some(1),
        follow: true,
        flags: Flags::default(),
        skins: BTreeMap::new(),
        sheet_columns: 7,
        synced: 0,
        overlay_ran: false,
    };
    for (id, c) in &a.chars {
        b.chars.insert(
            *id,
            Ch {
                pawn: c.pawn,
                pose: c.pose,
                clock: c.clock,
                warp: c.warp,
                bubble: false,
                skin: String::new(),
            },
        );
    }
    let mut la = Loop::default();
    let mut lb = Loop::default();
    let t0 = 5000.0;
    // A: every 60 Hz frame. B: only every 300 ms.
    let total = 3000.0;
    let mut t = t0;
    while t <= t0 + total + 1e-6 {
        la.run(t, &mut a);
        t += 1000.0 / 60.0;
    }
    la.run(t0 + total, &mut a);
    let mut t = t0;
    while t <= t0 + total + 1e-6 {
        lb.run(t, &mut b);
        t += 300.0;
    }
    lb.run(t0 + total, &mut b);
    assert_eq!(
        la.clock.steps, lb.clock.steps,
        "same number of virtual frames"
    );
    for id in [1, 2] {
        let (ca, cb) = (&a.chars[&id], &b.chars[&id]);
        assert!(
            close(ca.pawn.x, cb.pawn.x, 1e-9) && close(ca.pawn.y, cb.pawn.y, 1e-9),
            "char {id}"
        );
        assert_eq!(ca.clock.frame, cb.clock.frame, "char {id} frame");
        assert!(
            close(ca.clock.timer_ms, cb.clock.timer_ms, 1e-6),
            "char {id} timer"
        );
    }
    assert_eq!(la.idle, lb.idle);
}
