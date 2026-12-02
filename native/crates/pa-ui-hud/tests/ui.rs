//! The chrome driven through AccessKit (egui_kittest): strings, order and emitted intents against
//! a real `pa_scene::Scene` view (ui.md 3.14, 3.15, 3.17, 3.22; scene.md 3.18, 3.19, 3.23).

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pa_kit::testing::harness_state;
use pa_kit::{KitIntent, ModalStack};
use pa_scene::{ChatEvent, Scene, SceneIntent, Tooltip};
use pa_ui_hud::chat::Now;
use pa_ui_hud::{Hud, HudState, Intent};
use pa_wire::{ClientMsg, ServerMsg, ViewerIdentity};
use serde_json::json;

struct App {
    scene: Scene,
    hud: HudState,
    stack: ModalStack,
    out: Vec<Intent>,
    kit: Vec<KitIntent>,
    tip: Option<Tooltip>,
}

fn identity(admin: bool) -> ServerMsg {
    ServerMsg::ViewerIdentity(ViewerIdentity {
        user_id: "ada".into(),
        username: "Ada".into(),
        is_admin: admin,
        ..ViewerIdentity::default()
    })
}

fn app<'a>() -> Harness<'a, App> {
    let mut scene = Scene::new("uponu");
    scene.on_message(identity(false));
    let mut h = harness_state(
        (1400.0, 813.0),
        App {
            scene,
            hud: HudState::default(),
            stack: ModalStack::default(),
            out: Vec::new(),
            kit: Vec::new(),
            tip: None,
        },
        |ui, a| {
            let mut view = a.scene.view().clone();
            view.overlays.tooltip = a.tip.clone();
            let out = Hud::show(ui.ctx(), &view, &mut a.hud);
            a.out.extend(out);
            a.stack.show(ui.ctx(), &mut a.kit);
        },
    );
    h.run();
    h
}

fn now(ms: f64) -> Now {
    Now {
        mono_ms: ms,
        epoch_ms: 0.0,
    }
}

fn chat(text: &str) -> Intent {
    Intent::Send(ClientMsg::Chat { text: text.into() })
}

fn type_and_enter(h: &mut Harness<'_, App>, text: &str) {
    h.get_by_label("Chat message").focus();
    h.run();
    h.get_by_label("Chat message").type_text(text);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn ui_52_the_chat_starts_closed_opens_from_the_strip_and_sends_a_line() {
    let mut h = app();
    assert!(h.query_by_label("Chat message").is_none(), "starts closed");
    h.get_by_label("Chat").click();
    h.run();
    assert!(h.state().hud.chat.open);
    assert!(
        h.get_by_label("Chat message").is_focused(),
        "opening focuses the input"
    );
    type_and_enter(&mut h, "hello world");
    assert_eq!(h.state().out, vec![chat("hello world")]);
    assert_eq!(h.state().hud.chat.input, "");
    assert_eq!(h.state().hud.chat.history, ["hello world"]);
    // The strip button is a toggle.
    h.get_by_label("Chat").click();
    h.run();
    assert!(h.query_by_label("Chat message").is_none());
}

#[test]
fn ui_53_commands_are_routed_in_the_typescript_order() {
    let mut h = app();
    h.get_by_label("Chat").click();
    h.run();
    type_and_enter(&mut h, "/race hard");
    type_and_enter(&mut h, "/nosuch");
    type_and_enter(&mut h, "/add bob pw123456");
    type_and_enter(&mut h, "/help");
    type_and_enter(&mut h, "/reload");
    type_and_enter(&mut h, "/matrix nonsense");
    let st = h.state();
    assert_eq!(
        st.out,
        vec![
            Intent::Send(ClientMsg::Command {
                name: "race".into(),
                args: "hard".into()
            }),
            Intent::Reload,
        ]
    );
    let sys: Vec<&str> = st.hud.chat.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        sys,
        [
            "Unknown command: /nosuch. Try /help.",
            "/add is for admins only.",
            "Commands: /help, /race, /season, /afk, /users, /matrix, /reload. Use /help <command> for details.",
            "Reloading\u{2026}",
            "Usage: /matrix [@user:server]",
        ]
    );
    // Local lines are in the log on screen, in that order.
    h.run();
    let a = h
        .get_by_label_contains("Unknown command: /nosuch")
        .rect()
        .top();
    let b = h.get_by_label_contains("Reloading").rect().top();
    assert!(a < b);
}

#[test]
fn ui_53_up_down_and_tab_in_the_input() {
    let mut h = app();
    h.get_by_label("Chat").click();
    h.run();
    type_and_enter(&mut h, "first");
    type_and_enter(&mut h, "second");
    h.get_by_label("Chat message").focus();
    h.run();
    h.key_press(Key::ArrowUp);
    h.run();
    assert_eq!(h.state().hud.chat.input, "second");
    h.key_press(Key::ArrowUp);
    h.run();
    assert_eq!(h.state().hud.chat.input, "first");
    h.key_press(Key::ArrowDown);
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(h.state().hud.chat.input, "");
    // TAB completes a unique prefix with a trailing space and lists an ambiguous one.
    h.get_by_label("Chat message").type_text("/se");
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert_eq!(h.state().hud.chat.input, "/season ");
    // Escape clears the input and gives the keyboard back to the world.
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(h.state().hud.chat.input, "");
    assert!(!h.state().hud.wants_keyboard());
}

#[test]
fn ui_53_the_input_stops_at_200_units() {
    let mut h = app();
    h.get_by_label("Chat").click();
    h.run();
    h.get_by_label("Chat message").focus();
    h.run();
    h.get_by_label("Chat message").type_text(&"a".repeat(250));
    h.run();
    assert_eq!(h.state().hud.chat.input.encode_utf16().count(), 200);
    // The surrogate-pair case is `chat_input_cap_counts_utf16_units`; the test fonts here have no
    // emoji for egui's own `TextEdit`, which is the one place egui draws text.
}

#[test]
fn ui_57_ui_59_ui_60_lines_arrive_in_order_ambient_and_history() {
    let mut h = app();
    h.get_by_label("Chat").click();
    h.run();
    let t = now(100.0);
    let st = h.state_mut();
    for ev in [
        ChatEvent::History(vec![pa_wire::ChatLine {
            from: "Bob".into(),
            text: "old".into(),
            id: None,
            at: 60_000.0,
            ambient: false,
        }]),
        ChatEvent::Line {
            from: "Ada".into(),
            text: "see https://a.example/x, ok".into(),
            at: Some(120_000.0),
            ambient: false,
        },
        ChatEvent::Line {
            from: "Talking object".into(),
            text: "tick".into(),
            at: None,
            ambient: true,
        },
        ChatEvent::System("Bob joined".into()),
    ] {
        st.hud.chat.on_event(&ev, t);
    }
    h.run();
    let y = |h: &Harness<'_, App>, s: &str| h.get_by_label_contains(s).rect().top();
    let (a, b, c, d) = (
        y(&h, "Bob: old"),
        y(&h, "Ada: see https://a.example/x, ok"),
        y(&h, "Talking object: tick"),
        y(&h, "Bob joined"),
    );
    assert!(a < b && b < c && c < d);
    assert!(
        h.get_by_label_contains("00:01 Bob: old").rect().width() > 0.0,
        "HH:MM then the sender"
    );
    assert!(h.query_by_label_contains("00:02 Ada").is_some());
}

#[test]
fn ui_61_unread_dot_is_cleared_by_opening_and_exclusive_with_the_online_list() {
    let mut h = app();
    h.state_mut().hud.chat.on_event(
        &ChatEvent::Line {
            from: "Bob".into(),
            text: "hi".into(),
            at: None,
            ambient: false,
        },
        now(0.0),
    );
    h.run();
    assert!(h.state().hud.chat.unread);
    h.get_by_label("Chat").click();
    h.run();
    assert!(!h.state().hud.chat.unread && h.state().hud.chat.open);
    // The online list closes the chat, the chat closes the online list.
    h.get_by_label("Who is online").click();
    h.run();
    assert!(h.state().hud.online.open && !h.state().hud.chat.open);
    h.get_by_label("Chat").click();
    h.run();
    assert!(h.state().hud.chat.open && !h.state().hud.online.open);
    // Enter opens the chat from anywhere nothing else owns the keyboard.
    h.get_by_label("Chat").click();
    h.run();
    assert!(!h.state().hud.chat.open);
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().hud.chat.open);
}

#[test]
fn ui_62_online_list_titles_rows_order_and_marks() {
    let mut h = app();
    let msg = json!({"type": "onlineUsers", "users": [
        {"userId": "bob", "name": "Bob", "zone": "other", "zoneLabel": "Elsewhere", "isAdmin": false, "voice": ""},
        {"userId": "ada", "name": "Ada", "zone": "uponu", "zoneLabel": "Uponu", "isAdmin": true, "voice": "Lobby"},
        {"userId": "cy", "name": "Cy", "zone": "uponu", "zoneLabel": "Uponu", "isAdmin": false},
    ]});
    assert!(h.state_mut().hud.on_scene_intent(
        &SceneIntent::Deliver(ServerMsg::OnlineUsers(msg)),
        &mut ModalStack::default()
    ));
    assert_eq!(
        h.state().hud.online.title(),
        "Online (3)",
        "counts while closed"
    );
    h.get_by_label("Who is online").click();
    h.run();
    h.get_by_label("Online (3)");
    let y = |h: &Harness<'_, App>, s: &str| h.get_by_label(s).rect().top();
    let (ada, cy, bob) = (y(&h, "Ada \u{2605} (you)"), y(&h, "Cy"), y(&h, "Bob"));
    assert!(
        ada < cy && cy < bob,
        "this zone first, the server order inside each half"
    );
    h.get_by_label("\u{1F3A7} Lobby");
    // Closing from the head chip.
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().hud.online.open);
    // An empty roster.
    h.state_mut().hud.online.users.clear();
    h.get_by_label("Who is online").click();
    h.run();
    h.get_by_label("Online (0)");
    h.get_by_label("Nobody online.");
}

#[test]
fn ui_26_scene_09_portal_picker_sends_portal_go_and_closes() {
    let mut h = app();
    h.state_mut()
        .scene
        .on_message(ServerMsg::PortalOptions(vec![
            ("raceway".into(), "Raceway".into()),
            ("monza".into(), "Monza".into()),
        ]));
    h.run();
    h.get_by_label("\u{1F6AA} Travel to\u{2026}");
    let (a, b) = (
        h.get_by_label("Raceway").rect().top(),
        h.get_by_label("Monza").rect().top(),
    );
    assert!(a < b, "one button per destination, in order");
    h.get_by_label("Monza").click();
    h.run();
    assert_eq!(h.state().out, vec![Intent::PortalGo("monza".into())]);
    // The app hands the intent to the scene, which closes the picker and sends the message.
    let out = h.state_mut().scene.portal_go("monza");
    assert_eq!(
        out,
        vec![SceneIntent::Send(ClientMsg::PortalGo("monza".into()))]
    );
    assert!(h.state().scene.view().portal_picker.is_none());

    // Cancel.
    h.state_mut().out.clear();
    h.state_mut()
        .scene
        .on_message(ServerMsg::PortalOptions(vec![(
            "raceway".into(),
            "Raceway".into(),
        )]));
    h.run();
    h.run(); // the card settles in the middle once its size is known
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(h.state().out, vec![Intent::PortalCancel]);
    h.state_mut().scene.portal_cancel();
    assert!(h.state().scene.view().portal_picker.is_none());
}

#[test]
fn ui_64_scene_34_tooltip_shows_activity_name_channel_work_and_fuel() {
    let mut h = app();
    h.state_mut().tip = Some(Tooltip {
        id: 3,
        world: (100.0, 100.0),
        screen: (700, 400),
        act: Some("Needs approval".into()),
        name: "ada-Agent".into(),
        dot: Some("#ffcc00"),
        voice: Some("\u{1F3A7} Lobby".into()),
        work: Some(("\u{1F7E2}", "Working")),
        fuel: Some((42.0, "#4caf3f")),
    });
    h.run();
    let act = h.get_by_label("Needs approval").rect();
    let name = h.get_by_label("ada-Agent").rect();
    let voice = h.get_by_label("\u{1F3A7} Lobby").rect();
    assert!(
        act.top() < name.top() && name.top() < voice.top(),
        "activity, name, channel"
    );
    assert!(
        act.center().x < 760.0 && act.center().x > 640.0,
        "centred over the anchor"
    );
    assert!(voice.bottom() < 400.0 + 4.0, "hung above the anchor");
    h.get_by_label("\u{1F7E2}");
    h.state_mut().tip = None;
    h.run();
    assert!(h.query_by_label("Needs approval").is_none());
}

/// The world is drawn to the right of the left docked window, so what hangs over a character
/// moves with it: reported as a tooltip standing far left of its character with Matrix docked.
#[test]
fn ui_64_the_tooltip_follows_the_world_past_the_left_dock() {
    let mut h = app();
    h.state_mut().tip = Some(Tooltip {
        id: 3,
        world: (100.0, 100.0),
        screen: (300, 400),
        act: None,
        name: "Ada".into(),
        dot: None,
        voice: None,
        work: None,
        fuel: None,
    });
    h.run();
    let free = h.get_by_label("Ada").rect().center().x;
    assert!((free - 300.0).abs() < 2.0, "no dock: over the anchor, {free}");
    h.state_mut().hud.dock_l = 520.0;
    h.run();
    h.run();
    let docked = h.get_by_label("Ada").rect().center().x;
    assert!(
        (docked - 820.0).abs() < 2.0,
        "the dock's width to the right, {docked}"
    );
}

fn click_at(h: &mut Harness<'_, App>, p: egui::Pos2) {
    h.hover_at(p);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run();
}

/// UI-57: only http(s) links, opened through the app (`KitIntent::OpenLink`), the rest is text.
#[test]
fn ui_57_a_link_in_a_chat_line_asks_the_app_to_open_it() {
    let mut h = app();
    h.get_by_label("Chat").click();
    h.run();
    h.state_mut().hud.chat.on_event(
        &ChatEvent::Line {
            from: "Ada".into(),
            text: "see https://a.example/x and javascript:alert(1)".into(),
            at: Some(60_000.0),
            ambient: false,
        },
        now(0.0),
    );
    h.run();
    let r = h.get_by_label_contains("Ada: see").rect();
    // "00:01 Ada: see https://a.example/x and javascript:alert(1)": the link is the 15th to 34th
    // character of 58.
    let x = r.left() + r.width() * (24.0 / 58.0);
    click_at(&mut h, egui::pos2(x, r.center().y));
    assert_eq!(
        h.state().out,
        vec![Intent::Kit(KitIntent::OpenLink(
            "https://a.example/x".into()
        ))]
    );
    h.state_mut().out.clear();
    click_at(&mut h, egui::pos2(r.right() - 6.0, r.center().y));
    assert!(
        h.state().out.is_empty(),
        "javascript: is text, never a link"
    );
}

/// UI-57: a long log follows its newest line, and a system line always shows.
#[test]
fn ui_57_the_log_follows_the_newest_line() {
    let mut h = app();
    h.get_by_label("Chat").click();
    h.run();
    for i in 0..60 {
        h.state_mut().hud.chat.add_chat_line(
            "Bob",
            &format!("line {i}"),
            Some(60_000.0),
            false,
            now(0.0),
        );
    }
    h.run();
    h.run();
    let input = h.get_by_label("Chat message").rect();
    let last = h.get_by_label_contains("line 59").rect();
    assert!(
        last.bottom() <= input.top() + 1.0 && last.top() > 0.0,
        "{last:?} above {input:?}"
    );
    // Scroll away from the bottom with the wheel, then a system line brings it back.
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 600.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    });
    h.hover_at(egui::pos2(100.0, input.top() - 100.0));
    h.run();
    h.state_mut().hud.chat.add_system_line("pinned", now(0.0));
    h.run();
    h.run();
    let sys = h.get_by_label_contains("pinned").rect();
    assert!(
        sys.bottom() <= input.top() + 1.0 && sys.top() > 0.0,
        "{sys:?}"
    );
}

/// UI-52: the grip on the top-right corner: right makes the panel wider, up makes the log taller,
/// with the minimums of the TS; the host is told to persist the size.
#[test]
fn ui_52_the_resize_grip_widens_and_raises_the_log_within_its_limits() {
    let mut h = app();
    h.get_by_label("Chat").click();
    h.run();
    h.run();
    let input = h.get_by_label("Chat message").rect();
    // The log is 260 px high plus its frame (2 x 8 margin, 2 x 2 border), a 7 px gap above the input.
    // The field's own rect is inside its 10 px margin and 2 px border.
    let log_top = input.top() - 12.0 - 7.0 - (260.0 + 16.0 + 4.0);
    let grip = egui::pos2(10.0 + 480.0 - 11.0, log_top + 11.0);
    h.hover_at(grip);
    h.drag_at(grip);
    h.run();
    let to = grip + egui::vec2(80.0, -50.0);
    h.hover_at(to);
    h.run();
    h.drop_at(to);
    h.run();
    let c = &h.state().hud.chat;
    assert!(c.width > 480.0 + 40.0, "wider: {}", c.width);
    assert!(c.log_height > 260.0 + 25.0, "taller: {}", c.log_height);
    assert_eq!(
        h.state_mut()
            .hud
            .take_chat_size_changed()
            .map(|s| s.0 > 480.0),
        Some(true)
    );
    assert_eq!(
        h.state_mut().hud.take_chat_size_changed(),
        None,
        "reported once"
    );
    // A size below the minimums is drawn at the minimums (220 px wide, a 64 px log).
    h.state_mut().hud.chat.width = 20.0;
    h.state_mut().hud.chat.log_height = 5.0;
    h.run();
    assert!(
        h.get_by_label("Chat message").rect().width() > 100.0,
        "drawn at no less than the minimum"
    );
}
