//! Dialog strings and window structure through AccessKit (UI-69, CONFERENCE-32..34, 85, 100, 109).

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_call::{
    CallController, CallState, CallView, CallWindow, Intent, MiniPopup, MiniView, Phase,
    scene_input::SceneCallIntent,
};
use pa_conference::{CallEvent, DeviceInfo, DeviceReport, Participant, Tile as CTile, VideoSlot};
use pa_kit::KitIntent;
use pa_kit::testing::harness_state;
use pa_wire::{CallSource, ClientMsg, ServerMsg, Tile};
use serde_json::json;

fn has<S>(h: &Harness<'_, S>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

struct Dlg {
    c: CallController,
    out: Vec<Intent>,
}

fn dialogs<'a>(c: CallController) -> Harness<'a, Dlg> {
    let mut h = harness_state((900.0, 700.0), Dlg { c, out: Vec::new() }, |ui, d| {
        let o = d.c.show_dialogs(ui.ctx(), "https://pixels.example/");
        d.out.extend(o);
    });
    h.run();
    h
}

fn open_list(rooms: serde_json::Value) -> CallController {
    let mut c = CallController::new();
    c.on_server_msg(
        &ServerMsg::ActionReady {
            kind: "meetingManager".into(),
            at: Tile { col: 5, row: 6 },
            url: None,
        },
        1,
    );
    c.on_server_msg(&ServerMsg::MeetingRoomList(json!({ "rooms": rooms })), 1);
    c
}

#[test]
fn empty_list_dialog_strings() {
    let mut h = dialogs(open_list(json!([])));
    assert!(has(&h, "Your meeting rooms"));
    assert!(has(&h, "You have no meeting rooms yet."));
    assert!(has(&h, "+ New room"));
    h.get_by_label("+ New room").click();
    h.run();
    h.run();
    // ONE modal at a time: the create dialog REPLACES the list.
    assert!(has(&h, "Create a meeting room"));
    assert!(!has(&h, "You have no meeting rooms yet."));
    assert!(has(&h, "Expires after"));
    assert!(has(&h, "Password (optional, min 8 chars)"));
    assert!(has(&h, "Show password"));
    assert!(has(&h, "🎲 Generate"));
}

#[test]
fn list_rows_copy_and_delete_arming() {
    let rooms = json!([
        {"slug":"abcdefghijkl","label":"","createdAt":1,"expiresAt":4102444800000.0_f64,"hasPassword":true,"expired":false},
        {"slug":"x y","label":"Standup","createdAt":1,"expiresAt":1.0,"hasPassword":false,"expired":true},
    ]);
    let mut h = dialogs(open_list(rooms));
    assert!(has(&h, "Your meeting rooms (2)"));
    // Empty label -> the first 8 characters of the slug, with the lock.
    assert!(has(&h, "abcdefgh 🔒"));
    assert!(has(&h, "Standup"));
    assert!(has(&h, "expired"));
    assert!(has(&h, "expires 2100-01-01") || has(&h, "expires 2099-12-31"));
    // Copy link: the share link is built from the SERVER origin and percent-encodes the slug.
    let copies = h.query_all_by_label("Copy link").count();
    assert_eq!(copies, 2);
    h.query_all_by_label("Copy link").nth(1).unwrap().click();
    h.run();
    assert!(h.state().out.contains(&Intent::Kit(KitIntent::Copy(
        "https://pixels.example/meet/x%20y".into()
    ))));
    assert!(has(&h, "✓ Copied"));
    // Delete is click-to-arm: first click -> Confirm?, no message yet; second sends.
    h.state_mut().out.clear();
    h.query_all_by_label("Delete").next().unwrap().click();
    h.run();
    assert!(has(&h, "Confirm?"));
    assert!(!h.state().out.iter().any(|i| matches!(i, Intent::Send(_))));
    h.get_by_label("Confirm?").click();
    h.run();
    assert!(
        h.state()
            .out
            .contains(&Intent::Send(ClientMsg::MeetingRoomDelete(
                "abcdefghijkl".into()
            )))
    );
    // In flight: the armed button is disabled.
    assert!(h.get_by_label("Confirm?").accesskit_node().is_disabled());
    // The server's refusal resets the row; success removes it.
    h.state_mut().c.on_server_msg(
        &ServerMsg::MeetingRoomDeleted(json!({"slug":"abcdefghijkl","error":"not found"})),
        1,
    );
    h.run();
    assert!(!has(&h, "Confirm?"));
    h.state_mut().c.on_server_msg(
        &ServerMsg::MeetingRoomDeleted(json!({"slug":"abcdefghijkl"})),
        1,
    );
    h.run();
    assert!(!has(&h, "abcdefgh 🔒"));
}

#[test]
fn create_checks_the_minimum_password_inline_then_sends() {
    let mut h = dialogs(open_list(json!([])));
    h.get_by_label("+ New room").click();
    h.run();
    h.run();
    // Generate fills a 12-character password and shows it.
    h.get_by_label("🎲 Generate").click();
    h.run();
    h.run();
    assert!(has(&h, "Hide password"));
    // Type a short password into the field.
    let field = h.get_by_label("Password (optional, min 8 chars)");
    field.click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
    h.get_by_label("Password (optional, min 8 chars)")
        .type_text("short");
    h.run();
    h.get_by_label("Create").click();
    h.run();
    h.run();
    // Inline error, dialog stays open, nothing sent.
    assert!(has(
        &h,
        "Password must be at least 8 characters (or leave it empty)."
    ));
    assert!(has(&h, "Create a meeting room"));
    assert!(!h.state().out.iter().any(|i| matches!(i, Intent::Send(_))));
}

#[test]
fn create_sends_the_request_for_the_kiosk_with_defaults() {
    let mut h = dialogs(open_list(json!([])));
    h.get_by_label("+ New room").click();
    h.run();
    h.run();
    h.get_by_label("Create").click();
    h.run();
    h.run();
    assert!(
        h.state()
            .out
            .contains(&Intent::Send(ClientMsg::MeetingRoomCreate {
                at: Tile { col: 5, row: 6 },
                ttl_days: Some(7),
                password: None,
            }))
    );
    assert!(!has(&h, "Create a meeting room"));
}

#[test]
fn created_result_error_and_link() {
    let mut h = dialogs(CallController::new());
    h.state_mut().c.on_server_msg(
        &ServerMsg::MeetingRoomCreated(
            json!({"error": "weak password (must be 8-128 characters)"}),
        ),
        1,
    );
    h.run();
    h.run();
    assert!(has(
        &h,
        "Could not create the meeting room: weak password (must be 8-128 characters)."
    ));
    h.get_by_label("OK").click();
    h.run();
    // Neither error nor slug: ignored.
    h.state_mut()
        .c
        .on_server_msg(&ServerMsg::MeetingRoomCreated(json!({"expiresAt": 1})), 1);
    h.run();
    assert!(!has(&h, "Meeting room ready"));
    h.state_mut().c.on_server_msg(
        &ServerMsg::MeetingRoomCreated(json!({"slug": "s1", "expiresAt": 1})),
        1,
    );
    h.run();
    h.run();
    assert!(has(&h, "Meeting room ready"));
    assert!(has(&h, "Share this link"));
    h.get_by_label("Copy link").click();
    h.run();
    assert!(h.state().out.contains(&Intent::Kit(KitIntent::Copy(
        "https://pixels.example/meet/s1".into()
    ))));
    assert!(has(&h, "✓ Copied to clipboard."));
    // The dialog stays open; a failed clipboard changes the line.
    assert!(has(&h, "Meeting room ready"));
    h.state_mut().c.dialogs.copy_failed();
    h.run();
    assert!(has(
        &h,
        "Could not copy automatically — the text above is selected, copy it manually."
    ));
}

#[test]
fn join_confirm_dialog() {
    let mut h = dialogs(CallController::new());
    h.state_mut()
        .c
        .on_scene_intent(&SceneCallIntent::ClickMonitor {
            at: Tile { col: 3, row: 4 },
            label: "War room".into(),
        });
    h.run();
    h.run();
    assert!(has(&h, "Join the conference “War room”?"));
    // Cancel changes nothing.
    h.get_by_label("Cancel").click();
    h.run();
    h.run();
    assert!(h.state().out.is_empty());
    assert!(h.state().c.pending().is_none());
    // An unnamed monitor falls back to `Monitor (col, row)`.
    h.state_mut()
        .c
        .on_scene_intent(&SceneCallIntent::ClickMonitor {
            at: Tile { col: 3, row: 4 },
            label: " ".into(),
        });
    h.run();
    h.run();
    assert!(has(&h, "Join the conference “Monitor (3, 4)”?"));
    h.get_by_label("Join").click();
    h.run();
    h.run();
    assert_eq!(
        h.state().out,
        [Intent::Send(ClientMsg::ActionApproach(Tile {
            col: 3,
            row: 4
        }))]
    );
    assert_eq!(
        h.state().c.pending().map(|p| p.label.as_str()),
        Some("Monitor (3, 4)")
    );
}

// --------------------------------------------------------------------------------- call window

fn part(id: &str, local: bool, mic_muted: bool, camera: bool) -> Participant {
    Participant {
        identity: id.into(),
        name: if local {
            "You".into()
        } else {
            id.to_uppercase()
        },
        speaking: false,
        mic_muted,
        camera,
        screen: false,
        is_local: local,
        volume: 0.5,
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

fn monitor_call() -> CallController {
    let mut c = CallController::new();
    c.confirm_join(Tile { col: 3, row: 4 }, "War room");
    c.on_server_msg(
        &ServerMsg::MeetingRoomMembers(json!({"source":"furniture","col":3,"row":4,"video":true,"members":[{"id":1,"name":"a"}]})),
        1,
    );
    c.on_server_msg(
        &ServerMsg::MeetingRoomToken(
            json!({"source":"furniture","col":3,"row":4,"url":"u","token":"t","video":true}),
        ),
        1,
    );
    c.on_call_event(&CallEvent::State(pa_conference::decide::CallState {
        connected: true,
        mic_on: true,
        cam_on: true,
        ..Default::default()
    }));
    c.on_call_event(&CallEvent::Participants(vec![
        part("me", true, false, true),
        part("bob", false, true, false),
    ]));
    c.on_call_event(&CallEvent::Tiles(vec![
        tile("me", true),
        tile("bob", false),
    ]));
    c
}

struct Win {
    c: CallController,
    v: CallView,
    out: Vec<Intent>,
}

fn window<'a>(c: CallController) -> Harness<'a, Win> {
    let mut h = harness_state(
        (1280.0, 720.0),
        Win {
            c,
            v: CallView::default(),
            out: Vec::new(),
        },
        |ui, w| {
            let o = CallWindow::show(ui.ctx(), w.c.state(), &mut w.v, &|_| None);
            let o = w.c.process(o);
            w.out.extend(o);
        },
    );
    h.run();
    h
}

#[test]
fn window_head_bar_and_people() {
    let mut h = window(monitor_call());
    assert!(has(&h, "📹 War room"));
    assert!(has(&h, "· 2 people"));
    assert!(has(&h, "● live"));
    // The bar, in the order of CONFERENCE-100.
    for l in [
        "🎙️ Mic",
        "📷 Cam",
        "🖥️ Share",
        "😃 React",
        "🌫️ Filter",
        "💬 Chat",
        "👥 People",
        "⚙️ Devices",
        "⛶ Full",
        "🚪 Leave",
    ] {
        assert!(has(&h, l), "{l}");
    }
    // Tiles: `You` for ours; the remote's name; its mic-off badge and the initials placeholder.
    assert!(has(&h, "Tile You"));
    assert!(has(&h, "Tile BOB"));
    assert!(has(&h, "🚫"));
    assert!(has(&h, "BO"));
    // Side panel closed at first; People toggles it, pressing it again hides it.
    assert!(!has(&h, "Mute for all"));
    h.get_by_label("👥 People").click();
    h.run();
    h.run();
    assert!(has(&h, "Mute for all"));
    assert!(
        h.get_by_label("Mute for all")
            .accesskit_node()
            .is_disabled(),
        "their mic is already off"
    );
    assert!(has(&h, "50%"));
    h.get_by_label("👥 People").click();
    h.run();
    h.run();
    assert!(!has(&h, "Mute for all"));
}

#[test]
fn window_chat_send_and_controls() {
    let mut h = window(monitor_call());
    h.get_by_label("💬 Chat").click();
    h.run();
    h.run();
    let inp = h.get_by_label("Message the meeting");
    inp.click();
    h.run();
    h.get_by_label("Message the meeting").type_text("  hello  ");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    assert!(h.state().out.contains(&Intent::Chat("hello".into())));
    assert!(h.state().v.draft.is_empty());
    // Mic, Cam, Share, Leave.
    h.get_by_label("🎙️ Mic").click();
    h.get_by_label("📷 Cam").click();
    h.get_by_label("🖥️ Share").click();
    h.run();
    assert!(h.state().out.contains(&Intent::Mic(false)));
    assert!(h.state().out.contains(&Intent::Camera(false)));
    assert!(h.state().out.contains(&Intent::Screen(true)));
    h.state_mut().out.clear();
    h.get_by_label("🚪 Leave").click();
    h.run();
    assert!(
        h.state()
            .out
            .contains(&Intent::Send(ClientMsg::MeetingRoomLeave(Tile {
                col: 3,
                row: 4
            })))
    );
    assert!(h.state().out.contains(&Intent::Disconnect));
    assert!(h.state().c.state().active.is_none());
}

#[test]
fn window_react_popover_sends_one_reaction_and_closes() {
    let mut h = window(monitor_call());
    h.get_by_label("😃 React").click();
    h.run();
    h.run();
    assert!(has(&h, "Reaction"));
    h.get_by_label("Applause").click();
    h.run();
    h.run();
    assert!(h.state().out.contains(&Intent::React("clap".into())));
    assert!(!has(&h, "Reaction"));
}

#[test]
fn window_devices_popover_texts() {
    let mut h = window(monitor_call());
    h.get_by_label("⚙️ Devices").click();
    h.run();
    h.run();
    assert!(has(&h, "No selectable devices."));
    // With two cameras: the camera row appears, the other kinds do not (2+ devices only).
    let dev = |id: &str, l: &str| DeviceInfo {
        id: id.into(),
        label: l.into(),
        is_default: false,
    };
    h.state_mut()
        .c
        .on_call_event(&CallEvent::Devices(DeviceReport {
            cameras: vec![dev("a", "Cam A"), dev("b", "")],
            mics: vec![dev("m", "Mic")],
            cam_id: Some("a".into()),
            ..Default::default()
        }));
    h.run();
    h.run();
    assert!(has(&h, "📷 Camera"));
    assert!(!has(&h, "🎙 Microphone"));
    assert!(!has(&h, "No selectable devices."));
}

#[test]
fn window_filter_picker() {
    let mut h = window(monitor_call());
    h.get_by_label("🌫️ Filter").click();
    h.run();
    h.run();
    assert!(has(&h, "Camera background"));
    for l in [
        "No filter",
        "Blur",
        "Strong blur",
        "Blue",
        "Office",
        "Space",
        "Pick…",
        "🖼️ Choose an image…",
    ] {
        assert!(has(&h, l), "{l}");
    }
    h.get_by_role_and_label(egui::Role::Button, "Office")
        .click();
    h.run();
    h.run();
    assert!(
        h.state()
            .out
            .contains(&Intent::Filter(pa_conference::BgFilter::Office))
    );
    assert!(!has(&h, "Camera background"));
    // Unsupported: every card but `none` is disabled.
    h.state_mut().v.filters_unavailable = Some("no".into());
    h.get_by_label("🌫️ Filter").click();
    h.run();
    h.run();
    assert!(
        h.get_by_role_and_label(egui::Role::Button, "Blur")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !h.get_by_role_and_label(egui::Role::Button, "No filter")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn window_toast_shows_then_goes() {
    let mut h = window(monitor_call());
    h.state_mut().c.set_now(0);
    h.state_mut().c.on_call_event(&CallEvent::Notice(
        "Camera blocked — joined with microphone only.".into(),
    ));
    h.run();
    assert!(has(&h, "Camera blocked — joined with microphone only."));
    h.state_mut().c.set_now(4600);
    h.run();
    assert!(!has(&h, "Camera blocked — joined with microphone only."));
}

#[test]
fn window_not_configured_status_and_no_window_without_a_call() {
    let mut c = CallController::new();
    c.confirm_join(Tile { col: 1, row: 1 }, "");
    c.on_server_msg(
        &ServerMsg::MeetingRoomMembers(
            json!({"source":"furniture","col":1,"row":1,"members":[{"id":1}]}),
        ),
        1,
    );
    c.on_server_msg(
        &ServerMsg::MeetingRoomToken(
            json!({"source":"furniture","col":1,"row":1,"error":"not-configured"}),
        ),
        1,
    );
    assert_eq!(c.state().phase, Phase::Unconfigured);
    let h = window(c);
    assert!(has(&h, "📹 Monitor (1, 1)"));
    assert!(has(&h, "Video not configured on the server."));
    let h2 = window(CallController::new());
    assert!(!has(&h2, "🚪 Leave"));
}

// ------------------------------------------------------------------------------------ popup

fn area_call() -> CallController {
    let mut c = CallController::new();
    c.set_area_names([((10, 10), "Lounge".to_owned())].into());
    c.on_server_msg(
        &ServerMsg::MeetingRoomMembers(json!({"source":"tile","col":10,"row":10,"members":[
            {"id":1,"name":"Me","col":10,"row":10},{"id":2,"name":"Bob","col":30,"row":2}]})),
        1,
    );
    c.on_server_msg(
        &ServerMsg::MeetingRoomToken(
            json!({"source":"tile","col":10,"row":10,"url":"u","token":"t"}),
        ),
        1,
    );
    c.on_call_event(&CallEvent::Tiles(vec![
        tile("me", true),
        tile("bob", false),
        CTile {
            key: "s:1".into(),
            identity: "bob".into(),
            screen: true,
            local: false,
            slot: VideoSlot::default(),
        },
    ]));
    c.on_call_event(&CallEvent::Participants(vec![
        part("me", true, false, true),
        part("bob", false, false, true),
    ]));
    c
}

struct Pop {
    c: CallController,
    v: MiniView,
    out: Vec<Intent>,
}

#[test]
fn mini_popup_texts_and_controls() {
    let mut h = harness_state(
        (1280.0, 720.0),
        Pop {
            c: area_call(),
            v: MiniView::default(),
            out: Vec::new(),
        },
        |ui, p| {
            let o = MiniPopup::show(ui.ctx(), p.c.state(), &mut p.v, &|_| None);
            let o = p.c.process(o);
            p.out.extend(o);
        },
    );
    h.run();
    h.run();
    assert!(has(&h, "🤝 Lounge"));
    assert!(has(&h, "… connecting"));
    assert!(has(&h, "📍 elsewhere in this room: Bob"));
    // The screens container is never shown in the popup: no 🖥 tile.
    assert!(!has(&h, "Tile 🖥 BOB"));
    assert!(has(&h, "Tile You"));
    // Minimise keeps the call, shows the header only.
    h.get_by_label("Minimise (the call keeps running)").click();
    h.run();
    h.run();
    assert!(has(&h, "Restore"));
    assert!(!has(&h, "Microphone"));
    assert!(h.state().c.state().popup_open());
    h.get_by_label("Restore").click();
    h.run();
    h.run();
    assert!(has(&h, "Microphone"));
    // Expand retargets the same call into the full window with no message.
    h.get_by_label("Switch to full meeting view").click();
    h.run();
    h.run();
    assert!(h.state().c.state().window_open());
    assert!(!has(&h, "Microphone"));
    assert!(h.state().out.is_empty());
    assert_eq!(
        h.state().c.state().active.map(|k| k.source),
        Some(CallSource::Tile)
    );
}

#[test]
fn state_defaults_are_an_empty_call() {
    let s = CallState::default();
    assert!(!s.window_open() && !s.popup_open());
    assert_eq!(s.subtitle(), "");
}
