//! Parity round 1: the wiring findings of the audit, each proven on the application without a
//! window (OPEN-APP-1). A test here fails when the wire it names is cut.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::events::Mailbox;

fn make_app(tag: &str) -> App {
    let dir = std::env::temp_dir().join(format!("pa-app-p1-{tag}-{}", std::process::id()));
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

/// Polls `f` until it holds (the services answer on their own threads).
#[allow(dead_code)]
fn eventually(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{what}: not reached in time");
}

#[test]
fn scene_07_a_dropped_connection_keeps_the_curtain_and_does_not_rejoin_by_itself() {
    use pa_ui_boot::Screen;
    let mut app = make_app("reconnect");
    // The session said the server is gone: the boot chrome shows the curtain, and the session
    // polls `/health` on its own schedule (1500 ms, then every 2000 ms).
    app.boot_event(BootEvent::Closed(pa_net::CloseReason::ServerGone));
    assert_eq!(app.boot.screen, Screen::Lost);
    // The scene's verdict on the same close must not restart the visit: that would overwrite the
    // curtain and re-join at once, in a loop, against a server that is down.
    app.run_scene_intents(vec![SceneIntent::Reconnecting]);
    assert_eq!(
        app.boot.screen,
        Screen::Lost,
        "the curtain stays until /health answers"
    );
    // `/health` answered: now, and only now, the visit restarts.
    app.boot_event(BootEvent::ServerBack);
    assert_ne!(app.boot.screen, Screen::Lost);
}

#[test]
fn mumble_31_the_engine_is_started_with_the_bundles_noise_model() {
    let dir = std::env::temp_dir().join(format!("pa-app-p1-df-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for class in [
        crate::resources::Resource::Fonts,
        crate::resources::Resource::DeepFilter,
    ] {
        std::fs::create_dir_all(dir.join(class.dir_name())).unwrap();
    }
    let res = crate::resources::Resources::locate_in(Some(dir.clone()), None).unwrap();
    assert!(
        engine_config(Some(&res)).deepfilter_model.is_none(),
        "a bundle without the archive offers no model"
    );
    std::fs::write(res.deepfilter_model(), b"archive").unwrap();
    assert_eq!(
        engine_config(Some(&res)).deepfilter_model,
        Some(res.deepfilter_model()),
        "the archive the bundle carries is handed to the engine"
    );
    assert!(engine_config(None).deepfilter_model.is_none());
}

#[cfg(feature = "voice")]
mod voice {
    use super::*;
    use pa_audio::EngineEvent;
    use pa_voice_ui::Intent as VoiceIntent;

    /// An app whose audio engine has no noise model, so what the filter says is deterministic.
    fn app_with_voice(tag: &str) -> App {
        let mut app = make_app(tag);
        let (h, _events) = pa_audio::AudioEngine::start(pa_audio::EngineConfig::default()).unwrap();
        app.subsystems.audio = Some(h);
        assert!(app.voice_start(), "the service starts");
        app
    }

    fn state(app: &App) -> Option<pa_mumble::service::VoiceState> {
        app.voice.handle().and_then(pa_mumble::MumbleHandle::state)
    }

    #[test]
    fn mumble_27_and_39_a_microphone_that_will_not_open_shows_in_the_voice_header() {
        let mut app = app_with_voice("mic-error");
        // The engine words a failed open `microphone: <reason>`.
        app.on_audio_event(EngineEvent::Error("microphone: no such device".to_owned()));
        eventually("the header", || {
            state(&app)
                .is_some_and(|s| s.error.as_deref() == Some("mic unavailable: no such device"))
        });
        // Other engine errors are not the microphone's.
        assert_eq!(
            crate::voice::engine_report(&EngineEvent::Error("output device lost".to_owned())),
            None
        );
    }

    #[test]
    fn mumble_31_a_filter_that_could_not_run_is_shown_as_a_note() {
        let mut app = app_with_voice("filter-error");
        app.on_audio_event(EngineEvent::NoiseFilterUnavailable("boom".to_owned()));
        eventually("the note", || {
            state(&app)
                .is_some_and(|s| s.notice.as_deref() == Some("Noise filter unavailable: boom"))
        });
    }

    #[test]
    fn mumble_31_ticking_the_noise_filter_without_a_model_says_so_and_stays_unticked() {
        let mut app = app_with_voice("filter-guard");
        app.run_voice_intents(vec![VoiceIntent::NoiseFilter(true)]);
        eventually("the note", || {
            state(&app).is_some_and(|s| {
                s.notice.as_deref()
                    == Some("Noise filter unavailable: the model is not in this build")
                    && !s.noise_filter
            })
        });
        // Switching it off is always allowed.
        app.run_voice_intents(vec![VoiceIntent::NoiseFilter(false)]);
    }

    /// A platform that takes every accelerator, so the OS half of MUMBLE-47 is in force.
    struct TakesAll;
    impl pa_platform::GlobalHotkeys for TakesAll {
        fn register(
            &mut self,
            _: &pa_platform::accelerator::Accelerator,
        ) -> pa_platform::Result<u32> {
            Ok(1)
        }
        fn unregister(&mut self, _: u32) {}
        fn events(&mut self) -> Vec<(u32, bool)> {
            Vec::new()
        }
    }

    fn hotkey_settings() -> pa_mumble::Settings {
        pa_mumble::Settings {
            hotkey_mute_mic: "Shift+Ctrl+M".to_owned(),
            hotkey_deafen: "F9".to_owned(),
            ..pa_mumble::Settings::default()
        }
    }

    #[test]
    fn mumble_47_a_hotkey_the_os_would_not_take_is_matched_while_the_window_has_focus() {
        use crate::voice::HotkeyAction;
        let mut app = make_app("hotkey-fallback");
        // The null platform takes nothing (a Wayland session without the portal).
        app.apply_voice_hotkeys(&hotkey_settings());
        // The stored form is matched in its canonical spelling.
        assert_eq!(
            app.voice.fallback_hit("Ctrl+Shift+M"),
            Some(HotkeyAction::Mic)
        );
        assert_eq!(app.voice.fallback_hit("F9"), Some(HotkeyAction::Deafen));
        assert_eq!(app.voice.fallback_hit("Ctrl+M"), None);
        assert_eq!(app.voice.fallback_hit("M"), None);
    }

    #[test]
    fn mumble_47_a_hotkey_the_os_took_is_not_also_matched_in_the_window() {
        let mut app = make_app("hotkey-registered");
        app.platform.hotkeys = Box::new(TakesAll);
        app.apply_voice_hotkeys(&hotkey_settings());
        assert_eq!(
            app.voice.fallback_hit("Ctrl+Shift+M"),
            None,
            "it would toggle twice: once from the OS and once from the focused window"
        );
        assert_eq!(app.voice.fallback_hit("F9"), None);
    }
}

#[cfg(feature = "conference")]
#[test]
fn conference_71_a_call_starts_from_the_volumes_of_earlier_calls() {
    let mut app = make_app("peervol");
    assert!(app.call_options(false).saved_volumes.is_empty());
    let mut book = std::collections::HashMap::new();
    book.insert("Ada".to_owned(), 0.3_f32);
    app.store_call_volumes(&book);
    // The next call asks the store, and the store survives a restart (the file is read back).
    assert_eq!(
        app.call_options(false).saved_volumes,
        vec![("Ada".to_owned(), 0.3)]
    );
    let reread = pa_shell::Prefs::load(&app.paths);
    assert_eq!(
        crate::call_store::load_peer_volumes(&reread),
        vec![("Ada".to_owned(), 0.3)]
    );
}

#[cfg(feature = "webhost")]
mod arcade {
    use super::*;

    fn cabinet_requests(seen: &std::sync::Mutex<Vec<(String, String)>>) -> usize {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p.starts_with("/arcade/catalog"))
            .count()
    }

    /// A plain HTTP server that answers every request with `body` and records the paths.
    fn server(
        app: &App,
        body: &'static str,
    ) -> (u16, Arc<std::sync::Mutex<Vec<(String, String)>>>) {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let s = seen.clone();
        app.rt.spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let s = s.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = req.split_whitespace().nth(1).unwrap_or("").to_owned();
                    s.lock().unwrap().push((path, String::new()));
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        (port, seen)
    }

    const CATALOG: &str = r#"{"games":[{"id":"doom","title":"Doom Classic","emulator":"jsdos","file":"doom.jsdos"}]}"#;

    #[test]
    fn arcade_12_a_cabinet_reached_under_another_modal_opens_nothing() {
        let mut app = make_app("arcade-12");
        let (port, seen) = server(&app, CATALOG);
        app.origin = Some(format!("http://127.0.0.1:{port}"));
        // A confirmation is up.
        app.modals_alert("Something else is being asked");
        assert!(app.other_modal_open());
        app.arcade_open(3, 4);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(
            cabinet_requests(&seen),
            0,
            "the picker was refused: no catalog was fetched"
        );
        assert!(
            !app.arcade_host.keyboard_blocked(),
            "and the world keeps its keys (ARCADE-52a)"
        );
        // Once the modal is gone the same arrival opens the picker.
        app.modals = pa_kit::ModalStack::default();
        assert!(!app.other_modal_open());
        app.arcade_open(3, 4);
        eventually("the catalog", || cabinet_requests(&seen) == 1);
    }

    #[test]
    fn arcade_51_another_modal_opening_closes_the_picker_through_its_dismissal_path() {
        let mut app = make_app("arcade-51");
        let (port, seen) = server(&app, CATALOG);
        app.origin = Some(format!("http://127.0.0.1:{port}"));
        app.arcade_open(3, 4);
        eventually("the catalog", || cabinet_requests(&seen) == 1);
        // The answer arrives through the mailbox; feed it as the loop does.
        let mut shown = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !shown {
            for ev in app.mailbox.drain() {
                if let AppEvent::Answer(a) = ev {
                    app.on_answer(a);
                }
            }
            shown = app
                .arcade_host
                .arcade
                .as_ref()
                .is_some_and(pa_arcade::Arcade::dialog_open);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(shown, "the picker is up");
        assert!(app.arcade_host.keyboard_blocked());
        // A television dialog, a portal picker or anything else opens: ours closes, and the keys
        // go back to the world.
        app.modals_alert("Another modal");
        app.sync_arcade_modal();
        let arcade = app.arcade_host.arcade.as_ref().unwrap();
        assert!(!arcade.dialog_open(), "only one modal exists at a time");
        assert!(!app.arcade_host.keyboard_blocked());
    }
}

#[cfg(feature = "matrix")]
mod matrix {
    use super::*;
    use crate::hooks::Answer;
    use crate::matrix_host::MatrixAnswer;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;
    use pa_matrix_model::ThreadInfoVm;
    use pa_matrix_model::vm::{Membership, RoomRowVm};
    use pa_matrix_session::{BootRefusal, MatrixSession, SessionServices, StorePaths};

    fn dock_harness(app: App) -> Harness<'static, App> {
        pa_kit::testing::harness_state((640.0, 600.0), app, |ui, app| {
            let ctx = ui.ctx().clone();
            let mut dock = app.dock;
            let m = app.show_matrix_dock(&ctx, &mut dock);
            app.dock = dock;
            app.run_matrix_intents(m);
        })
    }

    fn row(id: &str, name: &str) -> RoomRowVm {
        RoomRowVm {
            room_id: id.to_owned(),
            membership: Membership::Join,
            name: name.to_owned(),
            is_dm: false,
            is_invite: false,
            encrypted: false,
            joined_count: 2,
            invited_count: 0,
            unread: 0,
            highlight: 0,
            preview: String::new(),
            last_ts: 0,
            inviter_id: String::new(),
            inviter_name: String::new(),
            invite_is_direct: false,
            avatar_mxc: None,
        }
    }

    fn pump(app: &mut App) {
        for ev in app.mailbox.drain() {
            if let AppEvent::Answer(a) = ev {
                app.on_answer(a);
            }
        }
    }

    /// A restart: the Matrix window is open on the room it showed last, and the session is not
    /// ready yet. The room is not asked for into the void (that request was lost, and the room
    /// read `No messages yet` until the reader left it and came back); and a request that does
    /// arrive without a client is kept for the moment the session is ready.
    #[test]
    fn matrix_94_a_room_restored_before_the_session_is_ready_is_not_lost() {
        let mut app = make_app("restored-room");
        app.matrix.open = true;
        app.matrix
            .panel
            .restore_nav(&pa_matrix_ui::nav::snapshot_from_json(
                r#"{"view":"room","roomId":"!r:hs.test"}"#,
            ));
        let mut h = dock_harness(app);
        h.run();
        h.run();
        assert!(!h.state().matrix.panel.signed_in());
        assert_eq!(
            h.state().matrix.pending_open,
            None,
            "the panel asked for a room before it was signed in"
        );
        // The session is ready: now the panel asks. This rig has no client, so the request is
        // kept instead of dropped.
        let _ = h.state_mut().matrix.panel.set_signed_in(true);
        h.run();
        assert_eq!(
            h.state().matrix.pending_open,
            Some(("!r:hs.test".to_owned(), None))
        );
        // Leaving the room withdraws it.
        h.state_mut().matrix.panel.show_view(pa_matrix_ui::nav::View::Rooms);
        h.run();
        assert_eq!(h.state().matrix.pending_open, None);
    }

    /// Paste a picture, press Enter: it is sent. `Send this picture?` used to start on Cancel, so
    /// the same two keys threw the picture away. What is typed in the message box stays there:
    /// the Enter belongs to the dialog, not to the box behind it.
    #[test]
    fn matrix_74_a_pasted_picture_is_sent_with_enter_and_the_typed_text_is_not() {
        use pa_platform::ClipAttachment;
        let mut app = make_app("paste-enter");
        app.matrix.open = true;
        let _ = app.matrix.panel.set_signed_in(true);
        let _ = app.matrix.panel.set_rooms(vec![row("!r:hs.test", "Team")]);
        app.matrix
            .panel
            .restore_nav(&pa_matrix_ui::nav::snapshot_from_json(
                r#"{"view":"room","roomId":"!r:hs.test"}"#,
            ));
        let mut h = pa_kit::testing::harness_state((640.0, 600.0), app, |ui, app| {
            let ctx = ui.ctx().clone();
            let mut dock = app.dock;
            let m = app.show_matrix_dock(&ctx, &mut dock);
            app.dock = dock;
            app.run_matrix_intents(m);
            let mut kit = Vec::new();
            app.modals.show(&ctx, &mut kit);
            app.settle_matrix_dialogs();
        });
        h.run();
        h.state_mut()
            .matrix
            .panel
            .composer_mut()
            .set_draft("typed, not sent");
        h.run();
        let ctx = h.ctx.clone();
        assert!(
            h.state_mut().matrix.panel.composer_mut().has_focus(&ctx),
            "the message box has the focus, as it does when a picture is pasted"
        );

        let picture = || {
            crate::matrix_host::pasted_files(ClipAttachment::Image {
                width: 2,
                height: 2,
                rgba: vec![255; 16],
            })
        };
        let g = h.state().matrix.generation();
        h.state_mut()
            .on_matrix_answer(MatrixAnswer::Pasted(g, picture()));
        h.run();
        assert!(h.state().modals.is_open());
        // Two controls are called Send: the message box's own button and the dialog's.
        assert!(
            h.query_all_by_label("Send").any(|n| n.is_focused()),
            "the dialog's Send is the default"
        );
        assert!(
            !h.state_mut().matrix.panel.composer_mut().has_focus(&ctx),
            "the message box gave the keyboard to the dialog"
        );
        h.key_press(egui::Key::Enter);
        h.run();
        h.run();
        assert!(!h.state().modals.is_open(), "Enter answered the dialog");
        let c = h.state_mut().matrix.panel.composer_mut();
        // This rig has no room model to upload to, so the send that was started reports its
        // failure. A cancelled dialog leaves no status line at all.
        assert_eq!(
            c.status().map(|(t, _)| t.to_owned()),
            Some("Couldn't send that file.".to_owned()),
            "the send was started: Enter was Send, not Cancel"
        );
        assert_eq!(
            c.saved_draft("!r:hs.test"),
            Some("typed, not sent"),
            "the Enter did not send the message box as well"
        );
        assert!(c.has_focus(&ctx), "the focus is back in the message box");
    }

    /// `Load older messages` of the media overview is executed (it answered "Not available in
    /// this build yet."). This rig has no room model, so what can be seen here is that the
    /// request reaches the host and is answered in the view; with a room model it is the room's
    /// `paginate_back`, whose state comes back as a `Pagination` answer.
    #[test]
    fn matrix_85_load_older_messages_of_the_media_overview_is_executed() {
        let mut app = make_app("media-older");
        app.matrix.open = true;
        let _ = app.matrix.panel.set_signed_in(true);
        let _ = app.matrix.panel.set_rooms(vec![row("!r:hs.test", "Team")]);
        app.matrix
            .panel
            .restore_nav(&pa_matrix_ui::nav::snapshot_from_json(
                r#"{"view":"media","roomId":"!r:hs.test"}"#,
            ));
        let mut h = dock_harness(app);
        h.run();
        h.get_by_label("Load older messages").click();
        h.run();
        h.run();
        assert!(
            h.query_by_label_contains("Not available in this build")
                .is_none(),
            "the button is no longer a stub"
        );
        assert!(
            h.query_by_label_contains("Matrix is not connected")
                .is_some(),
            "without a room model the view says why nothing loads"
        );

        // What the page's end looks like from the host: the pagination state it posts reaches the
        // view, here the reached start, which takes the button away.
        let g = h.state().matrix.generation();
        h.state_mut()
            .on_matrix_answer(MatrixAnswer::Pagination(g, false, true, String::new()));
        h.run();
        assert!(h.query_by_label("Load older messages").is_none());
        assert!(
            h.query_by_label_contains("covers this whole conversation")
                .is_some()
        );
    }

    #[test]
    fn matrix_82_the_threads_list_is_asked_for_and_what_arrives_is_shown() {
        let mut app = make_app("threads");
        app.matrix.open = true;
        let _ = app.matrix.panel.set_signed_in(true);
        let _ = app.matrix.panel.set_rooms(vec![row("!r:hs.test", "Team")]);
        app.matrix
            .panel
            .restore_nav(&pa_matrix_ui::nav::snapshot_from_json(
                r#"{"view":"threads","roomId":"!r:hs.test"}"#,
            ));
        let mut h = dock_harness(app);
        h.run();
        // The view asked for the list (`LoadThreads`) and the host answered it: with no session
        // the view says so instead of staying on "Loading threads…" for ever.
        assert!(
            h.query_by_label_contains("Matrix is not connected")
                .is_some(),
            "the request was handled, not answered with a toast"
        );
        // A list for the open room is shown...
        let g = h.state().matrix.generation();
        let thread = ThreadInfoVm {
            root_id: "$t".to_owned(),
            count: 3,
            root_preview: "Standup notes".to_owned(),
            root_sender_name: "Ada".to_owned(),
            ..ThreadInfoVm::default()
        };
        h.state_mut()
            .on_answer(Answer::Matrix(MatrixAnswer::Threads(
                g,
                "!r:hs.test".to_owned(),
                vec![thread.clone()],
                String::new(),
            )));
        h.run();
        assert!(h.query_by_label_contains("Standup notes").is_some());
        // ...and one for a room that is no longer open is not.
        let other = ThreadInfoVm {
            root_preview: "Old room".to_owned(),
            root_id: "$o".to_owned(),
            ..thread
        };
        h.state_mut()
            .on_answer(Answer::Matrix(MatrixAnswer::Threads(
                g + 5,
                "!old:hs.test".to_owned(),
                vec![other],
                String::new(),
            )));
        h.run();
        assert!(h.query_by_label_contains("Old room").is_none());
        assert!(h.query_by_label_contains("Standup notes").is_some());
    }

    #[test]
    fn matrix_19_start_fresh_bumps_the_namespace_and_lifts_the_refusal() {
        let mut app = make_app("fresh");
        app.origin = Some("http://127.0.0.1:9".to_owned());
        let http = app.http().unwrap();
        let dir = app.paths.data_dir.join("matrix");
        let (handle, _signals) = MatrixSession::start_on(
            app.rt.handle().clone(),
            "alice",
            StorePaths { dir: dir.clone() },
            &http,
            SessionServices::null(),
        );
        app.matrix.session = Some(handle);
        // A boot that was refused because the sign-out did not finish.
        app.matrix.panel.login.refusal = Some(BootRefusal::WipePending);
        let local = pa_matrix_session::storage::LocalState::new(
            dir,
            Arc::new(pa_platform::null::NullSecretStore),
        );
        assert_eq!(local.nsgen("alice"), 0);
        app.run_matrix_session_intent(pa_matrix_session::Intent::StartFresh);
        eventually("the refusal is lifted", || {
            pump(&mut app);
            app.matrix.panel.login.refusal.is_none()
        });
        assert_eq!(
            local.nsgen("alice"),
            1,
            "the next boot derives a new namespace"
        );
    }
}

#[test]
fn shell_07_the_hud_close_button_keeps_the_shell_model_in_step() {
    let mut app = make_app("close-model");
    app.shell.window_created();
    app.shell.set_close_to_tray(true);
    assert!(app.shell.window().visible);
    app.request_close();
    assert!(
        !app.shell.window().visible,
        "close-to-tray hid the window but the model still says visible"
    );
}

#[test]
fn shell_08_close_and_relaunch_run_the_whole_quit_sequence() {
    // Close without close-to-tray quits through the shell's sequence (request_close).
    let mut app = make_app("quit-close");
    app.request_close();
    if cfg!(target_os = "macos") {
        // DEV-SHELL-1: on macOS a close hides the window and the application keeps running.
        assert!(!app.quit);
        assert!(app.shutdown_log.is_empty());
    } else {
        assert!(app.quit);
        assert_eq!(app.shutdown_log, vec!["voice", "time_tracking"]);
    }

    // The update relaunch goes through the same sequence.
    let mut app = make_app("quit-relaunch");
    app.relaunch(&std::path::PathBuf::from("/nonexistent/pa-relaunch-test"));
    assert!(app.quit);
    assert_eq!(app.shutdown_log, vec!["voice", "time_tracking"]);
}
