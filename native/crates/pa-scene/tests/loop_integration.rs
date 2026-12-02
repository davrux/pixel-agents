//! The scene as pa-motion's `Hooks`: a still world runs its 6-frame grace and 120-frame sleep and
//! then costs nothing, a patch wakes it, a hidden window sleeps at once (SCENE-60, SCENE-62).
#![allow(missing_docs)]

mod common;

use common::*;
use pa_motion::clock::GameClock;
use pa_motion::frame::Loop;
use pa_motion::idle::IdleState;
use pa_scene::SoundCue;
use pa_wire::{Collection, StateEvent};
use serde_json::json;

fn world() -> World {
    make_world(
        &json!({"map": "empty", "view": {"w": 400, "h": 300}, "me": 2000001, "chars": [{"id": 2000001, "x": 100, "y": 100, "skin": "char_0"}], "skins": {"char_0": {"w": 16, "h": 32}}}),
    )
}

#[test]
fn a_still_world_sleeps_after_the_grace_and_a_patch_wakes_it() {
    let mut w = world();
    let mut lp = Loop::default();
    // draws 100 ms apart until the loop falls asleep
    let mut t = 0.0;
    let mut slept = false;
    for _ in 0..40 {
        t += 100.0;
        slept |= lp.run(t, &mut w.scene).fell_asleep;
        if slept {
            break;
        }
    }
    assert!(slept, "a still world goes to sleep");
    assert_eq!(lp.idle.state(), IdleState::Asleep);
    let frozen = lp.clock.now_ms;
    assert_eq!(
        lp.run(t + 5000.0, &mut w.scene).steps,
        0,
        "asleep: no frames at all"
    );
    assert_eq!(lp.clock.now_ms, frozen);
    // a patch moves a character: wake, and the scene is busy until it converges
    w.state.characters.get_mut("2000001").unwrap().x = 160.0;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec!["x"],
        )],
    );
    lp.wake(false);
    t += 6000.0;
    let r = lp.run(t, &mut w.scene);
    assert!(r.steps >= 1 && r.synced >= 1);
    let mut synced = 0;
    for _ in 0..200 {
        t += 20.0;
        synced += lp.run(t, &mut w.scene).synced;
    }
    assert!(synced > 20, "it animated while the avatar was catching up");
    let c = w.scene.view().characters.get(2_000_001).unwrap();
    assert!((c.x() - 160.0).abs() < 0.5, "and converged: {}", c.x());
    // hidden: asleep at once, with the engine silenced
    lp.hide();
    assert_eq!(lp.idle.state(), IdleState::Asleep);
    assert!(w.scene.on_hidden().is_empty(), "no engine was running");
}

#[test]
fn tick_runs_both_halves_on_the_game_clock() {
    let mut w = world();
    let mut clock = GameClock::new();
    clock.advance(0.0, true);
    w.state.characters.get_mut("2000001").unwrap().x = 200.0;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec!["x"],
        )],
    );
    w.scene.set_now_ms(10.0);
    w.scene.tick(&clock);
    let c = w.scene.view().characters.get(2_000_001).unwrap();
    assert!(
        c.x() > 100.0 && c.x() < 200.0,
        "one frame of easing: {}",
        c.x()
    );
    assert!(
        w.scene
            .take_intents()
            .iter()
            .all(|i| !matches!(i, pa_scene::SceneIntent::Cue(SoundCue::EngineUpdate { .. })))
    );
}
