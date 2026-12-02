//! The shell's state machine and its files: window policy, close-to-tray, reveal, the quit
//! sequence, navigation, the tray model and events, unread, liveness, the state files and
//! `probeServer`.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_platform::Platform;
use pa_platform::paths::HostOs;
use pa_platform::tray::{TrayEvent, TrayHost, TrayItem, VoiceState, ids};
use pa_shell::{
    CloseAction, Config, Intent, Navigation, Prefs, START_ORDER, Shell, StartStep, WindowControl,
    pref_keys,
};
use serde_json::json;

fn platform(host: bool) -> Platform {
    platform_with_tray(host)
}

fn shell_with(
    tag: &str,
    stored: Option<bool>,
    host: bool,
    os: HostOs,
) -> (Shell, pa_platform::AppPaths) {
    let paths = temp_paths(tag);
    if let Some(b) = stored {
        Config::set_close_to_tray(&paths, b).unwrap();
    }
    (Shell::with_os(&platform(host), paths.clone(), os), paths)
}

#[test]
fn shell_01_identity_is_the_native_one_and_the_data_dir_is_a_constant() {
    use pa_shell::identity::*;
    assert_eq!(DISPLAY_NAME, "Pixel Agents");
    assert_eq!(DATA_DIR_NAME, "pixel-agents-native");
    assert_eq!(APP_ID, "org.pixelagents.native");
    assert_eq!(EXECUTABLE, "pixel-agents-native");
    assert_eq!(DESKTOP_FILE, format!("{APP_ID}.desktop"));
    // Neither the Electron directory nor its legacy one (they would share a single-instance lock).
    assert_ne!(DATA_DIR_NAME, "pixel-agents");
    assert!(!DATA_DIR_NAME.contains('/'));
}

#[test]
fn shell_04_window_policy() {
    assert_eq!(pa_shell::WINDOW_SIZE, (1280, 800));
    assert_eq!(pa_shell::WINDOW_BACKGROUND, "#14161c");
    assert_eq!(pa_shell::WINDOW_TITLE, "pixel-agents \u{b7} MetroCity");
    assert_eq!(pa_shell::WINDOW_TITLE, "pixel-agents \u{00B7} MetroCity");
    const { assert!(!pa_shell::WINDOW_HAS_MENU_BAR) };
}

#[test]
fn shell_05_start_up_order() {
    let at = |s: StartStep| START_ORDER.iter().position(|x| *x == s).unwrap();
    // The lock is keyed off the data directory, so it is first; trust before any connection;
    // the close preference before the window can close; the tray after the window.
    assert_eq!(at(StartStep::SingleInstance), 0);
    assert!(at(StartStep::TrustStore) < at(StartStep::Window));
    assert!(at(StartStep::CloseToTray) < at(StartStep::Window));
    assert!(at(StartStep::Window) < at(StartStep::Tray));
    assert!(at(StartStep::Tray) < at(StartStep::TrayRules));
    // TimeTracking polls with no window and no user action.
    assert!(at(StartStep::TimeTracking) < at(StartStep::Window));
    assert_eq!(START_ORDER.len(), 9);
}

#[test]
fn shell_07_close_to_tray_default_is_off() {
    let (mut s, _) = shell_with("c2t-default", None, true, HostOs::Linux);
    assert!(!s.close_to_tray());
    assert_eq!(s.on_close_requested(), CloseAction::Quit);
}

#[test]
fn shell_07_a_stored_true_with_a_working_tray_hides_instead_of_closing() {
    let (mut s, _) = shell_with("c2t-on", Some(true), true, HostOs::Linux);
    assert!(s.close_to_tray());
    assert_eq!(s.on_close_requested(), CloseAction::Hide);
    assert_eq!(s.close(), vec![Intent::Hide]);
}

#[test]
fn shell_07_no_tray_host_forces_it_off_and_leaves_the_stored_value_alone() {
    let (mut s, paths) = shell_with("c2t-nohost", Some(true), false, HostOs::Linux);
    assert!(!s.close_to_tray(), "forced off for this run");
    assert!(
        s.stored_close_to_tray(),
        "the stored preference is not rewritten"
    );
    assert_eq!(Config::read(&paths).close_to_tray, Some(true));
    assert_eq!(s.on_close_requested(), CloseAction::Quit);
    // A tray that comes back next launch honours the stored value.
    let s2 = Shell::with_os(&platform(true), paths, HostOs::Linux);
    assert!(s2.close_to_tray());
}

#[test]
fn shell_07_the_force_is_not_sticky_a_later_toggle_sets_it_again() {
    let (mut s, paths) = shell_with("c2t-sticky", Some(true), false, HostOs::Linux);
    assert!(!s.close_to_tray());
    let out = s.on_tray_event(&TrayEvent::Activated(ids::CLOSE_TO_TRAY.into()));
    assert!(s.close_to_tray());
    assert_eq!(Config::read(&paths).close_to_tray, Some(true));
    // The menu is rebuilt rather than trusting the item's own tick.
    let [Intent::TrayMenu(items)] = out.as_slice() else {
        panic!("{out:?}")
    };
    assert!(items.iter().any(
        |i| matches!(i, TrayItem::Check { id, checked: true, .. } if id == ids::CLOSE_TO_TRAY)
    ));
    // And off again.
    s.on_tray_event(&TrayEvent::Activated(ids::CLOSE_TO_TRAY.into()));
    assert!(!s.close_to_tray());
    assert_eq!(Config::read(&paths).close_to_tray, Some(false));
}

#[test]
fn shell_07_late_probe_and_tray_failure_rules() {
    let (mut s, _) = shell_with("c2t-late", Some(true), true, HostOs::Linux);
    s.tray_probed(TrayHost::Unknown);
    s.tray_probed(TrayHost::Present);
    assert!(s.close_to_tray(), "only an outright absence has an effect");
    s.tray_probed(TrayHost::Absent);
    assert!(!s.close_to_tray());
    let (mut s, _) = shell_with("c2t-icon", Some(true), true, HostOs::Linux);
    s.tray_unavailable(false); // the icon asset did not decode
    assert!(!s.close_to_tray());
}

#[test]
fn shell_07_a_real_quit_is_never_intercepted() {
    let (mut s, _) = shell_with("c2t-quit", Some(true), true, HostOs::Linux);
    assert_eq!(s.on_close_requested(), CloseAction::Hide);
    s.quit();
    assert!(s.quitting());
    assert_eq!(s.on_close_requested(), CloseAction::Quit);
}

#[test]
fn shell_08_quit_sequence_and_window_all_closed() {
    let (mut s, _) = shell_with("quit", None, true, HostOs::Linux);
    assert_eq!(
        s.quit(),
        vec![
            Intent::ShutdownVoice,
            Intent::ShutdownTimeTracking,
            Intent::DestroyTray,
            Intent::Quit
        ]
    );
    // Every platform but macOS quits when the last window closes.
    let (mut s, _) = shell_with("wac-linux", None, true, HostOs::Linux);
    assert_eq!(s.window_all_closed().last(), Some(&Intent::Quit));
    let (mut s, _) = shell_with("wac-win", None, true, HostOs::Windows);
    assert_eq!(s.window_all_closed().last(), Some(&Intent::Quit));
    let (mut s, _) = shell_with("wac-mac", None, true, HostOs::MacOs);
    assert!(s.window_all_closed().is_empty());
}

#[test]
fn shell_09_macos_close_hides_and_activate_reveals_dev_shell_1() {
    let (mut s, _) = shell_with("mac", None, true, HostOs::MacOs);
    s.window_created();
    // No close-to-tray set, and the app still keeps running: a close hides.
    assert_eq!(s.on_close_requested(), CloseAction::Hide);
    s.window_visible(false);
    assert_eq!(s.on_activate(), vec![Intent::Show, Intent::Focus]);
    // After a real quit it does not intercept.
    s.quit();
    assert_eq!(s.on_close_requested(), CloseAction::Quit);
}

#[test]
fn shell_06_reveal_creates_restores_shows_and_focuses_in_that_order() {
    let (mut s, _) = shell_with("reveal", None, true, HostOs::Linux);
    assert_eq!(
        s.reveal(),
        vec![Intent::CreateWindow],
        "no window: create it"
    );
    s.window_created();
    assert_eq!(s.reveal(), vec![Intent::Focus]);
    s.window_visible(false);
    assert_eq!(s.reveal(), vec![Intent::Show, Intent::Focus]);
    s.window_visible(true);
    s.window_minimized(true);
    assert_eq!(s.reveal(), vec![Intent::Restore, Intent::Focus]);
    s.window_visible(false);
    assert_eq!(
        s.reveal(),
        vec![Intent::Restore, Intent::Show, Intent::Focus]
    );
    assert_eq!(s.second_instance(), s.reveal());
    s.window_destroyed();
    assert_eq!(s.reveal(), vec![Intent::CreateWindow]);
}

#[test]
fn shell_24_a_notification_click_never_creates_a_window() {
    let (mut s, _) = shell_with("nclick", None, true, HostOs::Linux);
    assert!(s.notification_clicked().is_empty());
    s.window_created();
    s.window_minimized(true);
    assert_eq!(
        s.notification_clicked(),
        vec![Intent::Restore, Intent::Focus]
    );
}

#[test]
fn shell_10_navigation_allow_list() {
    let (s, _) = shell_with("nav", None, true, HostOs::Linux);
    for ok in [
        "https://example.com/a?b=1",
        "http://example.com",
        "HTTPS://EXAMPLE.com",
    ] {
        assert!(s.navigation_allowed(ok), "{ok}");
        assert!(matches!(s.navigate(ok), Navigation::OpenExternal(_)));
    }
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "app://bundle/index.html",
        "mailto:a@b.c",
        "data:text/html,hi",
        "ftp://x",
        "//example.com",
        "/relative",
        "",
        "not a url",
        "chrome://gpu",
    ] {
        assert!(!s.navigation_allowed(bad), "{bad}");
        assert_eq!(s.navigate(bad), Navigation::Drop);
        assert!(s.open_external(bad).is_empty());
    }
    assert_eq!(
        s.open_external("https://example.com"),
        vec![Intent::OpenExternal("https://example.com/".into())]
    );
}

#[test]
fn shell_11_window_controls() {
    let (mut s, _) = shell_with("wc", Some(true), true, HostOs::Linux);
    // `closeWindow` is the same path as the titlebar close, so it honours close-to-tray.
    assert_eq!(s.window_control(WindowControl::Close), vec![Intent::Hide]);
    assert_eq!(
        s.window_control(WindowControl::Reload),
        vec![Intent::Reload]
    );
    assert_eq!(
        s.window_control(WindowControl::ToggleDevTools),
        vec![Intent::ToggleDevTools]
    );
    let (mut s, _) = shell_with("wc2", None, true, HostOs::Linux);
    assert_eq!(
        s.window_control(WindowControl::Close).last(),
        Some(&Intent::Quit)
    );
}

#[test]
fn shell_58_the_two_desktop_hud_controls() {
    let c = pa_shell::HUD_CONTROLS;
    assert_eq!(c[0].title, "Toggle developer tools");
    assert_eq!(c[0].action, WindowControl::ToggleDevTools);
    assert_eq!(c[1].title, "Close app");
    assert!(c[1].class.contains("pa-close"));
    assert_eq!(c[1].action, WindowControl::Close);
    assert_eq!(pa_shell::TIME_CLOCK_PANEL_TITLE, "Time Clock");
}

#[test]
fn shell_17_to_22_tray_events_and_the_unread_badge() {
    let (mut s, _) = shell_with("tray", None, true, HostOs::Linux);
    s.window_created();
    s.window_visible(false);
    assert_eq!(
        s.on_tray_event(&TrayEvent::IconClicked),
        vec![Intent::Show, Intent::Focus]
    );
    assert_eq!(
        s.on_tray_event(&TrayEvent::Activated(ids::SHOW.into())),
        vec![Intent::Show, Intent::Focus]
    );
    assert_eq!(
        s.on_tray_event(&TrayEvent::Activated(ids::HIDE.into())),
        vec![Intent::Hide]
    );
    assert_eq!(
        s.on_tray_event(&TrayEvent::Activated(ids::UPDATES.into())),
        vec![Intent::CheckForUpdates]
    );
    assert_eq!(
        s.on_tray_event(&TrayEvent::Activated(ids::MUTE.into())),
        vec![Intent::ToggleMic]
    );
    assert_eq!(
        s.on_tray_event(&TrayEvent::Activated(ids::DEAFEN.into())),
        vec![Intent::ToggleDeafen]
    );
    assert!(
        s.on_tray_event(&TrayEvent::Activated("nonsense".into()))
            .is_empty()
    );
    assert!(
        s.on_tray_event(&TrayEvent::Activated(ids::COUNT.into()))
            .is_empty()
    );
    // Hiding to the tray does not touch the preference.
    assert!(!s.close_to_tray());
    assert_eq!(
        s.on_tray_event(&TrayEvent::Activated(ids::QUIT.into()))
            .last(),
        Some(&Intent::Quit)
    );

    // The count: a change redraws icon, tooltip and menu line and sets the badge; the same value does nothing.
    let (mut s, _) = shell_with("unread", None, true, HostOs::Linux);
    let out = s.set_unread_count(3.0);
    assert_eq!(out[0], Intent::TrayUnread(3));
    assert!(
        matches!(&out[1], Intent::TrayMenu(items) if matches!(&items[0], TrayItem::Action { label, enabled: false, .. } if label == "3 new messages"))
    );
    assert_eq!(out[2], Intent::Badge(3));
    assert!(s.set_unread_count(3.9).is_empty());
    assert_eq!(s.tray_tooltip(), "Pixel Agents \u{2014} 3 new messages");
    s.set_unread_count(f64::NAN);
    assert_eq!(s.unread(), 0);
    assert_eq!(s.tray_tooltip(), "Pixel Agents");
}

#[test]
fn shell_21_the_badge_is_set_even_with_no_tray() {
    let (mut s, _) = shell_with("unread-notray", None, false, HostOs::Linux);
    assert_eq!(s.set_unread_count(5.0), vec![Intent::Badge(5)]);
}

#[test]
fn shell_22_voice_state_mirror_rebuilds_only_on_change() {
    let (mut s, _) = shell_with("voice", None, true, HostOs::Linux);
    let v = VoiceState {
        connected: true,
        mic_on: true,
        deafened: false,
    };
    let out = s.set_voice_state(v);
    let [Intent::TrayMenu(items)] = out.as_slice() else {
        panic!()
    };
    // Mute microphone is checked when the mic is OFF; Silence everyone when deafened.
    assert!(
        items
            .iter()
            .any(|i| matches!(i, TrayItem::Check { id, checked: false, .. } if id == ids::MUTE))
    );
    assert!(
        items
            .iter()
            .any(|i| matches!(i, TrayItem::Check { id, checked: false, .. } if id == ids::DEAFEN))
    );
    assert!(
        s.set_voice_state(v).is_empty(),
        "rebuilding closes an open menu"
    );
    let out = s.set_voice_state(VoiceState {
        connected: true,
        mic_on: false,
        deafened: true,
    });
    let [Intent::TrayMenu(items)] = out.as_slice() else {
        panic!()
    };
    assert!(
        items
            .iter()
            .any(|i| matches!(i, TrayItem::Check { id, checked: true, .. } if id == ids::MUTE))
    );
    assert!(
        items
            .iter()
            .any(|i| matches!(i, TrayItem::Check { id, checked: true, .. } if id == ids::DEAFEN))
    );
    // Not connected: the two items are gone.
    let out = s.set_voice_state(VoiceState::default());
    let [Intent::TrayMenu(items)] = out.as_slice() else {
        panic!()
    };
    assert!(
        !items
            .iter()
            .any(|i| matches!(i, TrayItem::Check { id, .. } if id == ids::MUTE))
    );
}

#[test]
fn shell_54_55_attention_and_liveness_by_window_state() {
    let (mut s, _) = shell_with("live", None, true, HostOs::Linux);
    let l = s.liveness();
    assert!(!l.render && l.network && l.timetracking, "no window yet");
    assert!(!s.app_focused());
    s.window_created();
    assert!(s.app_focused());
    assert!(s.liveness().render);
    s.window_focused(false);
    assert!(!s.app_focused(), "unfocused");
    assert!(s.liveness().render);
    s.window_focused(true);
    s.window_minimized(true);
    assert!(!s.app_focused(), "minimised");
    let l = s.liveness();
    assert!(
        !l.render && l.network && l.timetracking,
        "minimised: rendering stops, networking does not"
    );
    s.window_minimized(false);
    s.window_focused(true);
    s.window_visible(false);
    assert!(!s.app_focused(), "hidden to the tray");
    let l = s.liveness();
    assert!(!l.render && l.network && l.timetracking);
    s.window_destroyed();
    assert!(!s.liveness().render && s.liveness().network);
}

#[test]
fn shell_56_no_permission_prompts_of_our_own() {
    const { assert!(!pa_shell::SHOWS_PERMISSION_PROMPTS) };
    let keys: Vec<&str> = pa_shell::MACOS_USAGE_DESCRIPTIONS
        .iter()
        .map(|(k, _)| *k)
        .collect();
    assert!(keys.contains(&"NSMicrophoneUsageDescription"));
    assert!(keys.contains(&"NSCameraUsageDescription"));
}

// ---- files -------------------------------------------------------------------------------------------

#[test]
fn shell_12_config_file_round_trip() {
    let paths = temp_paths("cfg");
    assert_eq!(Config::read(&paths), Config::default());
    Config::set_server_url(&paths, "https://pixel.example.com").unwrap();
    Config::set_close_to_tray(&paths, true).unwrap();
    let bytes = std::fs::read_to_string(Config::path(&paths)).unwrap();
    assert_eq!(
        bytes,
        r#"{"serverUrl":"https://pixel.example.com","closeToTray":true}"#
    );
    // "Change server" forgets only the URL.
    let c = Config::clear_server_url(&paths).unwrap();
    assert_eq!(c.server_url, None);
    assert_eq!(c.close_to_tray, Some(true));
    assert_eq!(
        std::fs::read_to_string(Config::path(&paths)).unwrap(),
        r#"{"closeToTray":true}"#
    );
    // A JSON object patch: null removes.
    Config::write(
        &paths,
        json!({"serverUrl": "https://a", "closeToTray": null}),
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(Config::path(&paths)).unwrap(),
        r#"{"serverUrl":"https://a"}"#
    );
    // A corrupt file is defaults, and the next write replaces it.
    std::fs::write(Config::path(&paths), "{not json").unwrap();
    assert_eq!(Config::read(&paths), Config::default());
    Config::set_close_to_tray(&paths, false).unwrap();
    assert_eq!(
        std::fs::read_to_string(Config::path(&paths)).unwrap(),
        r#"{"closeToTray":false}"#
    );
    // The server URL is stored exactly as given.
    Config::set_server_url(&paths, "HTTPS://Pixel.Example.com/").unwrap();
    assert_eq!(
        Config::read(&paths).server_url.as_deref(),
        Some("HTTPS://Pixel.Example.com/")
    );
}

#[test]
fn shell_12_no_temporary_file_is_left_behind() {
    let paths = temp_paths("cfg-tmp");
    Config::set_server_url(&paths, "https://a").unwrap();
    let names: Vec<String> = std::fs::read_dir(&paths.data_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["pixel-config.json".to_owned()]);
}

#[test]
fn ui_80_prefs_file_replaces_local_storage() {
    let paths = temp_paths("prefs");
    let mut p = Prefs::load(&paths);
    assert!(p.values.is_empty());
    assert!(p.set(pref_keys::LAST_ZONE, json!("uponu")));
    assert!(p.set(pref_keys::CHAT_W, json!("384px")));
    assert!(p.set(pref_keys::MX_WIN_OPEN, json!("1")));
    assert!(p.set("pa-meet-pos", json!({"x": 10, "y": 20})));
    assert!(p.dirty);
    assert!(p.save_if_dirty(&paths).unwrap());
    assert!(!p.save_if_dirty(&paths).unwrap(), "nothing changed");
    let q = Prefs::load(&paths);
    assert_eq!(q.get_str(pref_keys::LAST_ZONE), Some("uponu"));
    assert_eq!(q.get_str(pref_keys::CHAT_W), Some("384px"));
    assert_eq!(q.get("pa-meet-pos"), Some(&json!({"x": 10, "y": 20})));
    assert_eq!(
        q,
        Prefs {
            dirty: false,
            ..p.clone()
        }
    );
}

#[test]
fn ui_80_known_keys_are_checked_in_and_out() {
    let mut p = Prefs::default();
    // In: a value that fails its key's check is refused and nothing is stored.
    assert!(!p.set(pref_keys::LAST_ZONE, json!("Not A Zone!")));
    assert!(!p.set(pref_keys::LAST_ZONE, json!(5)));
    assert!(!p.set(pref_keys::CHAT_W, json!("wide")));
    assert!(!p.set(pref_keys::CHAT_W, json!("384")));
    assert!(!p.set(pref_keys::MB_WIN_OPEN, json!("2")));
    assert!(!p.set(pref_keys::VIEWER_CHAR, json!("hero")));
    assert!(p.values.is_empty());
    assert!(!p.dirty);
    // The legacy numeric skin migrates to `char_N`.
    assert!(p.set(pref_keys::VIEWER_CHAR, json!("3")));
    assert_eq!(p.get_str(pref_keys::VIEWER_CHAR), Some("char_3"));
    // Out: a hand-edited file is checked on load, one key at a time.
    let text = r#"{"pa-last-zone":"uponu","pa-chat-w":"huge","pa-mx-win-open":"1","pa-viewer-char":"7","other":[1,2]}"#;
    let q = Prefs::parse(text);
    assert_eq!(q.get_str("pa-last-zone"), Some("uponu"));
    assert_eq!(q.get("pa-chat-w"), None);
    assert_eq!(q.get_str("pa-mx-win-open"), Some("1"));
    assert_eq!(q.get_str("pa-viewer-char"), Some("char_7"));
    assert_eq!(q.get("other"), Some(&json!([1, 2])));
}

#[test]
fn ui_80_prefs_are_bounded_and_failure_tolerant() {
    let mut p = Prefs::default();
    for i in 0..600 {
        p.set(&format!("k{i}"), json!(i));
    }
    assert_eq!(p.values.len(), 512, "at most 512 keys");
    assert!(
        !p.set("x", json!("v")),
        "a new key past the bound is refused"
    );
    assert!(
        p.set("k0", json!("replaced")),
        "an existing key may still change"
    );
    assert!(!p.set(&"k".repeat(200), json!(1)), "a long key is refused");
    assert!(
        !p.set("big", json!("x".repeat(70_000))),
        "a big value is refused"
    );
    // Corrupt, wrong-typed and missing files are empty stores.
    let paths = temp_paths("prefs-bad");
    assert!(Prefs::load(&paths).values.is_empty());
    for bad in ["", "{", "[1,2]", "\"x\"", "null", "42"] {
        std::fs::write(Prefs::path(&paths), bad).unwrap();
        assert!(Prefs::load(&paths).values.is_empty(), "{bad:?}");
    }
    // An unwritable directory costs the preference and nothing else.
    let mut q = Prefs::default();
    q.set("a", json!(1));
    let blocked = pa_platform::AppPaths::at(&Prefs::path(&paths).join("not-a-dir"));
    assert!(q.save(&blocked).is_err());
    assert!(q.dirty, "still dirty after a failed save");
}

// ---- probeServer --------------------------------------------------------------------------------------------------

#[test]
fn shell_15_health_url_drops_the_path_and_refuses_other_schemes() {
    assert_eq!(
        pa_shell::health_url("http://h:2567").as_deref(),
        Some("http://h:2567/health")
    );
    assert_eq!(
        pa_shell::health_url("https://h/some/path?q=1").as_deref(),
        Some("https://h/health")
    );
    assert_eq!(pa_shell::health_url("ftp://h"), None);
    assert_eq!(pa_shell::health_url("javascript:1"), None);
    assert_eq!(pa_shell::health_url("nope"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shell_15_probe_server_is_true_only_for_a_2xx() {
    let client = reqwest::Client::new();
    for (status, want) in [(200u16, true), (204, true), (404, false), (500, false)] {
        let mut script = std::collections::HashMap::new();
        script.insert(
            "GET /health".to_owned(),
            vec![Resp {
                status: Some(status),
                text: Some("ok".into()),
                ..Resp::default()
            }],
        );
        let server = Server::start(script).await;
        let url = format!("http://{}/some/path", server.addr);
        assert_eq!(
            pa_shell::probe_server(&client, &url).await,
            want,
            "{status}"
        );
        assert_eq!(server.take_log()[0].target, "/health");
    }
    // Unreachable, and not http(s): false.
    assert!(!pa_shell::probe_server(&client, "http://127.0.0.1:1").await);
    assert!(!pa_shell::probe_server(&client, "file:///etc/passwd").await);
    assert!(!pa_shell::probe_server(&client, "garbage").await);
}

// ---- SHELL-49: /timetracking/config ---------------------------------------------------------------------------------

async fn suggestion(script_resp: Resp, token: Option<&str>) -> (Option<String>, Vec<Logged>) {
    let mut script = std::collections::HashMap::new();
    script.insert("GET /timetracking/config".to_owned(), vec![script_resp]);
    let server = Server::start(script).await;
    let http = pa_net::Http::new(
        pa_net::Origin::parse(&format!("http://{}", server.addr)).unwrap(),
        pa_net::tls::tofu_client_config(&pa_net::tls::TrustStore::default()),
        std::sync::Arc::new(pa_net::FixedToken(token.map(str::to_owned))),
    );
    let got = pa_shell::timetracking::suggested_base_url(&http).await;
    (got, server.take_log())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shell_49_t03_the_suggestion_comes_with_the_bearer_and_fails_to_nothing() {
    let ok = |j: serde_json::Value| Resp {
        json: Some(j),
        ..Resp::default()
    };
    let (got, log) = suggestion(
        ok(json!({"baseUrl": "https://tt.corp.example"})),
        Some("tok"),
    )
    .await;
    assert_eq!(got.as_deref(), Some("https://tt.corp.example"));
    assert_eq!(log[0].authorization.as_deref(), Some("Bearer tok"));
    // No token: no Authorization header at all (the server then answers 401, which is no suggestion).
    let (got, log) = suggestion(ok(json!({"baseUrl": "https://x"})), None).await;
    assert_eq!(got.as_deref(), Some("https://x"));
    assert_eq!(log[0].authorization, None);
    for (resp, why) in [
        (ok(json!({"baseUrl": null})), "unset"),
        (ok(json!({"baseUrl": ""})), "empty"),
        (ok(json!({"baseUrl": 5})), "not a string"),
        (ok(json!({})), "absent"),
        (
            Resp {
                status: Some(401),
                json: Some(json!({"error": "unauthorized"})),
                ..Resp::default()
            },
            "401",
        ),
        (
            Resp {
                status: Some(500),
                ..Resp::default()
            },
            "500",
        ),
        (
            Resp {
                text: Some("<html>".into()),
                ..Resp::default()
            },
            "not JSON",
        ),
        (
            Resp {
                throw: true,
                ..Resp::default()
            },
            "connection dropped",
        ),
    ] {
        assert_eq!(suggestion(resp, Some("t")).await.0, None, "{why}");
    }
}
