#![allow(clippy::print_stderr)]
//! Package acceptance 3: two headless participants in a real LiveKit room, as call control sees
//! them. Participant A is driven the way pa-app drives it: the world server's roster and token
//! reply go through `CallController`, its `Intent::Connect` starts a pa-conference `Call`, and the
//! call's events go back into the controller. B is a plain second `Call` in the same room (the
//! other avatar). Then `CallWindow` is drawn from A's state: two tiles, a two-row people list, and
//! the remote participant's video frame reaching the screen through a `VideoSlot` upload.
//!
//! `#[ignore]`d: run it through `tools/live.sh`, which starts the SFU and an isolated MOCK=8 world
//! server and mints the tokens. Without `PA_CALL_TOKENS` it panics saying so.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use egui::{ColorImage, TextureOptions, vec2};
use egui_kittest::kittest::Queryable;
use pa_audio::{AudioEngine, EngineConfig, NoiseFilter};
use pa_call::{CallController, CallView, CallWindow, Intent, Panel, scene_input::SceneCallIntent};
use pa_conference::{Call, CallOptions, SyntheticCamera, TokenReply, capture::CameraBackend};
use pa_wire::ServerMsg;
use serde_json::{Value, json};

fn claims(jwt: &str) -> Value {
    let body = jwt.split('.').nth(1).expect("JWT");
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).expect("b64")).expect("json")
}

fn audio() -> pa_audio::EngineHandle {
    let (a, _ev) = AudioEngine::start(EngineConfig {
        null_devices: true,
        ..Default::default()
    })
    .expect("null audio engine");
    a.capture().set_noise_filter(NoiseFilter::Off);
    a
}

fn opts() -> CallOptions {
    let mut o = CallOptions::default();
    o.camera = Some(Arc::new(SyntheticCamera) as Arc<dyn CameraBackend>);
    o
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "live: needs the servers of tools/live.sh (PA_CALL_TOKENS)"]
async fn two_participants_give_two_tiles_and_a_people_list() {
    let Ok(path) = std::env::var("PA_CALL_TOKENS") else {
        panic!("live: PA_CALL_TOKENS is not set; run this through crates/pa-call/tools/live.sh");
    };
    let tokens: Vec<Value> =
        serde_json::from_slice(&std::fs::read(path).expect("tokens")).expect("json");
    assert!(
        tokens.iter().all(|t| t["token"].is_string()),
        "the world minted tokens: {tokens:?}"
    );
    pa_net::livekit_transports(pa_net::tls::tofu_client_config_for(
        &pa_net::tls::TrustHandle::default(),
    ));
    let name_a = claims(tokens[0]["token"].as_str().unwrap())["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let name_b = claims(tokens[1]["token"].as_str().unwrap())["name"]
        .as_str()
        .unwrap()
        .to_owned();

    // ---- A: the controller sees its roster, asks for a token, gets the real reply -----------
    let mut ctl = CallController::new();
    let roster = json!({"source":"tile","col":13,"row":2,"members":[
        {"id":1,"name":name_a,"col":13,"row":2},{"id":2,"name":name_b,"col":13,"row":2}]});
    let intents = ctl.on_server_msg(&ServerMsg::MeetingRoomMembers(roster), 1);
    assert!(
        intents
            .iter()
            .any(|i| matches!(i, Intent::Send(pa_wire::ClientMsg::MeetingRoomToken { .. }))),
        "entering the area asks the world for a token: {intents:?}"
    );
    let mut reply = json!({"source":"tile","col":13,"row":2});
    for k in ["url", "token", "room", "video"] {
        reply[k] = tokens[0][k].clone();
    }
    let intents = ctl.on_server_msg(&ServerMsg::MeetingRoomToken(reply), 1);
    let connect: TokenReply = intents
        .iter()
        .find_map(|i| {
            if let Intent::Connect(r) = i {
                Some(r.clone())
            } else {
                None
            }
        })
        .expect("the token reply becomes a Connect intent");
    ctl.process(intents);
    let a_audio = audio();
    let (a_call, mut a_ev) = Call::connect(connect, &a_audio, opts()).expect("A connects");

    // ---- B: the other avatar's call, straight to pa-conference ------------------------------
    let b_audio = audio();
    let b_reply = TokenReply {
        url: tokens[1]["url"].as_str().unwrap().to_owned(),
        token: tokens[1]["token"].as_str().unwrap().to_owned(),
        room: tokens[1]["room"].as_str().unwrap_or_default().to_owned(),
        video: true,
        source: String::new(),
        key: None,
    };
    let (_b_call, _b_ev) = Call::connect(b_reply, &b_audio, opts()).expect("B connects");

    // ---- feed A's events into the controller until two tiles with a frame each ---------------
    let end = std::time::Instant::now() + Duration::from_secs(40);
    let mut frames = (false, false);
    while std::time::Instant::now() < end {
        // MicLevel arrives every 50 ms, so drain for a bounded slice rather than until quiet.
        let slice = std::time::Instant::now() + Duration::from_millis(200);
        while std::time::Instant::now() < slice {
            match tokio::time::timeout(Duration::from_millis(100), a_ev.recv()).await {
                Ok(Some(e)) => {
                    if !matches!(e, pa_conference::CallEvent::MicLevel(_)) {
                        eprintln!(
                            "A event: {}",
                            format!("{e:?}").chars().take(160).collect::<String>()
                        );
                    }
                    ctl.on_call_event(&e);
                }
                _ => break,
            }
        }
        let st = ctl.state();
        let local = st.tiles.iter().find(|t| t.local && !t.screen);
        let remote = st.tiles.iter().find(|t| !t.local && !t.screen);
        frames = (
            local.is_some_and(|t| t.slot.latest().is_some()),
            remote.is_some_and(|t| t.slot.latest().is_some()),
        );
        if st.tiles.len() == 2 && st.participants.len() == 2 && frames == (true, true) {
            break;
        }
    }
    let st = ctl.state();
    eprintln!(
        "tiles={:?} participants={:?} frames={frames:?}",
        st.tiles.iter().map(|t| &t.key).collect::<Vec<_>>(),
        st.participants
            .iter()
            .map(|p| (&p.identity, &p.name))
            .collect::<Vec<_>>()
    );
    assert_eq!(st.tiles.len(), 2, "one tile per participant");
    assert_eq!(st.participants.len(), 2, "two participants");
    assert_eq!(frames, (true, true), "a camera frame arrived for each tile");
    assert!(st.engine.connected, "A is connected");

    // ---- the window: expanded area call, People panel -----------------------------------------
    let expand = ctl_expand(&mut ctl);
    ctl.process(expand);
    assert!(ctl.state().window_open());
    struct S {
        ctl: CallController,
        view: CallView,
        tex: std::collections::HashMap<String, egui::TextureHandle>,
    }
    let mut view = CallView::default();
    view.panel = Some(Panel::People);
    let mut h = pa_kit::testing::harness_state(
        (1280.0, 720.0),
        S {
            ctl,
            view,
            tex: Default::default(),
        },
        |ui, s| {
            for t in &s.ctl.state().tiles {
                if let Some(f) = t.slot.latest_arc() {
                    let img = ColorImage::from_rgba_unmultiplied(
                        [f.width as usize, f.height as usize],
                        &f.pixels,
                    );
                    match s.tex.get_mut(&t.key) {
                        Some(h) => h.set(img, TextureOptions::NEAREST),
                        None => {
                            s.tex.insert(
                                t.key.clone(),
                                ui.ctx().load_texture(&t.key, img, TextureOptions::NEAREST),
                            );
                        }
                    }
                }
            }
            let tex = &s.tex;
            let sizes: std::collections::HashMap<String, egui::Vec2> = s
                .ctl
                .state()
                .tiles
                .iter()
                .filter_map(|t| {
                    t.slot
                        .latest_arc()
                        .map(|f| (t.key.clone(), vec2(f.width as f32, f.height as f32)))
                })
                .collect();
            let _ = CallWindow::show(ui.ctx(), s.ctl.state(), &mut s.view, &|k| {
                tex.get(k).map(|h| (h.id(), sizes[k]))
            });
        },
    );
    h.run();
    h.run();
    let people = |name: &str| h.query_all_by_label(name).count();
    assert!(people(&name_b) >= 1, "the people list names {name_b}");
    assert!(people("You") >= 1, "and A as You");
    // Each tile's frame was uploaded as a texture for the window to draw.
    let state = h.state();
    assert_eq!(state.tex.len(), 2, "one uploaded texture per tile");
    a_call.leave();
}

fn ctl_expand(ctl: &mut CallController) -> Vec<Intent> {
    ctl.on_scene_intent(&SceneCallIntent::Expand)
}
