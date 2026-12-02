//! The world's window-visibility rule, without a GPU.

use std::path::PathBuf;

use pa_motion::clock::VirtualStep;
use pa_motion::frame::{Hooks, Loop};
use pa_scene::{Scene, SceneConfig, SceneIntent, SoundCue};
use pa_wire::{
    CharacterSync, Collection, KartSync, RaceSync, RoomState, ServerMsg, StateEvent,
    ViewerIdentity, ViewerSettings,
};
use serde_json::{Value, json};

fn fixture(name: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/inputs");
    serde_json::from_str(&std::fs::read_to_string(p.join(name)).unwrap()).unwrap()
}

fn step(wall_ms: f64) -> VirtualStep {
    VirtualStep {
        index: 1,
        delta_ms: 1000.0 / 60.0,
        game_ms: wall_ms,
        wall_ms,
    }
}

fn cues(intents: &[SceneIntent]) -> Vec<SoundCue> {
    intents
        .iter()
        .filter_map(|i| match i {
            SceneIntent::Cue(c) => Some(*c),
            _ => None,
        })
        .collect()
}

/// The viewer drives a kart on the raceway; one frame has run, so the engine tone is sounding.
fn driving_scene() -> Scene {
    let me = 2_000_001;
    let mut scene = Scene::with_config(
        "uponu",
        SceneConfig {
            view_size: Some((1400.0, 813.0)),
            ..Default::default()
        },
    );
    scene.on_message(ServerMsg::FurnitureAssetsLoaded(fixture(
        "furnitureAssets.json",
    )));
    scene.on_message(ServerMsg::LayoutLoaded(
        json!({"type": "layoutLoaded", "layout": fixture("layout-raceway.json")}),
    ));
    scene.on_message(ServerMsg::CharacterSpritesLoaded(fixture(
        "characterSpritesLoaded.json",
    )));
    scene.on_message(ServerMsg::SettingsLoaded(ViewerSettings {
        camera_follow: false,
        ..Default::default()
    }));
    scene.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
        player_id: me,
        protocol: pa_shared::consts::PROTOCOL_VERSION,
        protocol_known: true,
        ..Default::default()
    }));
    let mut state = RoomState::default();
    state.characters.insert(
        me.to_string(),
        CharacterSync {
            id: me,
            x: 1000.0,
            y: 1000.0,
            skin: "char_0".to_owned(),
            controller: 1,
            ..Default::default()
        },
    );
    state.karts.insert(
        "3000001".to_owned(),
        KartSync {
            id: 3_000_001,
            x: 1000.0,
            y: 1000.0,
            driver_id: me,
            owner_id: me,
            ..Default::default()
        },
    );
    state.race = RaceSync {
        grid_slots: 8,
        laps: 3,
        setup_laps: 3,
        setup_countdown: 5,
        setup_difficulty: 1,
        ..Default::default()
    };
    scene.on_state(
        &state,
        &[
            StateEvent::Added(Collection::Characters, me.to_string()),
            StateEvent::Added(Collection::Karts, "3000001".to_owned()),
            StateEvent::RaceChanged,
        ],
    );
    scene
}

#[test]
fn scene_53_hiding_the_window_stops_a_sounding_engine_and_puts_the_loop_to_sleep() {
    let mut scene = driving_scene();
    let mut lp = Loop::default();
    assert!(scene.pre(&step(16.0)));
    let c = cues(&scene.take_intents());
    assert!(
        matches!(c.as_slice(), [SoundCue::EngineUpdate { .. }]),
        "the tone is running: {c:?}"
    );
    let out = super::hide_loop_and_silence(&mut lp, &mut scene);
    assert_eq!(
        cues(&out),
        vec![SoundCue::EngineStop],
        "a hidden window must not leave the tone sounding"
    );
    assert_eq!(lp.idle.state(), pa_motion::idle::IdleState::Asleep);
    // once, not on every hide
    assert!(super::hide_loop_and_silence(&mut lp, &mut scene).is_empty());
}
