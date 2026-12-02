//! The cabinet lifecycle as the host sees it, against a scripted helper: spawning, what is asked
//! of the network, saves, close ordering and abort at every async checkpoint.

mod common;

use base64::Engine as _;
use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use pa_arcade::ipc::{HelperMsg, HostMsg};
use pa_arcade::{Arcade, ArcadeGame, ContentResult, Intent, WebhostKind, WebhostUnavailable};
use pa_wire::{ClientMsg, ServerMsg, Tile};
use serde_json::json;

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

fn unb64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

/// Opens the picker over `games` and picks one; returns the harness and the intents of the pick.
fn started(
    fleet: &Fleet,
    games: Vec<ArcadeGame>,
    pick: &str,
) -> (Harness<'static, App>, Vec<Intent>) {
    let (mut h, _) = picker(fleet, games, None);
    take(&mut h);
    click(&mut h, &format!("Title {pick}"));
    let out = take(&mut h);
    (h, out)
}

/// The answer to helper request `id`: the status of the last frame and every frame's body joined.
fn content_for(sent: &[HostMsg], id: u64) -> Option<(u16, Vec<u8>)> {
    let mut body = Vec::new();
    let mut out = None;
    for m in sent {
        if let HostMsg::Content {
            id: i,
            status,
            body_b64,
            more,
            ..
        } = m
        {
            if *i != id {
                continue;
            }
            assert!(
                body_b64.len() + 512 < pa_arcade::ipc::MAX_FRAME,
                "a frame must fit the IPC cap"
            );
            body.extend(unb64(body_b64));
            if !*more {
                out = Some(*status);
            }
        }
    }
    out.map(|s| (s, body))
}

fn fetch_token(intents: &[Intent]) -> (u64, String) {
    intents
        .iter()
        .find_map(|i| match i {
            Intent::FetchContent { id, path } => Some((*id, path.clone())),
            _ => None,
        })
        .expect("a FetchContent")
}

fn poll(h: &mut Harness<'static, App>, t: f64) -> Vec<Intent> {
    h.state_mut().a.poll(t)
}

#[test]
fn opening_blocks_the_keyboard_and_restores_it_on_every_path() {
    let fleet = Fleet::default();
    let mut a = Arcade::with_launcher(fleet.launcher());
    a.set_zone("uponu");
    // ARCADE-02: the world keyboard goes at once, before any network answer.
    let first = a.open(3, 4);
    assert_eq!(kb(&first), [false]);
    assert!(
        first
            .iter()
            .any(|i| matches!(i, Intent::FetchCatalog { .. }))
    );
    assert!(
        a.open(3, 4).is_empty(),
        "re-entry while fetching is ignored"
    );
    // A cancelled fetch gives the keyboard back; its late answers are ignored.
    let t = ticket_of(&first);
    assert_eq!(kb(&a.cancel_open()), [true]);
    assert!(a.on_catalog(t, vec![game("keen", false)]).is_empty());
    assert!(!a.dialog_open());
    // The first answer is kept, so the next open goes straight to the allow-list.
    let second = a.open(3, 4);
    assert!(second.iter().any(|i| matches!(i, Intent::FetchAllowed { zone, cabinet, .. } if zone == "uponu" && cabinet == "3,4")));
    assert!(
        !second
            .iter()
            .any(|i| matches!(i, Intent::FetchCatalog { .. }))
    );
    // ARCADE-12 guard 2: a modal that opened during the awaits ends the open and restores input.
    a.set_other_modal_open(true);
    let out = a.on_allowed(ticket_of(&second), None);
    assert_eq!(kb(&out), [true]);
    assert!(!a.dialog_open() && !a.keyboard_blocked());
    // ARCADE-12 guard 1: refused while the app's modal is open, and nothing was disabled.
    assert!(a.open(3, 4).is_empty());
    assert!(!a.keyboard_blocked());
}

#[test]
fn a_failed_catalog_is_cached_as_empty_for_the_run_arcade_47() {
    let fleet = Fleet::default();
    let mut a = Arcade::with_launcher(fleet.launcher());
    let o = a.open(1, 1);
    let t = ticket_of(&o);
    // No zone known: the allow-list is not asked, the picker opens at once.
    a.on_catalog(t, Vec::new());
    assert!(a.dialog_open());
    let mut h = app(a);
    assert!(has(&h, "No games are installed."));
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().a.dialog_open());
    let again = h.state_mut().a.open(1, 1);
    assert!(
        !again
            .iter()
            .any(|i| matches!(i, Intent::FetchCatalog { .. })),
        "never refetched"
    );
}

#[test]
fn picking_a_game_spawns_a_helper_and_opens_the_catalog_entry() {
    let fleet = Fleet::default();
    let (h, out) = started(
        &fleet,
        vec![game("keen", false), game("doom", true)],
        "keen",
    );
    assert_eq!(fleet.count(), 1);
    assert_eq!(
        fleet.link(0).lock().unwrap().kind,
        Some(WebhostKind::Cabinet)
    );
    let sent = fleet.sent(0);
    assert_eq!(sent.len(), 1, "a single player game sends no Launch");
    let HostMsg::Open {
        kind,
        target,
        title,
    } = &sent[0]
    else {
        panic!("{sent:?}")
    };
    assert_eq!(kind, "cabinet");
    assert_eq!(title, "🕹 Title keen");
    let v: serde_json::Value = serde_json::from_str(target).unwrap();
    assert_eq!(
        v,
        json!({"id":"keen","title":"Title keen","blurb":"Blurb keen","emulator":"jsdos","file":"keen.jsdos","version":"v1","multiplayer":false})
    );
    // The picker is gone, the cabinet keeps the keyboard blocked: no restore in between.
    assert!(kb(&out).is_empty());
    assert!(h.state().a.cabinet_open() && h.state().a.keyboard_blocked());
    assert!(!h.state().a.dialog_open());
}

#[test]
fn a_second_open_is_ignored_while_a_cabinet_is_up_arcade_16() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    assert!(h.state_mut().a.open(1, 1).is_empty());
    assert_eq!(fleet.count(), 1);
}

#[test]
fn the_game_file_is_fetched_with_the_bearer_path_and_answered_to_the_helper() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 7,
            path: "games/keen.jsdos?v=v1".into(),
        },
    );
    let out = poll(&mut h, 100.0);
    let (token, path) = fetch_token(&out);
    assert_eq!(path, "/arcade/content/keen.jsdos?v=v1");
    // Nothing is answered until the download lands.
    assert!(content_for(&fleet.sent(0), 7).is_none());
    h.state_mut()
        .a
        .on_content(token, ContentResult::ok(b"PK\x03\x04zz".to_vec()));
    assert_eq!(
        content_for(&fleet.sent(0), 7),
        Some((200, b"PK\x03\x04zz".to_vec()))
    );
    // A 401 reaches the page as 401 ("sign in required" is its message).
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 8,
            path: "games/keen.jsdos".into(),
        },
    );
    let out = poll(&mut h, 200.0);
    let (token, _) = fetch_token(&out);
    h.state_mut()
        .a
        .on_content(token, ContentResult::status(401));
    assert_eq!(content_for(&fleet.sent(0), 8), Some((401, vec![])));
}

#[test]
fn the_helper_may_only_read_its_own_game_and_its_own_save() {
    let fleet = Fleet::default();
    let (mut h, _) = started(
        &fleet,
        vec![game("keen", false), game("doom", false)],
        "keen",
    );
    for (id, path) in [
        (1, "games/doom.jsdos"),
        (2, "games/../x"),
        (3, "games/%2e%2e%2fx"),
        (4, "saves/doom"),
        (5, "saves/keen/extra"),
        (6, "elsewhere/keen"),
    ] {
        fleet.tell(
            0,
            HelperMsg::ContentRequest {
                id,
                path: path.into(),
            },
        );
        let out = poll(&mut h, 1.0);
        assert!(
            out.iter()
                .all(|i| !matches!(i, Intent::FetchContent { .. } | Intent::Send(_))),
            "{path}: {out:?}"
        );
        assert_eq!(
            content_for(&fleet.sent(0), id).map(|c| c.0),
            Some(404),
            "{path}"
        );
    }
}

#[test]
fn save_load_answers_by_game_times_out_at_8s_and_late_data_is_dropped() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    poll(&mut h, 1000.0);
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 3,
            path: "saves/keen".into(),
        },
    );
    let out = poll(&mut h, 1000.0);
    assert_eq!(sends(&out), vec![ClientMsg::ArcadeSaveGet("keen".into())]);
    // Data arrives: answered 200 with the bytes.
    let out = h.state_mut().a.on_server_msg(&ServerMsg::ArcadeSaveData {
        game: "keen".into(),
        data: Some(vec![9, 8, 7]),
    });
    assert!(out.is_empty());
    assert_eq!(content_for(&fleet.sent(0), 3), Some((200, vec![9, 8, 7])));
    // A null save is "no save": 404.
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 4,
            path: "saves/keen".into(),
        },
    );
    poll(&mut h, 2000.0);
    h.state_mut().a.on_server_msg(&ServerMsg::ArcadeSaveData {
        game: "keen".into(),
        data: None,
    });
    assert_eq!(content_for(&fleet.sent(0), 4), Some((404, vec![])));
    // No reply at all: 404 after exactly 8 s, not before.
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 5,
            path: "saves/keen".into(),
        },
    );
    poll(&mut h, 10_000.0);
    assert_eq!(h.state().a.next_deadline_ms(), Some(18_000.0));
    poll(&mut h, 17_999.0);
    assert!(content_for(&fleet.sent(0), 5).is_none());
    poll(&mut h, 18_000.0);
    assert_eq!(content_for(&fleet.sent(0), 5), Some((404, vec![])));
    // The late reply finds nobody and is dropped (no second answer).
    let before = fleet.sent(0).len();
    h.state_mut().a.on_server_msg(&ServerMsg::ArcadeSaveData {
        game: "keen".into(),
        data: Some(vec![1]),
    });
    assert_eq!(fleet.sent(0).len(), before);
}

#[test]
fn a_newer_load_for_the_same_game_supersedes_the_older_one() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 1,
            path: "saves/keen".into(),
        },
    );
    poll(&mut h, 0.0);
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 2,
            path: "saves/keen".into(),
        },
    );
    let out = poll(&mut h, 10.0);
    assert_eq!(sends(&out), vec![ClientMsg::ArcadeSaveGet("keen".into())]);
    assert_eq!(
        content_for(&fleet.sent(0), 1),
        Some((404, vec![])),
        "the older one resolves to no save"
    );
    assert!(content_for(&fleet.sent(0), 2).is_none());
    h.state_mut().a.on_server_msg(&ServerMsg::ArcadeSaveData {
        game: "keen".into(),
        data: Some(vec![5]),
    });
    assert_eq!(content_for(&fleet.sent(0), 2), Some((200, vec![5])));
}

#[test]
fn the_closing_snapshot_is_uploaded_once_unless_empty_oversized_or_not_a_dos_game() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false), rom("nova")], "keen");
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id: 0,
            data_b64: b64(b"PK\x03\x04abc"),
        },
    );
    let out = poll(&mut h, 1.0);
    assert_eq!(
        sends(&out),
        vec![ClientMsg::ArcadeSavePut {
            game: "keen".into(),
            data: b"PK\x03\x04abc".to_vec()
        }]
    );
    // An unsolicited non-zero id is not ours.
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id: 99,
            data_b64: b64(b"PK"),
        },
    );
    assert!(sends(&poll(&mut h, 2.0)).is_empty());
    // Empty: nothing to send. Over 4 MiB: never sent (ARCADE-54), even though it decodes.
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id: 0,
            data_b64: String::new(),
        },
    );
    assert!(sends(&poll(&mut h, 3.0)).is_empty());
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id: 0,
            data_b64: b64(&vec![1u8; 4 * 1024 * 1024 + 1]),
        },
    );
    assert!(sends(&poll(&mut h, 4.0)).is_empty());
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id: 0,
            data_b64: b64(&vec![1u8; 4 * 1024 * 1024]),
        },
    );
    assert_eq!(
        sends(&poll(&mut h, 5.0)).len(),
        1,
        "exactly 4 MiB is stored"
    );
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id: 0,
            data_b64: "!!not base64!!".into(),
        },
    );
    assert!(sends(&poll(&mut h, 6.0)).is_empty());
}

#[test]
fn an_emulatorjs_game_never_saves_arcade_29() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![rom("nova")], "nova");
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id: 0,
            data_b64: b64(b"PK\x03\x04"),
        },
    );
    assert!(sends(&poll(&mut h, 1.0)).is_empty());
    // And it asks for no save: the request is refused with a 404 and no network message.
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 1,
            path: "saves/nova".into(),
        },
    );
    assert!(sends(&poll(&mut h, 2.0)).is_empty());
    assert_eq!(content_for(&fleet.sent(0), 1).map(|c| c.0), Some(404));
}

#[test]
fn persist_all_asks_running_dos_cabinets_for_a_snapshot_and_uploads_the_answer() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    h.state_mut().a.persist_all();
    let id = fleet
        .sent(0)
        .iter()
        .find_map(|m| match m {
            HostMsg::SaveSnapshotRequest { id } => Some(*id),
            _ => None,
        })
        .expect("a snapshot request");
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id,
            data_b64: b64(b"PK\x03\x04q"),
        },
    );
    assert_eq!(sends(&poll(&mut h, 1.0)).len(), 1);
    // The same answer twice is not ours any more.
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id,
            data_b64: b64(b"PK\x03\x04q"),
        },
    );
    assert!(sends(&poll(&mut h, 2.0)).is_empty());
}

#[test]
fn closed_ends_the_cabinet_restores_the_keyboard_and_kills_the_process() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    fleet.tell(
        0,
        HelperMsg::Status {
            text: "● running".into(),
        },
    );
    poll(&mut h, 1.0);
    assert_eq!(h.state().a.cabinet_status(), Some("● running"));
    fleet.tell(0, HelperMsg::Closed);
    let out = poll(&mut h, 2.0);
    // The keyboard is restored on Closed, not before.
    assert_eq!(kb(&out), [true]);
    assert!(!h.state().a.cabinet_open() && h.state().a.helper_count() == 0);
    assert!(fleet.link(0).lock().unwrap().killed, "reaped");
    // A single player game has no lobby to leave.
    assert!(sends(&out).is_empty());
}

#[test]
fn a_helper_that_fails_to_start_gets_a_notice_not_a_hung_keyboard() {
    let fleet = Fleet::default();
    *fleet.fail.lock().unwrap() = Some(WebhostUnavailable::Missing);
    let (mut h, out) = started(&fleet, vec![game("keen", false)], "keen");
    assert_eq!(fleet.count(), 0);
    assert!(
        kb(&out).is_empty(),
        "the notice keeps the keyboard until it is closed"
    );
    assert!(has(&h, "Could not start the game."));
    assert!(has(&h, "the web helper is not installed"));
    click_wide_close(&mut h);
    assert_eq!(kb(&take(&mut h)), [true]);
    assert!(!h.state().a.dialog_open());
}

#[test]
fn a_helper_that_reports_an_error_and_closes_before_running_is_explained() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    fleet.tell(
        0,
        HelperMsg::Error {
            message: "WebKitGTK is not installed".into(),
        },
    );
    fleet.tell(0, HelperMsg::Closed);
    let out = poll(&mut h, 1.0);
    assert!(kb(&out).is_empty(), "the notice now holds the keyboard");
    h.run();
    assert!(has(&h, "WebKitGTK is not installed"));
    click_wide_close(&mut h);
    assert_eq!(kb(&take(&mut h)), [true]);
}

// ---- abort on close, at every async checkpoint (ARCADE-46, 59a) ----------------------------------------------------

#[test]
fn closing_during_the_download_aborts_it_and_drops_the_late_answer() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 7,
            path: "games/keen.jsdos".into(),
        },
    );
    let (token, _) = fetch_token(&poll(&mut h, 1.0));
    let out = h.state_mut().a.close_all();
    assert!(out.contains(&Intent::AbortContent { id: token }));
    assert!(fleet.sent(0).contains(&HostMsg::Close));
    // The cabinet is closing: it no longer holds the keyboard and a new open is accepted (59a).
    assert!(!h.state().a.keyboard_blocked());
    // The download finishes anyway: nobody is told.
    let before = fleet.sent(0).len();
    h.state_mut()
        .a
        .on_content(token, ContentResult::ok(b"PK\x03\x04".to_vec()));
    assert_eq!(fleet.sent(0).len(), before);
    // And a request the dying helper still makes is not served.
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 8,
            path: "games/keen.jsdos".into(),
        },
    );
    assert!(
        poll(&mut h, 2.0)
            .iter()
            .all(|i| !matches!(i, Intent::FetchContent { .. }))
    );
}

#[test]
fn closing_during_a_save_load_forgets_it_and_the_reply_is_dropped() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 3,
            path: "saves/keen".into(),
        },
    );
    poll(&mut h, 1.0);
    h.state_mut().a.close_all();
    let before = fleet.sent(0).len();
    h.state_mut().a.on_server_msg(&ServerMsg::ArcadeSaveData {
        game: "keen".into(),
        data: Some(vec![1]),
    });
    assert_eq!(fleet.sent(0).len(), before, "no Content after Close");
    // And the 8 s timer of the forgotten load does not fire an answer either.
    poll(&mut h, 60_000.0);
    assert!(content_for(&fleet.sent(0), 3).is_none());
}

#[test]
fn closing_a_cabinet_that_never_connected_still_ends_cleanly() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    // Nothing the helper said yet: Close is sent, a Closed ends it.
    h.state_mut().a.close_all();
    fleet.tell(0, HelperMsg::Closed);
    poll(&mut h, 1.0);
    assert_eq!(h.state().a.helper_count(), 0);
    assert!(fleet.link(0).lock().unwrap().killed);
}

#[test]
fn a_helper_that_ignores_close_is_killed_after_the_grace_period() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    poll(&mut h, 1000.0);
    h.state_mut().a.close_all();
    h.state_mut().a.poll(1000.0);
    assert_eq!(
        h.state().a.next_deadline_ms(),
        Some(1000.0 + pa_arcade::CLOSE_GRACE_MS)
    );
    poll(&mut h, 1000.0 + pa_arcade::CLOSE_GRACE_MS - 1.0);
    assert_eq!(h.state().a.helper_count(), 1);
    poll(&mut h, 1000.0 + pa_arcade::CLOSE_GRACE_MS);
    assert_eq!(h.state().a.helper_count(), 0);
    assert!(fleet.link(0).lock().unwrap().killed);
}

#[test]
fn shutdown_kills_every_helper_at_once() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    h.state_mut()
        .a
        .open_iframe("https://example.org/", "Example");
    assert_eq!(h.state().a.helper_count(), 2);
    h.state_mut().a.shutdown();
    assert_eq!(h.state().a.helper_count(), 0);
    assert!(fleet.link(0).lock().unwrap().killed && fleet.link(1).lock().unwrap().killed);
}

#[test]
fn a_reopened_game_waits_for_the_previous_save_before_asking_for_it_arcade_59b() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    // Leave: Close is sent, the window is gone, the tail (persist) is still running.
    h.state_mut().a.close_all();
    h.state_mut().a.poll(10.0);
    assert!(!h.state().a.keyboard_blocked());
    // The player reopens the same game at once (a new open is accepted while the old one tails).
    let t = ticket_of(&h.state_mut().a.open(3, 4));
    h.state_mut().a.on_allowed(t, None);
    h.run();
    click(&mut h, "Title keen");
    assert_eq!(fleet.count(), 2);
    fleet.tell(
        1,
        HelperMsg::ContentRequest {
            id: 1,
            path: "saves/keen".into(),
        },
    );
    let out = poll(&mut h, 20.0);
    assert!(
        sends(&out).is_empty(),
        "the get is held while the old cabinet may still owe a put"
    );
    // The old cabinet delivers its closing snapshot and says Closed: put first, THEN the get.
    fleet.tell(
        0,
        HelperMsg::SaveSnapshot {
            id: 0,
            data_b64: b64(b"PK\x03\x04new"),
        },
    );
    fleet.tell(0, HelperMsg::Closed);
    let s = sends(&poll(&mut h, 30.0));
    assert_eq!(
        s,
        vec![
            ClientMsg::ArcadeSavePut {
                game: "keen".into(),
                data: b"PK\x03\x04new".to_vec()
            },
            ClientMsg::ArcadeSaveGet("keen".into()),
        ]
    );
}

#[test]
fn a_held_save_load_is_also_released_when_the_old_helper_is_killed_for_stalling() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    poll(&mut h, 0.0);
    h.state_mut().a.close_all();
    let t = ticket_of(&h.state_mut().a.open(3, 4));
    h.state_mut().a.on_allowed(t, None);
    h.run();
    click(&mut h, "Title keen");
    fleet.tell(
        1,
        HelperMsg::ContentRequest {
            id: 1,
            path: "saves/keen".into(),
        },
    );
    assert!(sends(&poll(&mut h, 100.0)).is_empty());
    let s = sends(&poll(&mut h, pa_arcade::CLOSE_GRACE_MS));
    assert_eq!(s, vec![ClientMsg::ArcadeSaveGet("keen".into())]);
}

#[test]
fn ipx_launch_goes_to_the_helper_before_open_and_closing_leaves_the_lobby() {
    let fleet = Fleet::default();
    let (mut h, _) = picker(&fleet, vec![game("doom", true)], None);
    take(&mut h);
    click(&mut h, &multiplayer_label(4));
    let out = take(&mut h);
    assert_eq!(
        sends(&out),
        vec![ClientMsg::ArcadeLobbyJoin {
            game: "doom".into(),
            cabinet: "3,4".into()
        }]
    );
    let launch = json!({"cabinet":"3,4","game":"doom","alias":"ar-0123456789ab","nodes":2,"mode":"dm","host":true,"iceServers":[]});
    let out = h
        .state_mut()
        .a
        .on_server_msg(&ServerMsg::ArcadeLaunch(launch.clone()));
    h.run();
    assert!(
        sends(&out).is_empty(),
        "closing the dialog for a launch sends no Leave"
    );
    assert_eq!(fleet.count(), 1);
    let sent = fleet.sent(0);
    assert_eq!(sent[0], HostMsg::Launch { launch });
    assert!(matches!(sent[1], HostMsg::Open { .. }));
    // The helper's Closed (user pressed Leave in its window) sends the Leave and frees the keyboard.
    fleet.tell(0, HelperMsg::Closed);
    let out = poll(&mut h, 1.0);
    assert_eq!(sends(&out), vec![ClientMsg::ArcadeLobbyLeave("3,4".into())]);
    assert_eq!(kb(&out), [true]);
}

#[test]
fn a_host_initiated_close_leaves_the_lobby_at_once_and_only_once() {
    let fleet = Fleet::default();
    let (mut h, _) = picker(&fleet, vec![game("doom", true)], None);
    take(&mut h);
    click(&mut h, &multiplayer_label(4));
    let launch = json!({"cabinet":"3,4","game":"doom","alias":"ar-x","nodes":2,"mode":"coop","host":false,"iceServers":[]});
    h.state_mut()
        .a
        .on_server_msg(&ServerMsg::ArcadeLaunch(launch));
    let out = h.state_mut().a.close_all();
    assert_eq!(sends(&out), vec![ClientMsg::ArcadeLobbyLeave("3,4".into())]);
    fleet.tell(0, HelperMsg::Closed);
    assert!(sends(&poll(&mut h, 1.0)).is_empty(), "already left");
}

#[test]
fn a_launch_for_another_cabinet_or_without_a_lobby_is_ignored() {
    let fleet = Fleet::default();
    let mut a = Arcade::with_launcher(fleet.launcher());
    let launch = json!({"cabinet":"3,4","game":"doom","alias":"ar-x","nodes":2,"mode":"dm","host":true,"iceServers":[]});
    assert!(
        a.on_server_msg(&ServerMsg::ArcadeLaunch(launch.clone()))
            .is_empty()
    );
    assert_eq!(fleet.count(), 0);
    let (mut h, _) = picker(&fleet, vec![game("doom", true)], None);
    take(&mut h);
    click(&mut h, &multiplayer_label(4));
    let other = json!({"cabinet":"9,9","game":"doom","alias":"ar-x","nodes":2,"mode":"dm","host":true,"iceServers":[]});
    h.state_mut()
        .a
        .on_server_msg(&ServerMsg::ArcadeLaunch(other));
    assert_eq!(fleet.count(), 0);
    assert!(h.state().a.dialog_open());
}

#[test]
fn a_failed_launch_gives_the_seat_back() {
    let fleet = Fleet::default();
    let (mut h, _) = picker(&fleet, vec![game("doom", true)], None);
    take(&mut h);
    click(&mut h, &multiplayer_label(4));
    *fleet.fail.lock().unwrap() = Some(WebhostUnavailable::NoWebKit);
    let launch = json!({"cabinet":"3,4","game":"doom","alias":"ar-x","nodes":2,"mode":"dm","host":true,"iceServers":[]});
    let out = h
        .state_mut()
        .a
        .on_server_msg(&ServerMsg::ArcadeLaunch(launch));
    assert_eq!(sends(&out), vec![ClientMsg::ArcadeLobbyLeave("3,4".into())]);
    h.run();
    assert!(has(&h, "WebKitGTK is not installed"));
}

#[test]
fn no_lobby_can_be_joined_while_a_match_cabinet_exists_so_leave_always_comes_first_arcade_56() {
    let fleet = Fleet::default();
    let (mut h, _) = picker(&fleet, vec![game("doom", true)], None);
    take(&mut h);
    click(&mut h, &multiplayer_label(4));
    let launch = json!({"cabinet":"3,4","game":"doom","alias":"ar-x","nodes":2,"mode":"dm","host":true,"iceServers":[]});
    h.state_mut()
        .a
        .on_server_msg(&ServerMsg::ArcadeLaunch(launch));
    // The player walks to another cabinet while the match runs: refused.
    assert!(h.state_mut().a.open(7, 8).is_empty());
    // The helper's Closed leaves the match; only after that can a new lobby be started.
    fleet.tell(0, HelperMsg::Closed);
    assert_eq!(
        sends(&poll(&mut h, 1.0)),
        vec![ClientMsg::ArcadeLobbyLeave("3,4".into())]
    );
    assert!(!h.state_mut().a.open(7, 8).is_empty());
}

#[test]
fn iframe_actions_open_https_only_and_fall_back_to_the_browser() {
    let fleet = Fleet::default();
    let mut a = Arcade::with_launcher(fleet.launcher());
    assert!(a.open_iframe("http://example.org/", "x").is_empty());
    assert!(a.open_iframe("javascript:alert(1)", "x").is_empty());
    assert_eq!(fleet.count(), 0);
    assert!(
        a.open_iframe("https://example.org/page", "Example")
            .is_empty()
    );
    assert_eq!(
        fleet.link(0).lock().unwrap().kind,
        Some(WebhostKind::Iframe)
    );
    assert_eq!(
        fleet.sent(0),
        vec![HostMsg::Open {
            kind: "iframe".into(),
            target: "https://example.org/page".into(),
            title: "Example".into()
        }]
    );
    // Opening another replaces the current one.
    a.open_iframe("https://example.org/two", "Two");
    assert_eq!(fleet.count(), 2);
    assert!(fleet.sent(0).contains(&HostMsg::Close));
    // An iframe window never blocks the world keyboard.
    assert!(!a.keyboard_blocked());
    // No helper: the system browser, still https only.
    *fleet.fail.lock().unwrap() = Some(WebhostUnavailable::Missing);
    assert_eq!(
        a.open_iframe("https://example.org/three", "T"),
        vec![Intent::OpenExternal("https://example.org/three".into())]
    );
    assert!(a.open_iframe("http://example.org/", "T").is_empty());
}

#[test]
fn action_ready_opens_the_arcade_or_an_iframe() {
    let fleet = Fleet::default();
    let mut a = Arcade::with_launcher(fleet.launcher());
    a.set_zone("z");
    let out = a.on_server_msg(&ServerMsg::ActionReady {
        kind: "arcade".into(),
        at: Tile { col: 5, row: 6 },
        url: None,
    });
    assert!(out.iter().any(|i| matches!(i, Intent::FetchCatalog { .. })));
    let out = a.on_server_msg(&ServerMsg::ActionReady {
        kind: "meetingManager".into(),
        at: Tile { col: 1, row: 1 },
        url: None,
    });
    assert!(out.is_empty());
    a.on_server_msg(&ServerMsg::ActionReady {
        kind: "iframe".into(),
        at: Tile { col: 1, row: 1 },
        url: Some("https://example.org/".into()),
    });
    assert_eq!(fleet.count(), 1);
    a.on_server_msg(&ServerMsg::ActionReady {
        kind: "iframe".into(),
        at: Tile { col: 1, row: 1 },
        url: Some("http://example.org/".into()),
    });
    assert_eq!(fleet.count(), 1);
}

#[test]
fn oversized_content_is_refused_with_413_instead_of_breaking_the_frame() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 1,
            path: "games/keen.jsdos".into(),
        },
    );
    let (token, _) = fetch_token(&poll(&mut h, 1.0));
    h.state_mut().a.on_content(
        token,
        ContentResult::ok(vec![0u8; pa_arcade::MAX_CONTENT_BYTES + 1]),
    );
    assert_eq!(content_for(&fleet.sent(0), 1), Some((413, vec![])));
}

#[test]
fn a_game_over_one_frame_goes_across_in_chunks_and_arrives_whole() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("duke", false)], "duke");
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 1,
            path: "games/duke.jsdos".into(),
        },
    );
    let (token, _) = fetch_token(&poll(&mut h, 1.0));
    // Over 11.9 MiB: the size the single-frame protocol could not carry (the shipped duke3d is 13 MB).
    let mut body: Vec<u8> = (0..13_000_000u32).map(|i| (i % 251) as u8).collect();
    body[0] = b'P';
    body[1] = b'K';
    h.state_mut()
        .a
        .on_content(token, ContentResult::ok(body.clone()));
    let sent = fleet.sent(0);
    let frames: Vec<bool> = sent
        .iter()
        .filter_map(|m| match m {
            HostMsg::Content { id: 1, more, .. } => Some(*more),
            _ => None,
        })
        .collect();
    assert!(
        frames.len() >= 3,
        "13 MB needs several frames, got {}",
        frames.len()
    );
    assert!(frames[..frames.len() - 1].iter().all(|m| *m) && !frames[frames.len() - 1]);
    assert_eq!(content_for(&sent, 1), Some((200, body)));
}

#[test]
fn an_empty_answer_is_one_frame_with_its_status() {
    let fleet = Fleet::default();
    let (mut h, _) = started(&fleet, vec![game("keen", false)], "keen");
    fleet.tell(
        0,
        HelperMsg::ContentRequest {
            id: 1,
            path: "games/keen.jsdos".into(),
        },
    );
    let (token, _) = fetch_token(&poll(&mut h, 1.0));
    h.state_mut()
        .a
        .on_content(token, ContentResult::status(404));
    assert_eq!(content_for(&fleet.sent(0), 1), Some((404, vec![])));
}

#[test]
fn the_waker_reaches_every_link_and_a_connecting_helper_sets_a_short_deadline() {
    let fleet = Fleet::default();
    let (mut h, _) = picker(&fleet, vec![game("keen", false)], None);
    take(&mut h);
    h.state_mut().a.set_waker(std::sync::Arc::new(|| {}));
    click(&mut h, "Title keen");
    take(&mut h);
    assert_eq!(fleet.count(), 1);
    assert!(
        fleet.link(0).lock().unwrap().waker.is_some(),
        "the link was given the waker"
    );
    // Connected: nothing to poll for.
    poll(&mut h, 1000.0);
    assert_eq!(h.state().a.next_deadline_ms(), None);
    // Not yet connected: the accept needs a poll soon, and only that.
    fleet.link(0).lock().unwrap().connecting = true;
    poll(&mut h, 1000.0);
    assert_eq!(
        h.state().a.next_deadline_ms(),
        Some(1000.0 + pa_arcade::CONNECT_POLL_MS)
    );
}

fn multiplayer_label(max: u32) -> String {
    format!("Multiplayer — up to {max} players")
}
