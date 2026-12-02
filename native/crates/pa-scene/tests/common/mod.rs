//! Helpers shared by the fixture tests.
#![allow(dead_code, missing_docs)]

use pa_motion::clock::VirtualStep;
use pa_motion::frame::Hooks;
use pa_scene::{Scene, SceneConfig, SceneIntent};
use pa_wire::{
    CharacterSync, Collection, KartSync, PetSync, RoomState, ServerMsg, StateEvent, ViewerIdentity,
    ViewerSettings,
};
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn local_fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub fn load(path: &std::path::Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn near(a: f64, b: f64, tol: f64) -> bool {
    a == b || (a - b).abs() <= tol
}

/// One virtual frame step.
pub fn step(wall_ms: f64) -> VirtualStep {
    VirtualStep {
        index: 1,
        delta_ms: 1000.0 / 60.0,
        game_ms: wall_ms,
        wall_ms,
    }
}

/// Runs the pre half of a frame (steps 1-10) once.
pub fn pre(scene: &mut Scene, wall_ms: f64) -> bool {
    scene.pre(&step(wall_ms))
}

/// A `characterSpritesLoaded` message whose entries carry a legacy first frame of the given size,
/// which is the only way the store learns a size.
pub fn skins_message(skins: &Value) -> Value {
    let list: Vec<Value> = skins
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(id, s)| {
                    let (w, h) = (
                        s["w"].as_u64().unwrap() as usize,
                        s["h"].as_u64().unwrap() as usize,
                    );
                    let row: Vec<Value> = (0..w).map(|_| json!("")).collect();
                    let frame: Vec<Value> = (0..h).map(|_| Value::Array(row.clone())).collect();
                    json!({"id": id, "data": {"down": [frame]}})
                })
                .collect()
        })
        .unwrap_or_default();
    json!({"type": "characterSpritesLoaded", "characters": list})
}

/// A scene wired like the TypeScript harness: catalog and layout of the named map, the skins, the
/// viewer's identity, the characters and karts (all via the same messages and events the app
/// feeds), with the camera following OFF so the framing stays where the layout put it.
pub struct World {
    pub scene: Scene,
    pub state: RoomState,
}

fn kart_sync(k: &Value) -> KartSync {
    KartSync {
        id: k["id"].as_i64().unwrap() as i32,
        x: k["x"].as_f64().unwrap(),
        y: k["y"].as_f64().unwrap(),
        heading: k["heading100"].as_u64().unwrap() as u16,
        driver_id: k["driver"].as_i64().unwrap_or(0) as i32,
        owner_id: k["owner"].as_i64().unwrap_or(0) as i32,
        art: k["art"].as_u64().unwrap_or(0) as u8,
        ..Default::default()
    }
}

pub fn char_sync(c: &Value) -> CharacterSync {
    let s = |k: &str| c[k].as_str().unwrap_or("").to_owned();
    CharacterSync {
        id: c["id"].as_i64().unwrap() as i32,
        x: c["x"].as_f64().unwrap(),
        y: c["y"].as_f64().unwrap(),
        state: c["state"].as_str().unwrap_or("idle").to_owned(),
        skin: c["skin"].as_str().unwrap_or("char_0").to_owned(),
        controller: c["controller"].as_u64().unwrap_or(1) as u8,
        folder_name: s("folderName"),
        agent_name: s("agentName"),
        activity: s("activity"),
        is_active: c["isActive"].as_bool().unwrap_or(false),
        is_subagent: c["isSubagent"].as_bool().unwrap_or(false),
        bubble: s("bubbleType"),
        voice_channel: s("voiceChannel"),
        work_status: s("workStatus"),
        input_tokens: c["inputTokens"].as_u64().unwrap_or(0) as u32,
        output_tokens: c["outputTokens"].as_u64().unwrap_or(0) as u32,
        ..Default::default()
    }
}

pub fn make_world(sc: &Value) -> World {
    let view = &sc["view"];
    let cfg = SceneConfig {
        view_size: Some((view["w"].as_f64().unwrap(), view["h"].as_f64().unwrap())),
        ..Default::default()
    };
    let mut scene = Scene::with_config("uponu", cfg);
    let assets = load(&fixtures_dir().join("inputs/furnitureAssets.json"));
    scene.on_message(ServerMsg::FurnitureAssetsLoaded(assets));
    let layout = match sc["map"].as_str().unwrap() {
        // a bare map with no furniture: nothing on it animates, so a still world can rest
        "empty" => serde_json::to_value(pa_shared::layout::empty_zone_map(40, 30)).unwrap(),
        name => load(&fixtures_dir().join(format!("inputs/layout-{name}.json"))),
    };
    scene.on_message(ServerMsg::LayoutLoaded(
        json!({"type": "layoutLoaded", "layout": layout}),
    ));
    scene.on_message(ServerMsg::CharacterSpritesLoaded(skins_message(
        &sc["skins"],
    )));
    scene.on_message(ServerMsg::SettingsLoaded(ViewerSettings {
        camera_follow: false,
        ..Default::default()
    }));
    let mut state = RoomState::default();
    // furnitureOn first, then one frame rebuilds the placements (no player yet: nothing follows)
    if let Some(on) = sc["on"].as_array() {
        state.furniture_on = on.iter().map(|u| u.as_str().unwrap().to_owned()).collect();
        scene.on_state(&state, &[StateEvent::FurnitureOnChanged]);
    }
    pre(&mut scene, 0.0);
    let mut events = Vec::new();
    for c in sc["chars"].as_array().into_iter().flatten() {
        let cs = char_sync(c);
        let key = cs.id.to_string();
        state.characters.insert(key.clone(), cs);
        events.push(StateEvent::Added(Collection::Characters, key));
    }
    for k in sc["karts"].as_array().into_iter().flatten() {
        let ks = kart_sync(k);
        let key = ks.id.to_string();
        state.karts.insert(key.clone(), ks);
        events.push(StateEvent::Added(Collection::Karts, key));
    }
    if let Some(me) = sc["me"].as_i64() {
        scene.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
            player_id: me as i32,
            protocol: pa_shared::consts::PROTOCOL_VERSION,
            protocol_known: true,
            ..Default::default()
        }));
    }
    scene.on_state(&state, &events);
    World { scene, state }
}

impl World {
    /// Changes a kart's driver (the viewer gets in or out) and feeds the change event.
    pub fn set_driver(&mut self, kart: i32, driver: i32) -> Vec<SceneIntent> {
        let key = kart.to_string();
        self.state.karts.get_mut(&key).unwrap().driver_id = driver;
        self.scene.on_state(
            &self.state,
            &[StateEvent::Changed(
                Collection::Karts,
                key,
                vec!["driverId"],
            )],
        )
    }
}

/// `(type, payload)` of every `Send` among the intents; `null` for a message with no payload.
pub fn sends(intents: &[SceneIntent]) -> Vec<(String, Value)> {
    intents
        .iter()
        .filter_map(|i| match i {
            SceneIntent::Send(m) => Some((
                m.type_name().to_owned(),
                m.payload().map_or(Value::Null, |p| pa_wire::to_json(&p)),
            )),
            _ => None,
        })
        .collect()
}

pub fn pet_sync(id: i32, x: f64, y: f64) -> PetSync {
    PetSync {
        id,
        x,
        y,
        ..Default::default()
    }
}
