//! The executor without a window: an [`App`] with the null platform, driven through the same
//! methods the loop calls (`on_answer`, `settle_trust`, `settle_tray_question`), with the real
//! kit dialogs drawn in an egui harness and clicked through AccessKit. There is no windowed test
//! environment here (OPEN-APP-1); what is proven is the wiring between the dialogs, the flows and
//! the network, which is where the two defects these tests were written for lived.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use pa_kit::testing::harness_state;

use super::*;
use crate::events::Mailbox;
use crate::hooks::ClockAnswer;
use crate::updater::CheckStatus;

fn make_app(tag: &str) -> App {
    let dir = std::env::temp_dir().join(format!("pa-app-exec-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let paths = pa_platform::AppPaths::at(&dir);
    let rt = crate::session::build_runtime().unwrap();
    let (mailbox, out) = Mailbox::<AppEvent>::new(Arc::new(|| {}));
    let updater = make_updater(&out);
    App::new(
        rt,
        out,
        mailbox,
        paths,
        pa_platform::Platform::null(),
        updater,
        false,
        None,
    )
}

/// What `App::draw_ui` does with the modals and the trust dialogs, minus the screens that need a
/// scene.
fn frame(ctx: &egui::Context, app: &mut App) {
    let mut kit = Vec::new();
    let _ = app.modals.show(ctx, &mut kit);
    let mut shell = Vec::new();
    for d in &mut app.trust_dialogs {
        if let Some(i) = d.show(ctx) {
            shell.extend(i);
        }
    }
    app.run_shell_intents(shell);
    // The panels this binary hosts, as `draw_ui` draws them.
    let mut admin = Vec::new();
    if let Some(a) = &mut app.admin {
        admin = pa_admin::AdminOverlay::show(ctx, a);
    }
    app.run_admin_intents(admin);
    let arcade = app.show_arcade(ctx);
    app.run_arcade_intents(arcade);
    app.settle_clock_confirm();
    // The docks, the calls and the editors, as `draw_ui` draws them.
    let mut dock = app.dock;
    dock.dragging = false;
    let m = app.show_matrix_dock(ctx, &mut dock);
    let v = app.show_voice_dock(ctx, &mut dock);
    app.dock = dock;
    app.run_matrix_intents(m);
    app.run_voice_intents(v);
    let c = app.show_calls(ctx);
    app.run_call_intents(c);
}

fn harness(app: App) -> Harness<'static, App> {
    harness_state((640.0, 420.0), app, |ui, app| frame(&ui.ctx().clone(), app))
}

/// Drains the mailbox until `done` says enough arrived, feeding each event to the executor the way
/// `pump` does. Returns the events seen.
fn pump_until(app: &mut App, what: &str, done: impl Fn(&[String]) -> bool) -> Vec<String> {
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        for ev in app.mailbox.drain() {
            match ev {
                AppEvent::Update(o) => {
                    seen.push(format!("update {o:?}"));
                    app.on_update_outcome(o);
                }
                AppEvent::Answer(a) => {
                    seen.push(match &a {
                        Answer::Boot(pa_ui_boot::Event::Probe(Ok(_))) => "probe ok".to_owned(),
                        Answer::Boot(pa_ui_boot::Event::Probe(Err(e))) => format!("probe err {e}"),
                        Answer::Untrusted { .. } => "untrusted".to_owned(),
                        other => format!("{other:?}"),
                    });
                    app.on_answer(a);
                }
                _ => {}
            }
        }
        if done(&seen) {
            return seen;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{what}: nothing arrived in time, saw {seen:?}");
}

#[test]
fn shell_31_the_tray_question_has_two_buttons_and_each_answer_reaches_the_flow() {
    let mut h = harness(make_app("tray"));

    // "Later": the flow ends and the next click starts a new run (the guard is not stuck).
    let _ = h.state_mut().tray_flow.start();
    let acts = h.state_mut().tray_flow.on_check(CheckStatus::Available {
        version: "9.9.9".into(),
    });
    h.state_mut().run_tray_actions(acts);
    h.run();
    h.get_by_label("Update and restart");
    h.get_by_label("Later").click();
    h.run();
    h.state_mut().settle_tray_question();
    assert!(
        !h.state().tray_flow.in_flight(),
        "Later must leave the flow idle, or every later tray click is swallowed"
    );
    assert!(h.state().tray_question.is_none());
    assert!(
        !h.state_mut().tray_flow.start().is_empty(),
        "a second click starts a new check"
    );
    h.state_mut().tray_flow.on_failure();

    // "Update and restart": the download is requested. The test updater has no checked release
    // (and never contacts a feed for it), so it fails at once and the flow shows the failure box
    // and goes idle again; what matters is that the answer REACHED the flow.
    let _ = h.state_mut().tray_flow.start();
    let acts = h.state_mut().tray_flow.on_check(CheckStatus::Available {
        version: "9.9.9".into(),
    });
    h.state_mut().run_tray_actions(acts);
    h.run();
    h.get_by_label("Update and restart").click();
    h.run();
    h.state_mut().settle_tray_question();
    assert!(
        h.state().tray_flow.in_flight(),
        "the answer started the download"
    );
    pump_until(h.state_mut(), "tray download", |seen| {
        seen.iter().any(|s| s.contains("Download(Tray"))
    });
    assert!(
        !h.state().tray_flow.in_flight(),
        "a failed download ends the run"
    );
    h.run();
    h.get_by_label_contains("Update download failed.");
}

#[test]
fn shell_31_escape_on_the_tray_question_is_later() {
    let mut h = harness(make_app("tray-esc"));
    let _ = h.state_mut().tray_flow.start();
    let acts = h.state_mut().tray_flow.on_check(CheckStatus::Available {
        version: "9.9.9".into(),
    });
    h.state_mut().run_tray_actions(acts);
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    h.state_mut().settle_tray_question();
    assert!(!h.state().tray_flow.in_flight());
}

/// A TLS server with a self-signed certificate answering `{"ok":true}` to everything.
fn tls_server(app: &App) -> u16 {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let cfg = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            rustls::pki_types::PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
        )
        .unwrap(),
    );
    let listener = app
        .rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    app.rt.spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let acceptor = tokio_rustls::TlsAcceptor::from(cfg.clone());
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                let Ok(mut io) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut buf = [0u8; 2048];
                let _ = io.read(&mut buf).await;
                let body = "{\"ok\":true}";
                let _ = io
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
                let _ = io.shutdown().await;
            });
        }
    });
    port
}

#[test]
fn shell_60_the_connection_screen_probe_on_a_self_signed_server_asks_and_an_accept_repeats_it() {
    let app = make_app("tofu");
    let port = tls_server(&app);
    let origin = format!("https://localhost:{port}");
    let mut h = harness(app);

    let intent = BootIntent::Probe(origin.clone());
    let follow = h.state_mut().run_boot_intent(intent);
    assert!(follow.is_empty(), "the probe answers asynchronously");
    pump_until(h.state_mut(), "first probe", |seen| {
        seen.iter().any(|s| s.starts_with("probe err"))
    });
    assert_eq!(
        h.state().trust_dialogs.len(),
        1,
        "the HTTP failure opened the TOFU dialog (before: only a room join did)"
    );
    assert_eq!(h.state().trust_retries.len(), 1);
    h.run();
    h.get_by_label("Trust and Connect").click();
    h.run();
    h.state_mut().settle_trust();
    assert!(h.state().trust_dialogs.is_empty());
    assert!(h.state().trust_retries.is_empty(), "the retry was consumed");
    // The accepted certificate carried the repeated probe through.
    pump_until(h.state_mut(), "repeated probe", |seen| {
        seen.iter().any(|s| s == "probe ok")
    });
}

#[test]
fn shell_60_a_declined_certificate_is_not_remembered_and_asks_again_on_the_next_call() {
    let app = make_app("tofu-decline");
    let port = tls_server(&app);
    let origin = format!("https://localhost:{port}");
    let mut h = harness(app);

    let _ = h
        .state_mut()
        .run_boot_intent(BootIntent::Probe(origin.clone()));
    pump_until(h.state_mut(), "first probe", |s| {
        s.iter().any(|x| x.starts_with("probe err"))
    });
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    h.state_mut().settle_trust();
    assert!(h.state().trust_dialogs.is_empty());
    assert!(h.state().trust_retries.is_empty());
    assert!(
        h.state().tls.trust.snapshot().hosts.is_empty(),
        "a decline is remembered nowhere"
    );
    // The next call on the same certificate asks again.
    let _ = h.state_mut().run_boot_intent(BootIntent::Probe(origin));
    pump_until(h.state_mut(), "second probe", |s| {
        s.iter().filter(|x| x.as_str() == "untrusted").count() >= 1
    });
    assert_eq!(h.state().trust_dialogs.len(), 1);
}

#[test]
fn shell_60_a_secret_carrying_call_opens_the_dialog_but_keeps_no_retry() {
    let app = make_app("tofu-signin");
    let port = tls_server(&app);
    let mut h = harness(app);
    h.state_mut().origin = Some(format!("https://localhost:{port}"));
    let _ = h.state_mut().run_boot_intent(BootIntent::SignIn {
        login: "a".into(),
        password: "never-queued".into(),
    });
    pump_until(h.state_mut(), "sign-in", |s| {
        s.iter().any(|x| x == "untrusted")
    });
    assert_eq!(h.state().trust_dialogs.len(), 1);
    assert_eq!(h.state().trust_retries.len(), 1);
    assert!(
        h.state().trust_retries[0].1.is_none(),
        "a password is not kept in a retry queue"
    );
}

// ---- the time clock and the admin overlay -----------------------------------------------------------------

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Default)]
struct Mem(Mutex<HashMap<String, String>>);
impl pa_platform::SecretStore for Mem {
    fn available(&self) -> bool {
        true
    }
    fn get(&self, k: &str) -> pa_platform::Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(k).cloned())
    }
    fn set(&self, k: &str, v: &str) -> pa_platform::Result<()> {
        self.0.lock().unwrap().insert(k.to_owned(), v.to_owned());
        Ok(())
    }
    fn delete(&self, k: &str) -> pa_platform::Result<()> {
        self.0.lock().unwrap().remove(k);
        Ok(())
    }
}

#[test]
fn ui_87_an_unconfigured_clock_tells_the_room_an_empty_status_and_a_snapshot_becomes_its_word() {
    let mut h = harness(make_app("clock"));
    assert_eq!(h.state().reported_work_status, None);
    h.state_mut().start_time_clock(Arc::new(Mem::default()));
    // `getStatus()` at construction publishes the empty snapshot: the room is told `''`
    // (wire.md 4.2 row 28), which is the case "no workStatus is ever sent" got wrong.
    pump_until(h.state_mut(), "first snapshot", |seen| {
        seen.iter().any(|s| s.contains("Snapshot"))
    });
    assert_eq!(h.state().reported_work_status.as_deref(), Some(""));

    // A configured account's status is reported as its word.
    let mut snap = pa_shell::timetracking::WorkSnapshot::empty();
    snap.configured = true;
    snap.status = pa_wire::WorkStatus::Working;
    h.state_mut()
        .on_clock_answer(ClockAnswer::Snapshot(Some(snap)));
    assert_eq!(h.state().reported_work_status.as_deref(), Some("working"));
    // A failed `getStatus()` stores and reports nothing.
    h.state_mut().on_clock_answer(ClockAnswer::Snapshot(None));
    assert_eq!(h.state().reported_work_status.as_deref(), Some("working"));
}

#[test]
fn ui_87_walking_up_to_a_clock_opens_the_panel_and_disconnect_asks_first() {
    let mut h = harness(make_app("clock-open"));
    h.state_mut().start_time_clock(Arc::new(Mem::default()));
    // The hook of the scene (`DialogRequest::TimeClock`) reaches the panel.
    let mut sys = AppSubsystems::default();
    assert!(route(
        &mut sys,
        &SceneIntent::Open(pa_scene::DialogRequest::TimeClock)
    ));
    h.state_mut().subsystems = sys;
    h.state_mut().flush_notes();
    assert!(h.state().clock.as_ref().unwrap().open);

    // Disconnect is confirmed, never immediate; confirming clears the status the room holds.
    h.state_mut().reported_work_status = Some("working".into());
    h.state_mut().run_clock_intents(vec![
        pa_shell::timetracking::PanelIntent::ConfirmDisconnect("Disconnect from TimeTracking?"),
    ]);
    h.run();
    assert_eq!(
        h.state().reported_work_status.as_deref(),
        Some("working"),
        "nothing happens before the answer"
    );
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Disconnect")
        .click();
    h.run();
    h.state_mut().settle_clock_confirm();
    assert_eq!(
        h.state().reported_work_status.as_deref(),
        Some(""),
        "an explicit empty status is forwarded so the server drops the glyph"
    );
}

/// A plain HTTP server that records `(path, authorization)` and answers `status` with `{}`.
fn recording_server(
    app: &App,
    status: u16,
    body: &'static str,
) -> (u16, Arc<Mutex<Vec<(String, String)>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let listener = app
        .rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let s2 = seen.clone();
    app.rt.spawn(async move {
        loop {
            let Ok((mut tcp, _)) = listener.accept().await else {
                return;
            };
            let s2 = s2.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                let mut buf = vec![0u8; 8192];
                let n = tcp.read(&mut buf).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = text.split_whitespace().nth(1).unwrap_or("").to_owned();
                let auth = text
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                    .map(|l| l.split_once(':').unwrap().1.trim().to_owned())
                    .unwrap_or_default();
                s2.lock().unwrap().push((path, auth));
                let _ = tcp
                    .write_all(
                        format!(
                            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    (port, seen)
}

#[test]
fn ui_77_the_admin_overlay_opens_calls_the_server_with_the_bearer_and_a_401_signs_out() {
    let app = make_app("admin");
    let (port, seen) = recording_server(&app, 401, "{}");
    let mut h = harness(app);
    // No server yet: it says so instead of failing silently.
    h.state_mut().open_admin_overlay();
    assert!(h.state().admin.is_none());

    h.state_mut().origin = Some(format!("http://127.0.0.1:{port}"));
    h.state_mut().token.set(Some("tok-1".into()));
    let mut sys = AppSubsystems::default();
    assert!(route(&mut sys, &SceneIntent::OpenAdmin));
    h.state_mut().subsystems = sys;
    h.state_mut().flush_notes();
    assert!(h.state().admin.is_some(), "/admin-site opened the overlay");
    h.run();
    pump_until(h.state_mut(), "admin answers", |seen_events| {
        seen_events.iter().any(|s| s.contains("Admin"))
    });
    // The overlay's calls go out side by side, and the first answer says nothing about which
    // request the server has seen: wait for both to be on its record rather than for one answer.
    let both = Instant::now() + Duration::from_secs(10);
    while Instant::now() < both
        && !["/admin/whoami", "/admin/users"]
            .iter()
            .all(|want| seen.lock().unwrap().iter().any(|(p, _)| p == want))
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    {
        let calls = seen.lock().unwrap();
        assert!(
            calls
                .iter()
                .any(|(p, a)| p == "/admin/whoami" && a == "Bearer tok-1"),
            "whoami went out with the bearer: {calls:?}"
        );
        assert!(calls.iter().any(|(p, _)| p == "/admin/users"));
    }
    // Every list call answered 401: the overlay gives way to the sign-in flow (EDITORS-71).
    for _ in 0..40 {
        if h.state().admin.is_none() {
            break;
        }
        pump_until(h.state_mut(), "more admin answers", |_| true);
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(h.state().admin.is_none(), "a 401 re-authenticates");
}

#[cfg(feature = "webhost")]
#[test]
fn ui_77_a_cabinet_click_fetches_the_catalog_and_shows_the_picker() {
    let app = make_app("arcade");
    let (port, seen) = recording_server(
        &app,
        200,
        r#"{"games":[{"id":"doom","title":"Doom Classic","emulator":"jsdos","file":"doom.jsdos"}]}"#,
    );
    let mut h = harness(app);
    h.state_mut().origin = Some(format!("http://127.0.0.1:{port}"));
    h.state_mut().token.set(Some("tok-2".into()));
    assert!(!h.state().arcade_host.keyboard_blocked());

    // What the scene raises when the avatar reaches a cabinet (`DialogRequest::Arcade`).
    let mut sys = AppSubsystems::default();
    assert!(route(
        &mut sys,
        &SceneIntent::Open(pa_scene::DialogRequest::Arcade { col: 3, row: 4 })
    ));
    h.state_mut().subsystems = sys;
    h.state_mut().flush_notes();
    pump_until(h.state_mut(), "catalog", |s| {
        s.iter().any(|x| x.contains("Arcade"))
    });
    {
        let calls = seen.lock().unwrap();
        // The catalog is public by design (server/src/index.ts mounts it before the login gate),
        // so pa-net sends it without a bearer: the token never goes where it is not needed.
        assert!(
            calls
                .iter()
                .any(|(p, a)| p.starts_with("/arcade/catalog") && a.is_empty()),
            "the catalog was fetched, without the bearer: {calls:?}"
        );
    }
    // The picker is a modal of the arcade's own stack, drawn by `show_arcade`; while it is up the
    // world's keys belong to it (ARCADE-02).
    h.run();
    h.get_by_label_contains("Doom Classic");
    assert!(h.state().arcade_host.keyboard_blocked());
}

// ---- the hosts of the subsystems (voice, Matrix, calls, editors) ---------------------------------------

#[cfg(feature = "voice")]
#[test]
fn ui_77_the_mumble_button_opens_the_right_dock_and_it_draws_the_panel() {
    let mut app = make_app("voice-dock");
    assert!(!app.voice.open, "closed by default");
    app.voice_toggle_panel();
    assert!(app.voice.open);
    assert!(
        app.voice.handle().is_some(),
        "pressing the button starts the service"
    );
    let mut h = harness(app);
    h.run();
    h.get_by_label("Mumble voice"); // the panel's enable switch is on screen
    // The right dock is what the world loses (the dock layout contract).
    assert!(h.state().dock.right.is_some());
    h.state_mut().voice_toggle_panel();
    h.run();
    assert!(!h.state().voice.open);
    assert!(h.state().dock.right.is_none());
}

#[cfg(feature = "matrix")]
#[test]
fn matrix_button_is_enabled_once_an_account_is_known_without_a_stored_session() {
    let mut app = make_app("matrix-ready");
    assert!(
        !app.menus.bar.matrix_ready,
        "no account yet: nothing to sign in as"
    );
    app.matrix_identity("alice");
    assert!(
        app.menus.bar.matrix_ready,
        "a first-time user must be able to press it"
    );
    assert!(
        app.matrix.session.is_none(),
        "and nothing Matrix started on its own"
    );
    app.matrix_toggle(None);
    assert!(app.matrix.open);
}

#[cfg(feature = "matrix")]
#[test]
fn ui_77_the_matrix_button_opens_the_left_dock_on_the_sign_in() {
    let mut app = make_app("matrix-dock");
    app.matrix_toggle(None);
    assert!(app.matrix.open);
    let mut h = harness(app);
    h.run();
    assert!(h.state().dock.left.is_some());
    assert!(
        h.query_by_label_contains("Homeserver").is_some(),
        "signed out, the panel is the login"
    );
}

#[cfg(feature = "voice")]
#[test]
fn mumble_prefs_survive_a_restart_of_the_store() {
    let dir = std::env::temp_dir().join(format!("pa-voice-prefs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(crate::voice::PREFS_FILE);
    {
        let s = crate::voice::FilePrefs::open(Some(p.clone()));
        pa_mumble::PrefStore::set(&s, "pa-mb-master", "1.5");
        pa_mumble::PrefStore::set(&s, "pa-zv-mic", "alsa:x");
    }
    let s = crate::voice::FilePrefs::open(Some(p));
    assert_eq!(
        pa_mumble::PrefStore::get(&s, "pa-mb-master").as_deref(),
        Some("1.5")
    );
    assert_eq!(
        pa_mumble::PrefStore::get(&s, "pa-zv-mic").as_deref(),
        Some("alsa:x")
    );
    assert_eq!(pa_mumble::PrefStore::get(&s, "nope"), None);
}

#[cfg(feature = "conference")]
#[test]
fn conference_the_scenes_meeting_flow_is_dropped_because_the_call_controller_owns_it() {
    use pa_scene::{CallIntent, CallKind, DialogRequest, SceneIntent};
    use pa_wire::{CallSource, ClientMsg, Tile};
    let mut app = make_app("call-filter");
    let at = Tile { col: 3, row: 4 };
    // Everything the scene's own copy of the flow sends or opens is consumed...
    for i in [
        SceneIntent::Call(CallIntent::Leave(CallKind::Conference)),
        SceneIntent::Send(ClientMsg::MeetingRoomToken {
            source: CallSource::Furniture,
            at,
        }),
        SceneIntent::Send(ClientMsg::MeetingRoomLeave(at)),
        SceneIntent::Send(ClientMsg::MeetingRoomList),
        SceneIntent::Open(DialogRequest::MeetingRoomCreated(serde_json::json!({}))),
    ] {
        assert!(app.call_filter(&i), "{i:?} must not reach the room twice");
    }
    // ...and an ordinary send is not.
    assert!(!app.call_filter(&SceneIntent::Send(ClientMsg::RequestZones)));
    assert!(!app.call_filter(&SceneIntent::Status("x".into())));
}

#[test]
fn editors_leaving_the_editor_clears_the_menus_flag() {
    let mut app = make_app("editor-close");
    app.menus.editor_open = true;
    app.run_editor_intents(vec![pa_editor::Intent::Close]);
    assert!(!app.menus.editor_open);
    assert!(app.editors.editor.is_none());
}

// ---- Matrix attachments and media (MATRIX-70..77) ----------------------------------------------

#[cfg(feature = "matrix")]
fn image_content() -> pa_matrix_model::attach::ImageContent {
    pa_matrix_model::attach::ImageContent {
        body: "cat.png".into(),
        mimetype: "image/png".into(),
        size: 10.0,
        w: Some(2.0),
        h: Some(1.0),
        url: Some("mxc://hs/abc".into()),
        file: None,
    }
}

#[cfg(feature = "matrix")]
fn timeline(app: &mut App, i: pa_matrix_timeline::Intent) {
    app.run_matrix_intents(vec![pa_matrix_ui::Intent::Timeline(i)]);
}

#[cfg(feature = "matrix")]
#[test]
fn matrix_70_a_picture_row_starts_a_download_instead_of_the_toast() {
    use pa_matrix_timeline::{Intent, MediaState, TimelineHost};
    let mut app = make_app("mx-pic");
    let c = image_content();
    let key = pa_matrix_model::attach::media_key_of(c.url.as_deref(), None);
    assert_eq!(app.matrix.media.picture(&key), MediaState::Idle);
    timeline(
        &mut app,
        Intent::LoadPicture {
            content: Box::new(c),
            force: false,
        },
    );
    // No session, so no cache: the row says why, it does not stay a placeholder forever.
    assert_ne!(app.matrix.media.picture(&key), MediaState::Idle);
}

#[cfg(feature = "matrix")]
#[test]
fn matrix_78_a_set_profile_picture_becomes_the_own_picture_and_a_failure_does_not() {
    use crate::matrix_host::MatrixAnswer;
    let mut app = make_app("mx-own-pic");
    assert!(app.matrix.own_mxc.is_none());
    app.on_matrix_answer(MatrixAnswer::OwnPicture(Err("nope".into())));
    assert!(app.matrix.own_mxc.is_none());
    app.on_matrix_answer(MatrixAnswer::OwnPicture(Ok("mxc://hs/me".into())));
    assert_eq!(app.matrix.own_mxc.as_deref(), Some("mxc://hs/me"));
}

#[cfg(feature = "matrix")]
#[test]
fn matrix_46_the_room_picture_button_starts_an_original_download_and_opens_the_viewer() {
    use pa_matrix_model::media_cache::{Fetched, MediaCache, MediaFetcher};
    use pa_matrix_timeline::{MediaState, TimelineHost};
    use pa_matrix_ui::Intent;
    struct Down;
    impl MediaFetcher for Down {
        fn get<'a>(
            &'a self,
            _: &'a str,
            _: Option<&'a str>,
            _: usize,
        ) -> futures_util::future::BoxFuture<'a, Result<Fetched, ()>> {
            Box::pin(async { Err(()) })
        }
    }
    let mut app = make_app("mx-room-pic");
    app.matrix.cache = Some(std::sync::Arc::new(MediaCache::new(
        1 << 20,
        "https://hs",
        None,
        std::sync::Arc::new(Down),
    )));
    assert_eq!(app.matrix.media.picture("mxc://hs/room"), MediaState::Idle);
    app.run_matrix_intents(vec![Intent::ViewRoomPicture {
        mxc: "mxc://hs/room".into(),
    }]);
    assert_eq!(
        app.matrix.media.picture("mxc://hs/room"),
        MediaState::Loading
    );
    // Not an mxc address: nothing starts.
    app.run_matrix_intents(vec![Intent::ViewRoomPicture {
        mxc: "https://x/y.png".into(),
    }]);
    assert_eq!(
        app.matrix.media.picture("https://x/y.png"),
        MediaState::Idle
    );
}

#[cfg(feature = "matrix")]
#[test]
fn matrix_74_a_file_chip_goes_to_downloading() {
    use pa_matrix_timeline::{FileState, Intent, TimelineHost};
    let mut app = make_app("mx-file");
    let c = pa_matrix_model::attach::FileContent {
        msgtype: "m.file".into(),
        body: "a.pdf".into(),
        mimetype: "application/pdf".into(),
        size: 1.0,
        url: Some("mxc://hs/f".into()),
        file: None,
    };
    timeline(
        &mut app,
        Intent::LoadFile {
            content: Box::new(c),
            play: false,
        },
    );
    assert_eq!(app.matrix.media.file("mxc://hs/f"), FileState::Loading);
}

#[cfg(feature = "matrix")]
#[test]
fn matrix_70_a_picked_attachment_opens_the_send_dialog_and_confirming_starts_the_upload() {
    use pa_matrix_timeline::Intent;
    use pa_matrix_timeline::attach::PickedFile;
    let mut app = make_app("mx-attach");
    let file = PickedFile {
        name: "a.txt".into(),
        mimetype: "text/plain".into(),
        bytes: Arc::new(b"hello".to_vec()),
    };
    let intents = app.matrix.panel.composer_mut().offer_files(vec![file]);
    assert!(matches!(
        intents.first(),
        Some(Intent::ConfirmAttachment(_))
    ));
    let id = match &intents[0] {
        Intent::ConfirmAttachment(p) => p.id,
        _ => unreachable!(),
    };
    for i in intents {
        timeline(&mut app, i);
    }
    assert!(app.modals.is_open(), "the Send this file? dialog is open");
    // The dialog's Send arrives as an answer; settling it starts the upload, which has no room
    // open here and must therefore end instead of leaving the composer "sending" forever.
    app.matrix.attach_answers.lock().unwrap().push((id, true));
    app.settle_matrix_dialogs();
    assert!(!app.matrix.panel.composer_mut().is_uploading());
    assert!(
        app.matrix
            .panel
            .composer_mut()
            .status()
            .is_some_and(|(_, err)| err)
    );
}

/// Both docked windows open in the same frame. Each host used to call the dock layout with an
/// empty closure for the other side, so the voice host, drawn second, painted an empty left
/// window over the Matrix window: its whole column went blank whenever Mumble was open. The
/// nodes were still there, so only the picture shows it. (With the old calls put back this test
/// fails before it gets to the picture: a debug build's egui objects to the left window's id
/// being used twice in a frame. A release build says nothing and draws the blank window.)
#[test]
fn the_matrix_window_keeps_its_content_while_the_mumble_window_is_open() {
    const W: f32 = 1400.0;
    let mut app = make_app("both-docks");
    // The voice window asks the engine for its devices; a test never asks the real sound server.
    app.subsystems.audio = Some(
        pa_audio::AudioEngine::start(pa_audio::EngineConfig {
            null_devices: true,
            ..Default::default()
        })
        .unwrap()
        .0,
    );
    app.matrix.open = true;
    app.voice.open = true;
    let mut h = harness_state((W, 800.0), app, |ui, app| frame(&ui.ctx().clone(), app));
    h.run();
    h.run();
    let (left, right) = h.state().dock.effective(W);
    assert!(left > 0.0 && right > 0.0, "both docks are open");
    let img = h.render().expect("wgpu render (needs a GPU adapter)");
    let scale = img.width() as f32 / W;
    // Light pixels in the head row of a window: its title and its close chip.
    let ink = |x0: f32, x1: f32| {
        let (x0, x1) = ((x0 * scale) as u32, (x1 * scale) as u32);
        let rows = (60.0 * scale) as u32;
        (x0..x1)
            .flat_map(|x| (0..rows).map(move |y| (x, y)))
            .filter(|&(x, y)| img.get_pixel(x, y)[0] > 0xc0)
            .count()
    };
    assert!(ink(W - right, W) > 20, "the Mumble window has its head");
    assert!(ink(0.0, left) > 20, "the Matrix window has its head");
}

/// Settings shows every skin as a swatch (`Your avatar`, `Start from a template`, `Agents'
/// avatar`). The panel draws what the host hands it, and the host handed it nothing: every tile
/// was an empty box.
#[test]
fn settings_gets_a_swatch_for_every_skin_that_has_art_while_it_is_open() {
    use pa_wire::{ServerMsg, ViewerIdentity};
    let mut app = make_app("skin-thumbs");
    let ctx = egui::Context::default();
    let mut scene = pa_scene::Scene::new("uponu");
    scene.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
        user_id: "me".into(),
        username: "me".into(),
        player_skin: Some("pa:me".into()),
        ..ViewerIdentity::default()
    }));
    let characters: Vec<serde_json::Value> = ["char_0", "char_1", "no_art", "pa:me"]
        .iter()
        .map(|id| serde_json::json!({ "id": id, "data": { "name": id, "artFrame": [16, 32] } }))
        .collect();
    scene.on_message(ServerMsg::CharacterSpritesLoaded(
        serde_json::json!({ "characters": characters }),
    ));
    let view = scene.view();
    assert_eq!(view.my_avatar_id.as_deref(), Some("pa:me"));

    // Seven 16x32 columns in four rows, each sheet in its own colour. They are registered with
    // the PNG they came from, as the loader does, so their pixels can be given back.
    let art = pa_assets::ArtStore::new();
    for (i, id) in ["char_0", "char_1", "pa:me"].iter().enumerate() {
        let img = pa_media::RgbaImage {
            width: 112,
            height: 128,
            pixels: [40 + 60 * i as u8, 90, 200, 255].repeat(112 * 128),
        };
        let png: Arc<[u8]> = pa_media::encode_png(&img).unwrap().into();
        art.register_sheet_png(
            id,
            img,
            16,
            32,
            Some(format!("/art/character/{id}?v=a")),
            png,
        );
    }
    let skins = |app: &App| {
        let mut ids: Vec<String> = app.menus.thumbs.keys().cloned().collect();
        ids.sort();
        ids
    };

    // Closed: nothing is asked for.
    app.refresh_skin_thumbs(&ctx, view, &art);
    assert!(app.menus.thumbs.is_empty());

    app.menus.open = pa_ui_menus::Popover::Settings;
    app.refresh_skin_thumbs(&ctx, view, &art);
    assert_eq!(
        skins(&app),
        ["char_0", "char_1", "pa:me"],
        "not the one without art"
    );
    let distinct: std::collections::HashSet<_> = app.menus.thumbs.values().collect();
    assert_eq!(distinct.len(), 3, "one picture per skin");

    // The decoded art is given back a while after loading; the swatches are still there, with
    // the same pictures.
    let before = app.menus.thumbs.clone();
    assert!(art.release_decoded() > 0);
    app.refresh_skin_thumbs(&ctx, view, &art);
    assert_eq!(app.menus.thumbs, before);

    // Closed again: the ids are let go, so the texture cache may drop them.
    app.menus.open = pa_ui_menus::Popover::None;
    app.refresh_skin_thumbs(&ctx, view, &art);
    assert!(app.menus.thumbs.is_empty());
}

/// The strip, the chat and the online list stand at the inner edge of the left docked window and
/// are no wider than the room between the two. The app never told the HUD about the windows, so
/// with Matrix open all three were drawn at the screen edge, underneath it.
#[test]
fn the_hud_stands_beside_the_docked_windows_not_under_them() {
    let mut app = make_app("hud-dock");
    app.place_hud(1600.0);
    assert_eq!((app.hud.dock_l, app.hud.dock_r), (0.0, 0.0));
    assert_eq!(app.hud.hud_gap, 1600.0);
    assert!(
        !app.place_hud(1600.0),
        "nothing moved: no extra frame is asked for"
    );

    app.dock.left = Some(400.0);
    app.dock.right = Some(330.0);
    let (dl, dr) = app.dock.effective(1600.0);
    assert!(dl > 0.0 && dr > 0.0);
    assert!(app.place_hud(1600.0), "a window opened: the HUD moves");
    assert_eq!((app.hud.dock_l, app.hud.dock_r), (dl, dr));
    assert_eq!(app.hud.hud_gap, 1600.0 - dl - dr);

    app.dock.left = None;
    assert!(app.place_hud(1600.0));
    assert_eq!(app.hud.dock_l, 0.0);
}

/// What arrives at the join (the history, `<name> entered the zone.`) arrives before the first
/// frame of the world, which is where the HUD used to learn the time: those lines were stamped
/// with the epoch (`01:00` in Berlin).
#[test]
fn a_line_that_arrives_before_the_first_frame_carries_the_current_time() {
    use pa_scene::ChatEvent;
    let mut app = make_app("chat-clock");
    assert_eq!(app.hud.now.epoch_ms, 0.0);
    app.run_scene_intents(vec![SceneIntent::Chat(ChatEvent::System(
        "somebody entered the zone.".into(),
    ))]);
    assert_eq!(app.hud.chat.lines.len(), 1);
    // After 2020: the clock was read, whatever the hour is.
    assert!(app.hud.now.epoch_ms > 1.5e12, "{}", app.hud.now.epoch_ms);
}

/// A paste into the Matrix message box with a picture on the clipboard (a screenshot, a browser's
/// `Copy image`) offers it as an attachment. Nothing did: only the 📎 chooser led to
/// `offer_files`, and egui's own paste is text only, so the key press simply vanished.
#[cfg(feature = "matrix")]
#[test]
fn a_pasted_picture_or_copied_file_becomes_an_attachment_offer() {
    use crate::matrix_host::{MatrixAnswer, pasted_files};
    use pa_platform::ClipAttachment;

    // ---- what the clipboard content becomes ------------------------------------------------
    let rgba: Vec<u8> = (0..3 * 2)
        .flat_map(|i| [i as u8 * 40, 10, 200, 255])
        .collect();
    let files = pasted_files(ClipAttachment::Image {
        width: 3,
        height: 2,
        rgba: rgba.clone(),
    })
    .expect("a picture");
    assert_eq!(files.len(), 1);
    assert_eq!(
        (files[0].name.as_str(), files[0].mimetype.as_str()),
        ("", "image/png")
    );
    assert_eq!(pa_matrix_timeline::attach::name_of(&files[0]), "pasted.png");
    let back = pa_media::decode_picture(&files[0].bytes).expect("it is a PNG");
    assert_eq!((back.width, back.height, &back.pixels), (3, 2, &rgba));

    let dir = std::env::temp_dir().join(format!("pa-app-paste-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("notes.txt"), dir.join("second.pdf"));
    std::fs::write(&a, b"hello").unwrap();
    std::fs::write(&b, b"%PDF").unwrap();
    let files = pasted_files(ClipAttachment::Files(vec![a.clone(), b])).expect("files");
    assert_eq!(files.len(), 2, "the dialog says how many were copied");
    assert_eq!(files[0].name, "notes.txt");
    assert_eq!(files[0].mimetype, "text/plain");
    assert_eq!(files[0].bytes.as_slice(), b"hello");
    assert!(pasted_files(ClipAttachment::Files(vec![dir.join("gone.bin")])).is_err());

    // A file over the cap is refused by its size WITHOUT being read: a sparse file of the cap
    // plus one byte holds no data, and what comes back is exactly long enough to be refused.
    let big = dir.join("big.bin");
    let cap = pa_matrix_timeline::attach::MAX_FILE_BYTES;
    std::fs::File::create(&big)
        .unwrap()
        .set_len(cap + 1)
        .unwrap();
    let files = pasted_files(ClipAttachment::Files(vec![big])).expect("described, not read");
    assert_eq!(files[0].bytes.len() as u64, cap + 1);
    let _ = std::fs::remove_dir_all(&dir);

    // ---- who gets the key ------------------------------------------------------------------
    let mut app = make_app("mx-paste");
    app.platform.clipboard = Box::new(pa_platform::null::NullClipboard::holding(
        ClipAttachment::Image {
            width: 3,
            height: 2,
            rgba: rgba.clone(),
        },
    ));
    // The message box does not have the focus (the panel is not even open): the paste is not
    // taken, so whatever has the focus gets its text paste as always.
    assert!(!app.matrix_paste_attachment());

    // ---- what the answer does --------------------------------------------------------------
    let offer = pasted_files(ClipAttachment::Image {
        width: 3,
        height: 2,
        rgba,
    });
    let g = app.matrix.generation();
    app.on_matrix_answer(MatrixAnswer::Pasted(g + 1, offer.clone()));
    assert!(
        !app.modals.is_open(),
        "pasted into a room that is no longer the open one"
    );
    app.on_matrix_answer(MatrixAnswer::Pasted(g, offer));
    assert!(
        app.modals.is_open(),
        "the Send this picture? dialog is open"
    );
}

// ---- Matrix and Mumble do not depend on the game server -----------------------------------------

/// The reconnect curtain covers the game and leaves the docked windows alone. It was laid over
/// the whole window, in a layer above the docks, so a server that was away also took the clicks
/// meant for Matrix and Mumble.
#[cfg(feature = "matrix")]
#[test]
fn the_reconnect_curtain_leaves_the_docked_windows_usable() {
    let mut app = make_app("curtain-docks");
    app.matrix_toggle(None);
    app.boot.screen = pa_ui_boot::Screen::Lost;
    let mut h = harness_state((1000.0, 600.0), app, |ui, app| {
        let ctx = ui.ctx().clone();
        let _ = app.show_boot(&ctx);
        frame(&ctx, app);
    });
    h.run();
    h.run();
    let (dl, _) = h.state().dock.effective(1000.0);
    assert!(dl > 100.0, "the Matrix window is docked, {dl}");
    let order_at = |h: &Harness<'_, App>, x: f32| {
        h.ctx
            .layer_id_at(egui::pos2(x, 300.0))
            .map(|l| l.order)
    };
    assert_eq!(
        order_at(&h, dl / 2.0),
        Some(egui::Order::Middle),
        "a click on the Matrix window reaches it"
    );
    assert_eq!(
        order_at(&h, dl + (1000.0 - dl) / 2.0),
        Some(egui::Order::Foreground),
        "and the game column is behind the curtain"
    );
}

#[test]
fn the_game_column_is_what_the_docks_leave() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0));
    let c = crate::window::game_column(screen, 300.0, 200.0);
    assert_eq!((c.left(), c.right(), c.height()), (300.0, 800.0, 600.0));
    assert_eq!(crate::window::game_column(screen, 0.0, 0.0), screen);
    // Docks wider than the window leave a sliver, never a negative or empty rectangle.
    assert!(crate::window::game_column(screen, 900.0, 900.0).width() >= 1.0);
}

/// A login stored on this device starts its session at launch, with no game server in the
/// picture: no origin, no join, nobody has said who the viewer is. A server answering 502 used
/// to mean no Matrix, because the session waited for the room's `viewerIdentity`.
#[cfg(feature = "matrix")]
#[test]
fn matrix_02_a_stored_login_starts_without_the_game_server() {
    use pa_matrix_session::storage::{LocalState, StoredSession};
    let mut app = make_app("matrix-stored");
    let secrets: Arc<dyn pa_platform::SecretStore> = Arc::new(Mem::default());
    app.matrix.secrets = Some(secrets.clone());
    app.matrix_start_stored();
    assert!(
        app.matrix.session.is_none(),
        "nothing stored: nothing starts"
    );
    let local = LocalState::new(app.paths.data_dir.join("matrix"), secrets);
    // A homeserver that refuses the connection at once, on this machine.
    assert!(local.save_session(
        "ada",
        &StoredSession {
            hs_base_url: "http://127.0.0.1:1".into(),
            hs_origin: "http://127.0.0.1:1".into(),
            user_id: "@ada:hs.test".into(),
            device_id: "DEV".into(),
            access_token: "token".into(),
            saved_at: 1,
        },
    ));
    assert!(app.origin.is_none(), "no game server was ever chosen");
    app.matrix_start_stored();
    let s = app.matrix.session.clone().expect("the session started");
    assert_eq!(s.identity(), "ada");
    // The server comes back and names the same account: the session is kept, not restarted.
    app.matrix_identity("ada");
    assert_eq!(app.matrix.session.as_ref().map(|s| s.identity()), Some("ada".to_owned()));
    assert!(app.menus.bar.matrix_ready);
    app.matrix_shutdown();
}

// ---- the docked windows keep their width ---------------------------------------------------------

/// Presses at `from`, moves to `to` and lets go, a frame for each step.
#[cfg(any(feature = "matrix", feature = "voice"))]
fn drag(h: &mut Harness<'_, App>, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.hover_at(from);
    h.run();
    h.event(button(from, true));
    h.run();
    h.event(egui::Event::PointerMoved(to));
    h.run();
    h.event(button(to, false));
    h.run();
    h.run();
}

/// The Matrix window is dragged narrower: the width is written when the grip is let go, it is
/// still there after the window was closed and opened, and a fresh start reads it back. It used
/// to be the default again on every start and after every close, because nothing kept it.
#[cfg(feature = "matrix")]
#[test]
fn a_dragged_matrix_window_keeps_its_width_over_a_close_and_a_restart() {
    const W: f32 = 1600.0;
    let mut app = make_app("matrix-width");
    app.matrix_toggle(None);
    let mut h = harness_state((W, 600.0), app, |ui, app| frame(&ui.ctx().clone(), app));
    h.run();
    h.run();
    let (before, _) = h.state().dock.effective(W);
    assert!(h.state().prefs.get_str("pa-mx-win-w").is_none());
    // The grip is the window's inner edge.
    drag(
        &mut h,
        egui::pos2(before - 3.0, 300.0),
        egui::pos2(before - 53.0, 300.0),
    );
    let (after, _) = h.state().dock.effective(W);
    assert!(
        (before - after - 50.0).abs() < 2.0,
        "dragged 50 px narrower: {before} to {after}"
    );
    let stored = h.state().prefs.get_str("pa-mx-win-w").map(str::to_owned);
    assert_eq!(stored, Some(format!("{}px", after.round())), "written on release");
    assert_eq!(
        pa_shell::Prefs::load(&h.state().paths).get_str("pa-mx-win-w"),
        stored.as_deref(),
        "and it is on disk"
    );
    // Closed and opened again.
    h.state_mut().matrix_toggle(None);
    h.run();
    assert_eq!(h.state().dock.left, None);
    h.state_mut().matrix_toggle(None);
    h.run();
    assert_eq!(h.state().dock.effective(W).0, after);
    // A fresh start knows nothing but the prefs.
    h.state_mut().matrix_toggle(None);
    h.run();
    h.state_mut().matrix.width = None;
    h.state_mut().matrix_toggle(None);
    h.run();
    assert_eq!(h.state().dock.effective(W).0.round(), after.round());
}

#[cfg(feature = "matrix")]
#[test]
fn a_stored_window_width_is_read_with_or_without_its_unit() {
    use crate::matrix_host::stored_dock_width as w;
    assert_eq!(w(Some("512px")), Some(512.0));
    assert_eq!(w(Some("512")), Some(512.0), "the original wrote the bare number");
    assert_eq!(w(Some("0px")), None);
    assert_eq!(w(Some("wide")), None);
    assert_eq!(w(None), None);
}

/// The same for the Mumble window: a dragged width is in its prefs file once the grip is let go.
/// It was written only when the window was next closed with its button, so a quit lost it.
#[cfg(feature = "voice")]
#[test]
fn a_dragged_mumble_window_is_saved_when_the_grip_is_let_go() {
    const W: f32 = 1600.0;
    let mut app = make_app("mumble-width");
    app.voice_toggle_panel();
    let mut h = harness_state((W, 600.0), app, |ui, app| frame(&ui.ctx().clone(), app));
    h.run();
    h.run();
    let (_, before) = h.state().dock.effective(W);
    let stored = |h: &Harness<'_, App>| {
        let file = h.state().paths.data_dir.join(crate::voice::PREFS_FILE);
        pa_mumble::PrefStore::get(&crate::voice::FilePrefs::open(Some(file)), "pa-mb-win-w")
    };
    let was = stored(&h);
    // The grip is the window's inner edge, its left one: moving right makes it narrower.
    let edge = W - before;
    drag(
        &mut h,
        egui::pos2(edge + 3.0, 300.0),
        egui::pos2(edge + 43.0, 300.0),
    );
    let (_, after) = h.state().dock.effective(W);
    assert!(
        (before - after - 40.0).abs() < 2.0,
        "dragged 40 px narrower: {before} to {after}"
    );
    assert_ne!(stored(&h), was, "nothing was written on release");
    assert_eq!(stored(&h), Some(format!("{}", after.round())));
    h.state_mut().voice_shutdown();
}
