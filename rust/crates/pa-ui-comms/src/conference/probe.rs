//! Probe only: the call window held in a state the comparison tool names, with no server, no
//! LiveKit and no media (`PIXEL_RS_PROBE` step `call <variant>`; `call none` takes it down).
//!
//! The window draws from [`Conference`], so staging is writing what the engine would have
//! reported: the same people, names, mute and camera states, chat lines and open menus the
//! original's stub call shows (`native/tools/ui-compare/shots/call.mts`). Nothing here connects
//! to anything, and nothing runs unless the probe leaves a request.
//!
//! Variants: `grid`, `grid3`, `chat`, `people`, `react`, `filter`, `devices`, `focus`, `camera`.

use bevy::prelude::*;

use super::machine::{Anchor, Calls};
use super::media::{CallState, Device, Devices, Participant, TileInfo};
use super::ui::{Popover, Side, UiState};
use super::{ChatLine, Conference};

/// The request a probe step `call ...` leaves for the window's fixture.
#[derive(Resource, Default)]
pub struct ProbeCall(pub Option<String>);

fn person(identity: &str, name: &str, local: bool, camera: bool) -> Participant {
    Participant {
        identity: identity.into(),
        name: name.into(),
        speaking: false,
        mic_muted: false,
        camera,
        is_local: local,
        volume: 1.0,
        muted_locally: false,
    }
}

fn tile(identity: &str, local: bool) -> TileInfo {
    TileInfo {
        key: if local { "local-cam".into() } else { format!("p:{identity}") },
        identity: identity.into(),
        screen: false,
        local,
    }
}

/// 12:00 local on a fixed day, which is what the reference pins the chat clock to.
fn noon() -> f64 {
    let offset = f64::from(chrono::Local::now().offset().local_minus_utc()) * 1000.0;
    20_000.0 * 86_400_000.0 + 12.0 * 3_600_000.0 - offset
}

pub fn apply(mut req: ResMut<ProbeCall>, mut conf: ResMut<Conference>) {
    let Some(arg) = req.0.take() else { return };
    let conf = &mut *conf;
    conf.calls = Calls::default();
    conf.clear_call();
    conf.ui = UiState::default();
    conf.toast = None;
    conf.confirm = None;
    conf.devices = Devices::default();
    conf.title.clear();
    conf.people = 0;
    let variant = arg.split_whitespace().next().unwrap_or("grid");
    if variant == "none" {
        return;
    }
    // A monitor call: the full window.
    conf.calls.conference = Some(Anchor { col: 0, row: 0, name: Some("Meeting room (shots)".into()) });
    conf.title = "Meeting room (shots)".into();
    // The viewer's microphone is live (a silent track) and its camera is off, as in the reference.
    conf.state = CallState { connected: true, cam_on: variant == "camera", mic_on: true, screen_on: false, error: None };
    let three = matches!(variant, "grid3" | "people" | "focus");
    let mut people = vec![person("shots", "You", true, variant == "camera"), person("bob", "Bob", false, false)];
    if three {
        people.push(person("carla", "Carla", false, false));
    }
    conf.people = people.len();
    conf.tiles = people.iter().map(|p| tile(&p.identity, p.is_local)).collect();
    conf.participants = people;
    match variant {
        "chat" => {
            conf.ui.side_open = true;
            conf.ui.side = Side::Chat;
            conf.ui.chat_ring = true;
            conf.chat.push_back(ChatLine { from: "Bob".into(), text: "Hello from Bob".into(), at: noon() });
            conf.chat.push_back(ChatLine { from: "You".into(), text: "Hi Bob, can you hear me?".into(), at: noon() });
        }
        "people" => {
            conf.ui.side_open = true;
            conf.ui.side = Side::People;
        }
        "react" => conf.ui.popover = Some(Popover::React),
        "filter" => conf.ui.popover = Some(Popover::Filter),
        "devices" => {
            conf.ui.popover = Some(Popover::Devices);
            let dev = |id: &str, label: &str| Device { id: id.into(), label: label.into() };
            // Chromium's fake devices as the original lists them (LiveKit drops the duplicate
            // `default` entry): three of each, the first one selected and also the widest.
            conf.devices = Devices {
                cameras: Vec::new(),
                mics: vec![dev("fake-in", "Fake Default Audio Input"), dev("fake-in-1", "Fake Audio Input 1"), dev("fake-in-2", "Fake Audio Input 2")],
                speakers: vec![dev("fake-out", "Fake Default Audio Output"), dev("fake-out-1", "Fake Audio Output 1"), dev("fake-out-2", "Fake Audio Output 2")],
                cam_id: None,
                mic_id: Some("fake-in".into()),
                speaker_id: Some("fake-out".into()),
            };
        }
        "focus" => conf.ui.focus = Some("p:bob".into()),
        _ => {}
    }
}
