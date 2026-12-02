//! The panels under egui_kittest with a fake roster (no service needed: views are pure).

use std::collections::{BTreeMap, BTreeSet};

use egui::Role;
use egui_kittest::kittest::{NodeT as _, Queryable};
use pa_audio::{DeviceInfo, Devices};
use pa_kit::testing::harness_state;
use pa_mumble::service::VoiceState;
use pa_mumble::{Channel, Roster, Settings, User, perm};
use pa_voice_ui::{
    ActivityKind, ActivityLog, AudioSettings, AudioSettingsPanel, AudioView, Intent, MumblePanel,
    MumblePanelState, MumbleView, Suggestion,
};

struct App {
    state: VoiceState,
    roster: Roster,
    log: ActivityLog,
    settings: Settings,
    devices: Devices,
    muted: BTreeSet<String>,
    volumes: BTreeMap<String, f32>,
    suggestion: Option<Suggestion>,
    st: MumblePanelState,
    intents: Vec<Intent>,
}

fn voice(connected: bool) -> VoiceState {
    VoiceState {
        enabled: true,
        suspended: false,
        connected,
        connecting: false,
        mic_on: true,
        deafened: false,
        mic_gain: 4.0,
        mic_threshold: 0.0,
        master: 1.0,
        channel: 1,
        channel_name: "Lobby".into(),
        registered: false,
        join_alerts: true,
        noise_filter: false,
        host: "m.example".into(),
        error: None,
        notice: None,
        notice_hint: None,
        gave_up: false,
    }
}

fn user(session: u32, name: &str, channel: u32) -> User {
    User {
        session,
        name: name.into(),
        channel,
        self_mute: false,
        self_deaf: false,
        mute: false,
        deaf: false,
        suppress: false,
        user_id: None,
        listening: vec![],
    }
}

fn ch(id: u32, parent: u32, name: &str, position: i32) -> Channel {
    Channel {
        id,
        parent,
        name: name.into(),
        description: None,
        position,
    }
}

fn app(connected: bool) -> App {
    let mut me = user(10, "me", 1);
    me.listening = vec![2];
    let mut roster = Roster {
        channels: vec![
            ch(0, 0, "Root", 0),
            ch(2, 0, "Games", 2),
            ch(1, 0, "Lobby", 1),
            ch(3, 1, "Sub", 0),
        ],
        users: vec![
            user(12, "zed", 1),
            me,
            user(11, "ann", 1),
            user(13, "cy", 2),
        ],
        me: 10,
        ..Default::default()
    };
    roster.permissions.insert(2, perm::LISTEN);
    roster.permissions.insert(3, perm::TRAVERSE);
    App {
        state: voice(connected),
        roster,
        log: ActivityLog::default(),
        settings: Settings::default(),
        devices: Devices {
            inputs: vec![DeviceInfo {
                id: "mic1".into(),
                label: "USB Mic".into(),
                is_default: true,
            }],
            outputs: vec![],
        },
        muted: BTreeSet::new(),
        volumes: BTreeMap::new(),
        suggestion: None,
        st: MumblePanelState::default(),
        intents: Vec::new(),
    }
}

fn run(app: App) -> egui_kittest::Harness<'static, App> {
    let mut h = harness_state((420.0, 900.0), app, |ui, a: &mut App| {
        let view = MumbleView {
            state: &a.state,
            roster: &a.roster,
            log: &a.log,
            settings: &a.settings,
            user_volumes: &a.volumes,
            muted: &a.muted,
            devices: &a.devices,
            chosen_input: "",
            chosen_output: "",
            level: 0.4,
            keychain_available: false,
            password_stored: true,
            passphrase_stored: false,
            suggestion: a.suggestion.as_ref(),
            utc_offset_min: 0,
        };
        let out = MumblePanel::show(ui, &view, &mut a.st);
        a.intents.extend(out);
    });
    h.run();
    h
}

fn drain(h: &mut egui_kittest::Harness<'static, App>) -> Vec<Intent> {
    h.run();
    std::mem::take(&mut h.state_mut().intents)
}

/// The interactive row or button of that name (the text inside it is a label of its own).
fn y(h: &egui_kittest::Harness<'static, App>, label: &str) -> f32 {
    h.get_by_role_and_label(Role::Button, label).rect().top()
}

fn press(h: &mut egui_kittest::Harness<'static, App>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
}

fn combo_value<S>(h: &egui_kittest::Harness<'_, S>, name: &str) -> String {
    h.get_by_role_and_label(Role::ComboBox, name)
        .accesskit_node()
        .value()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn mumble_41_tree_order_members_sorted_and_children_after_their_parent() {
    let h = run(app(true));
    // Channels: Root(0) is the root; children by position then name: Lobby(1), Games(2).
    // Under Lobby: its sub-channel is listed after the members? (members first, then ears).
    let names = ["Root", "Lobby", "Games"];
    let ys: Vec<f32> = names.iter().map(|n| y(&h, n)).collect();
    assert!(ys[0] < ys[1] && ys[1] < ys[2], "{ys:?}");
    // Members of Lobby by name: ann, me, zed.
    let row = |n: &str| h.get_by_role_and_label(Role::ListItem, n).rect().top();
    assert!(row("ann") < row("me") && row("me") < row("zed"));
    // Our own ear in Games: a dashed row under Games, clickable, with the tooltip logic.
    assert!(h.query_by_role_and_label(Role::ListItem, "👂 me").is_some());
}

#[test]
fn mumble_20_clicking_a_channel_joins_it_but_not_our_own() {
    let mut h = run(app(true));
    press(&mut h, "Games");
    press(&mut h, "Lobby");
    let i = drain(&mut h);
    assert_eq!(i.iter().filter(|i| matches!(i, Intent::Join(2))).count(), 1);
    assert!(!i.iter().any(|i| matches!(i, Intent::Join(1))));
}

#[test]
fn mumble_21_42_menu_offers_listen_and_stop_listening_by_permission() {
    let mut h = run(app(true));
    // Games: we hold an ear already -> menu has Join and Stop listening.
    h.get_by_label("Options for Games").click();
    h.run();
    assert!(h.query_by_label("→ Join").is_some());
    assert!(h.query_by_label("👂 Stop listening").is_some());
    assert!(h.query_by_label("👂 Listen").is_none());
    h.get_by_label("👂 Stop listening").click();
    let i = drain(&mut h);
    assert!(i.contains(&Intent::Listen(2, false)));
    // Sub (id 3): no LISTEN permission -> Join only; Lobby (ours): hidden menu entirely unless listen.
    assert!(
        h.query_by_label("Options for Lobby").is_none(),
        "own channel: nothing to offer"
    );
}

#[test]
fn mumble_21_listen_where_permitted_and_not_already_listening() {
    let mut a = app(true);
    a.roster
        .users
        .iter_mut()
        .find(|u| u.session == 10)
        .unwrap()
        .listening
        .clear();
    let mut h = run(a);
    h.get_by_label("Options for Games").click();
    h.run();
    h.get_by_label("👂 Listen").click();
    assert!(drain(&mut h).contains(&Intent::Listen(2, true)));
    // Sub has TRAVERSE only: the menu is Join, no Listen.
    h.get_by_label("Options for Sub").click();
    h.run();
    assert!(h.query_by_label("→ Join").is_some());
    assert!(h.query_by_label("👂 Listen").is_none());
}

#[test]
fn mumble_21_our_own_ear_row_is_clickable_and_removes_the_ear() {
    let mut h = run(app(true));
    h.get_by_role_and_label(Role::ListItem, "👂 me").click();
    assert!(drain(&mut h).contains(&Intent::Listen(2, false)));
}

#[test]
fn mumble_17_18_23_buttons_send_the_opposite_state() {
    let mut h = run(app(true));
    h.get_by_label("🎤 Mic").click();
    h.get_by_label("🔊 Sound").click();
    h.get_by_label("Register me").click();
    let i = drain(&mut h);
    assert!(i.contains(&Intent::Mic(false)));
    assert!(i.contains(&Intent::Deaf(true)));
    assert!(i.contains(&Intent::Register));

    let mut a = app(true);
    a.state.registered = true;
    let h = run(a);
    assert!(
        h.query_by_label("Register me").is_none(),
        "hidden once registered"
    );
}

/// The original keeps the noise filter INSIDE `#pa-mb-sub`, so a dead connection dims it and
/// takes its clicks with the mic controls (`.off{opacity:.4;pointer-events:none}`); only the
/// alerts box sits outside, below the tree, and stays settable. The first native version left
/// both live, from the stylesheet's comment rather than from the markup.
#[test]
fn mumble_54_controls_are_inert_while_not_connected_but_the_alerts_box_is_not() {
    let mut h = run(app(false));
    h.get_by_label("🎤 Mic").click();
    h.get_by_label("Noise filter").click();
    h.get_by_label("Join/leave alerts").click();
    let i = drain(&mut h);
    assert!(!i.iter().any(|i| matches!(i, Intent::Mic(_))));
    assert!(!i.iter().any(|i| matches!(i, Intent::NoiseFilter(_))));
    assert!(i.contains(&Intent::JoinAlerts(false)));

    let mut h = run(app(true));
    h.get_by_label("Noise filter").click();
    assert!(
        drain(&mut h).contains(&Intent::NoiseFilter(true)),
        "settable once connected"
    );
}

#[test]
fn mumble_45_status_line_and_notice() {
    let mut a = app(false);
    a.state.host = String::new();
    let h = run(a);
    assert!(h.query_by_label("Not configured — open ⚙").is_some());
    let mut a = app(true);
    a.state.notice = Some("Permission denied".into());
    a.state.notice_hint = Some("ask a server admin to register your certificate".into());
    let h = run(a);
    assert!(h.query_by_label("Connected — m.example").is_some());
    assert!(
        h.query_by_label("Permission denied — ask a server admin to register your certificate.")
            .is_some()
    );
}

#[test]
fn mumble_35_local_mute_button() {
    let mut a = app(true);
    a.muted.insert("ann".into());
    let mut h = run(a);
    h.get_by_label("Unmute ann for me").click();
    h.get_by_label("Mute zed for me").click();
    let i = drain(&mut h);
    assert!(i.contains(&Intent::UserMute("ann".into(), false)));
    assert!(i.contains(&Intent::UserMute("zed".into(), true)));
    assert!(
        h.query_by_label("Mute me for me").is_none(),
        "no controls on our own row"
    );
}

#[test]
fn mumble_43_activity_tab_badge_empty_text_and_rows() {
    let mut a = app(true);
    a.log
        .push(1_000_000, "ann", ActivityKind::Joined, None, None, false);
    a.log
        .push(2_000_000, "zed", ActivityKind::Muted, None, None, true);
    let mut h = run(a);
    assert!(h.query_by_label("Activity (2)").is_some());
    h.get_by_label("Activity (2)").click();
    h.run();
    h.run();
    assert!(
        h.query_by_label("Activity").is_some(),
        "seen: the badge is gone"
    );
    assert!(h.query_by_label("🎤 muted by admin").is_some());
    let t = |l: &str| h.get_by_role_and_label(Role::Label, l).rect().top();
    assert!(t("🎤 muted by admin") < t("joined"), "newest first");
    let mut a = app(true);
    a.st.tab = pa_voice_ui::Tab::Activity;
    let h = run(a);
    assert!(h.query_by_label("Nothing has happened yet.").is_some());
    let mut a = app(false);
    a.st.tab = pa_voice_ui::Tab::Activity;
    let h = run(a);
    assert!(h.query_by_label("Not connected.").is_some());
}

#[test]
fn mumble_36_slider_and_readouts() {
    let h = run(app(true));
    assert!(h.query_by_label("4.0x").is_some());
    // Only the boost has a number beside it in the original; Volume and Threshold have none.
    assert!(h.query_by_label("0%").is_none());
    assert!(
        h.query_by_role_and_label(Role::Slider, "Mic boost")
            .is_some()
    );
    assert_eq!(
        combo_value(&h, "Mic"),
        "USB Mic",
        "the default device is shown for ''"
    );
    assert_eq!(combo_value(&h, "Speaker"), "—");
}

#[test]
fn mumble_48_settings_view_validates_and_sends_a_patch() {
    let mut h = run(app(true));
    h.get_by_label("Mumble settings").click();
    h.run();
    assert!(h.query_by_label("Connect on start").is_some());
    assert!(
        h.query_by_label_contains("No system keychain").is_some(),
        "warning shows when there is no keychain"
    );
    let server = || (Role::TextInput, "Server");
    h.get_by_role_and_label(server().0, server().1).focus();
    h.get_by_role_and_label(server().0, server().1)
        .type_text("  m2.example ");
    h.run();
    // A bad port: an alert, nothing saved.
    // The form is longer than the window, as in the original: save is at its end.
    h.state_mut().st.draft.port = "99999".into();
    h.get_by_label("Save Mumble settings").scroll_to_me();
    h.run();
    h.get_by_label("Save Mumble settings").click();
    let i = drain(&mut h);
    assert!(
        i.iter().any(
            |i| matches!(i, Intent::Alert { message, .. } if message.starts_with("Port must"))
        )
    );
    assert!(!i.iter().any(|i| matches!(i, Intent::Save(_))));
    h.state_mut().st.draft.port = String::new();
    h.get_by_label("Save Mumble settings").click();
    let i = drain(&mut h);
    let patch = i
        .iter()
        .find_map(|i| {
            if let Intent::Save(p) = i {
                Some(p.clone())
            } else {
                None
            }
        })
        .expect("saved");
    assert_eq!(patch["host"], "m2.example");
    assert_eq!(patch["port"], 64738);
    assert!(!h.state().st.settings_open, "Save closes the form");
}

#[test]
fn mumble_49_server_suggestion_fills_an_empty_host() {
    let mut a = app(false);
    a.suggestion = Some(Suggestion {
        host: "m.example".into(),
        port: 64739,
        channel: Some("Lobby".into()),
    });
    let mut h = run(a);
    h.get_by_label("Mumble settings").click();
    h.run();
    h.get_by_label("Use m.example:64739").click();
    h.run();
    let d = &h.state().st.draft;
    assert_eq!(
        (d.host.as_str(), d.port.as_str(), d.channel.as_str()),
        ("m.example", "64739", "Lobby")
    );
}

#[test]
fn mumble_01_watch_level_follows_connection_and_is_released_on_hide() {
    let mut h = run(app(true));
    assert!(drain(&mut h).contains(&Intent::WatchLevel(true)));
    assert!(
        h.state_mut()
            .st
            .hidden()
            .contains(&Intent::WatchLevel(false))
    );
    assert!(h.state_mut().st.hidden().is_empty(), "released once");
}

#[test]
fn mumble_02_enable_switch() {
    let mut h = run(app(true));
    h.get_by_label("Mumble voice").click();
    assert!(drain(&mut h).contains(&Intent::Enable(false)));
}

// ---- the audio settings panel ----------------------------------------------------------------

struct AudioApp {
    view: AudioView,
    intents: Vec<Intent>,
}

fn audio(view: AudioView) -> egui_kittest::Harness<'static, AudioApp> {
    let mut h = harness_state(
        (420.0, 400.0),
        AudioApp {
            view,
            intents: vec![],
        },
        |ui, a: &mut AudioApp| {
            let out = AudioSettingsPanel::show(ui, &a.view);
            a.intents.extend(out);
        },
    );
    h.run();
    h
}

fn devices() -> Devices {
    Devices {
        inputs: vec![
            DeviceInfo {
                id: "a".into(),
                label: "Alpha".into(),
                is_default: false,
            },
            DeviceInfo {
                id: "b".into(),
                label: String::new(),
                is_default: false,
            },
        ],
        outputs: vec![],
    }
}

#[test]
fn conference_76_rows_default_entry_and_empty_list() {
    let h = audio(AudioView {
        settings: AudioSettings {
            mic_id: "gone".into(),
            ..AudioSettings::default()
        },
        devices: devices(),
        ..AudioView::default()
    });
    assert_eq!(
        combo_value(&h, "Mic"),
        "System default",
        "a missing stored id selects it"
    );
    assert_eq!(
        combo_value(&h, "Speaker"),
        "—",
        "no outputs: a disabled dash"
    );
    for l in ["Mic sens.", "Volume", "Threshold"] {
        assert!(h.query_by_role_and_label(Role::Slider, l).is_some(), "{l}");
    }
    assert!(
        h.query_by_role_and_label(Role::ProgressIndicator, "Level")
            .is_some()
    );
    assert!(h.query_by_label("Test").is_some());
    // The original's Audio popover shows no number beside its sliders (`#pa-as` has no `.val`).
    assert!(h.query_by_label("1.0x").is_none());
}

#[test]
fn conference_76_test_button_states() {
    let mut h = audio(AudioView {
        call_live: true,
        ..AudioView::default()
    });
    h.get_by_label("Test").click();
    h.run();
    assert!(
        h.state().intents.is_empty(),
        "disabled while a call feeds the meter"
    );
    let mut h = audio(AudioView::default());
    h.get_by_label("Test").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::AudioTest(true)]);
    let h = audio(AudioView {
        testing: true,
        ..AudioView::default()
    });
    assert!(h.query_by_label("Stop").is_some());
    let h = audio(AudioView {
        test_failed: true,
        ..AudioView::default()
    });
    assert!(h.query_by_label("No mic").is_some());
}

// ---- the hotkey recorder as a widget ----------------------------------------------------------

struct RecApp {
    rec: pa_voice_ui::HotkeyRecorder,
    value: String,
}

fn press_key(
    h: &mut egui_kittest::Harness<'_, RecApp>,
    key: egui::Key,
    modifiers: egui::Modifiers,
) {
    h.input_mut().events.push(egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    });
    h.run();
}

#[test]
fn mumble_58_recorder_widget_swallows_keys_stores_blurs_and_clears() {
    let mut h = harness_state(
        (420.0, 120.0),
        RecApp {
            rec: Default::default(),
            value: "Ctrl+M".into(),
        },
        |ui, a: &mut RecApp| {
            a.rec
                .show(ui, "Mute microphone hotkey", &mut a.value, "(none)", false);
        },
    );
    h.run();
    let field = || (Role::TextInput, "Mute microphone hotkey");
    h.get_by_role_and_label(field().0, field().1).click();
    h.run();
    assert!(h.state().rec.active);
    // A half-pressed combo is ignored and the field keeps recording.
    press_key(&mut h, egui::Key::M, egui::Modifiers::NONE);
    assert_eq!(h.state().value, "Ctrl+M");
    assert!(h.state().rec.active);
    // A valid combo stores the canonical string and blurs.
    press_key(
        &mut h,
        egui::Key::K,
        egui::Modifiers {
            ctrl: true,
            shift: true,
            command: true,
            ..Default::default()
        },
    );
    assert_eq!(h.state().value, "Ctrl+Shift+K");
    h.run();
    assert!(!h.state().rec.active);
    // Click again: Backspace clears, Escape keeps and blurs.
    h.get_by_role_and_label(field().0, field().1).click();
    h.run();
    press_key(&mut h, egui::Key::Backspace, egui::Modifiers::NONE);
    assert_eq!(h.state().value, "");
    press_key(&mut h, egui::Key::Escape, egui::Modifiers::NONE);
    h.run();
    assert!(!h.state().rec.active);
}
