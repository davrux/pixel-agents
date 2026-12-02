//! Pictures of the call window for `native/scripts/ui-compare.sh`, which sets them beside the
//! original client's (`native/tools/ui-compare/shots/call.mts`: a real call through a LiveKit
//! server, the same `ConferenceUI` the monitors open).
//!
//!   cargo run -p pa-call --example ui_shots -- <out-dir> [shot ...]
//!
//! The window is drawn by `CallWindow::show`, hosted as `pa-app` hosts it (a foreground area over
//! the whole window), with the state the reference shot stages: you and a guest or two, cameras
//! off, microphones on. No window is opened and no server is contacted.

use std::path::Path;

use pa_call::{CallKey, CallState, CallView, CallWindow, ChatLine, Layout, Panel, Phase, Popover};
use pa_conference::{DeviceInfo, DeviceReport, Participant, Tile as CTile, VideoSlot};
use pa_kit::testing::{Cut, picture, run_pictures};
use pa_wire::{CallSource, Tile};

fn participant(id: &str, name: &str, local: bool) -> Participant {
    Participant {
        identity: id.into(),
        name: name.into(),
        speaking: false,
        mic_muted: false,
        camera: false,
        screen: false,
        is_local: local,
        volume: 1.0,
        muted_locally: false,
    }
}

fn tile(id: &str, local: bool) -> CTile {
    CTile {
        key: format!("p:{id}"),
        identity: id.into(),
        screen: false,
        local,
        slot: VideoSlot::default(),
    }
}

/// A call as the reference shows it: `others` are the guests, in joining order, after you.
fn call(others: &[(&str, &str)]) -> CallState {
    let mut st = CallState {
        active: Some(CallKey {
            source: CallSource::Furniture,
            at: Tile { col: 3, row: 4 },
        }),
        phase: Phase::Connected,
        title: "Meeting room (shots)".into(),
        ..CallState::default()
    };
    st.engine.connected = true;
    st.engine.mic_on = true;
    st.engine.cam_on = false;
    st.participants.push(participant("me", "You", true));
    st.tiles.push(tile("me", true));
    for (id, name) in others {
        st.participants.push(participant(id, name, false));
        st.tiles.push(tile(id, false));
    }
    st
}

fn guests(n: usize) -> Vec<(&'static str, &'static str)> {
    [("bob", "Bob"), ("carla", "Carla")]
        .into_iter()
        .take(n)
        .collect()
}

/// The first frame of a window resets its view to a grid (a new call), so the view the shot wants
/// is set from the second frame on, as a viewer would have set it.
fn shot(
    out: &Path,
    name: &str,
    st: &CallState,
    want: impl Fn(&mut CallView),
) -> Result<(), String> {
    let mut view = CallView::default();
    let mut frame = 0;
    picture(out, name, Cut::Window, |ctx| {
        if frame == 1 {
            want(&mut view);
        }
        frame += 1;
        let _ = CallWindow::show(ctx, st, &mut view, &|_| None);
    })
}

fn dev(id: &str, label: &str) -> DeviceInfo {
    DeviceInfo {
        id: id.into(),
        label: label.into(),
        is_default: false,
    }
}

fn main() {
    run_pictures(&mut [
        ("call-grid", &mut |out, name| {
            shot(out, name, &call(&guests(1)), |_| {})
        }),
        ("call-grid3", &mut |out, name| {
            shot(out, name, &call(&guests(2)), |_| {})
        }),
        ("call-chat", &mut |out, name| {
            let mut st = call(&guests(1));
            let now = jiff::Timestamp::now().as_millisecond() as f64;
            st.chat.push_back(ChatLine {
                from: "Bob".into(),
                text: "Hello from Bob".into(),
                at_ms: now,
                local: false,
            });
            st.chat.push_back(ChatLine {
                from: "You".into(),
                text: "Hi Bob, can you hear me?".into(),
                at_ms: now,
                local: true,
            });
            shot(out, name, &st, |v| {
                v.panel = Some(Panel::Chat);
            })
        }),
        ("call-people", &mut |out, name| {
            shot(out, name, &call(&guests(2)), |v| {
                v.panel = Some(Panel::People);
            })
        }),
        ("call-react", &mut |out, name| {
            shot(out, name, &call(&guests(1)), |v| {
                v.popover = Some(Popover::React);
            })
        }),
        ("call-filter", &mut |out, name| {
            shot(out, name, &call(&guests(1)), |v| {
                v.popover = Some(Popover::Filter);
            })
        }),
        ("call-devices", &mut |out, name| {
            let mut st = call(&guests(1));
            st.devices = DeviceReport {
                mics: vec![
                    dev("default", "Fake Default Audio Input"),
                    dev("fake", "Fake Audio Input 1"),
                ],
                speakers: vec![
                    dev("default", "Fake Default Audio Output"),
                    dev("fake", "Fake Audio Output 1"),
                ],
                mic_id: Some("default".into()),
                speaker_id: Some("default".into()),
                ..DeviceReport::default()
            };
            shot(out, name, &st, |v| {
                v.popover = Some(Popover::Devices);
            })
        }),
        ("call-focus", &mut |out, name| {
            shot(out, name, &call(&guests(2)), |v| {
                v.layout = Layout::Focus;
                v.focus = Some("p:bob".into());
            })
        }),
    ]);
}
