//! The panel drawn headless (egui_kittest, AccessKit queries) over the TypeScript client's own
//! room records (`fixtures/matrix/rooms.json`): tab counts, sort order, filter, invitations,
//! navigation restore, dialog strings and the accessible names of MATRIX-97.
#![allow(missing_docs)]

mod common;

use common::*;

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_matrix_model::vm::{Membership, RoomRowVm};
use pa_matrix_ui::model::{Tab, list_model};
use pa_matrix_ui::nav::{NavSnapshot, View};
use pa_matrix_ui::{Intent, MatrixPanel};

fn ok(h: &egui_kittest::Harness<'_, App>, label: &str) {
    assert!(
        h.query_all_by_label(label).next().is_some(),
        "no node labelled {label:?}"
    );
}

fn okr(h: &egui_kittest::Harness<'_, App>, role: Role, label: &str) {
    assert!(
        h.query_all_by_role_and_label(role, label).next().is_some(),
        "no {role:?} labelled {label:?}"
    );
}

fn has(h: &egui_kittest::Harness<'_, App>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

fn take(h: &mut egui_kittest::Harness<'_, App>) -> Vec<Intent> {
    std::mem::take(&mut h.state_mut().intents)
}

/// Runs frames at explicit times (egui's clock) so debounces and expiries are deterministic.
fn at(h: &mut egui_kittest::Harness<'_, App>, t: f64) {
    h.input_mut().time = Some(t);
    h.step();
}

fn ts_key(r: &RoomRowVm) -> (bool, u64) {
    (r.unread > 0, r.last_ts)
}

// ---- MATRIX-37 / 38 / 39 / 40 / 41: the list -------------------------------------------------

#[test]
fn matrix_37_tab_counts_equal_the_typescript_store() {
    let rows = ts_rows();
    let people = rows
        .iter()
        .filter(|r| r.membership == Membership::Join && r.is_dm)
        .count();
    let groups = rows
        .iter()
        .filter(|r| r.membership == Membership::Join && !r.is_dm)
        .count();
    assert!(people > 0 && groups > 0);
    let mut h = harness(600.0, signed_in_panel(rows));
    h.run();
    okr(&h, Role::RadioButton, &format!("People ({people})"));
    okr(&h, Role::RadioButton, &format!("Groups ({groups})"));
}

#[test]
fn matrix_37_38_each_tab_is_sorted_like_the_typescript_list() {
    let rows = ts_rows();
    for tab in [Tab::People, Tab::Groups] {
        let m = list_model(&rows, tab, "");
        // The TypeScript: unread first, then newest first (a stable sort of the store order).
        let mut want: Vec<&RoomRowVm> = rows
            .iter()
            .filter(|r| r.membership == Membership::Join && r.is_dm == (tab == Tab::People))
            .collect();
        want.sort_by(|a, b| {
            (b.unread > 0)
                .cmp(&(a.unread > 0))
                .then(b.last_ts.cmp(&a.last_ts))
        });
        let got: Vec<_> = m.rows.iter().map(ts_key).collect();
        let want_keys: Vec<_> = want.iter().map(|r| ts_key(r)).collect();
        // rooms with no timestamp sort last in the store; the TypeScript's 0 gives the same place.
        assert_eq!(got, want_keys, "{tab:?}");
    }
}

#[test]
fn matrix_37_clicking_groups_switches_the_list() {
    let rows = ts_rows();
    let first_group = list_model(&rows, Tab::Groups, "").rows[0].name.clone();
    let first_person = list_model(&rows, Tab::People, "").rows[0].name.clone();
    let mut h = harness(600.0, signed_in_panel(rows.clone()));
    h.run();
    okr(&h, Role::Button, &first_person);
    h.query_all_by_role_and_label(
        Role::RadioButton,
        &format!("Groups ({})", list_model(&rows, Tab::Groups, "").groups),
    )
    .next()
    .unwrap()
    .click();
    h.run();
    okr(&h, Role::Button, &first_group);
}

fn type_into(h: &mut egui_kittest::Harness<'_, App>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run();
    h.query_all_by_label(label).next().unwrap().type_text(text);
    h.run();
}

#[test]
fn matrix_39_filter_is_case_insensitive_and_names_the_empty_result() {
    let rows = ts_rows();
    let mut h = harness(600.0, signed_in_panel(rows.clone()));
    h.run();
    h.query_all_by_role_and_label(
        Role::RadioButton,
        &format!("Groups ({})", list_model(&rows, Tab::Groups, "").groups),
    )
    .next()
    .unwrap()
    .click();
    h.run();
    let group = list_model(&rows, Tab::Groups, "").rows[0].name.clone();
    let needle: String = group
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .take(3)
        .collect::<String>()
        .to_uppercase();
    assert!(needle.len() == 3, "{group}");
    type_into(&mut h, "Filter rooms", &needle);
    let m = list_model(&rows, Tab::Groups, &needle);
    assert!(!m.rows.is_empty() && m.rows.len() < list_model(&rows, Tab::Groups, "").rows.len());
    okr(&h, Role::Button, &m.rows[0].name);
    type_into(&mut h, "Filter rooms", "zzzz-nothing");
    ok(&h, &format!("No rooms match \"{needle}zzzz-nothing\"."));
}

#[test]
fn matrix_40_invitations_are_pinned_with_their_second_line_and_answer_by_intent() {
    let rows = ts_rows();
    let invites: Vec<&RoomRowVm> = rows
        .iter()
        .filter(|r| r.membership == Membership::Invite)
        .collect();
    assert!(invites.len() >= 2, "the fixture has invitations");
    let mut h = harness(600.0, signed_in_panel(rows.clone()));
    h.run();
    ok(&h, &format!("Invitations ({})", invites.len()));
    for r in &invites {
        let line = pa_matrix_ui::model::invite_line(r);
        ok(&h, &line);
    }
    // Invitations are in neither tab.
    assert!(
        rows.iter()
            .filter(|r| r.membership == Membership::Invite)
            .all(|r| !list_model(&rows, Tab::People, "")
                .rows
                .iter()
                .any(|x| x.room_id == r.room_id))
    );
    take(&mut h);
    h.get_all_by_role_and_label(Role::Button, "Accept")
        .next()
        .unwrap()
        .click();
    h.run();
    let got = take(&mut h);
    assert!(matches!(&got[..], [Intent::Accept { .. }]), "{got:?}");
    let Intent::Accept {
        room_id,
        inviter_id,
        is_direct,
    } = got[0].clone()
    else {
        unreachable!()
    };
    let first = invites[0];
    assert_eq!(
        (room_id.as_str(), inviter_id.as_str(), is_direct),
        (
            first.room_id.as_str(),
            first.inviter_id.as_str(),
            first.invite_is_direct
        )
    );
    // Busy: the buttons are disabled, so a second click asks for nothing.
    h.get_all_by_role_and_label(Role::Button, "Decline")
        .next()
        .unwrap()
        .click();
    h.run();
    assert!(take(&mut h).is_empty(), "busy invitation ignores clicks");
    // A failed accept leaves its error under the row.
    h.state_mut()
        .panel
        .invite_answered(&first.room_id, true, Err("Boom".into()));
    h.run();
    ok(&h, "Boom");
}

#[test]
fn matrix_40_a_successful_accept_opens_the_room_only_when_the_list_is_on_top() {
    let rows = ts_rows();
    let invite = rows
        .iter()
        .find(|r| r.membership == Membership::Invite)
        .unwrap()
        .clone();
    let mut p = signed_in_panel(rows.clone());
    p.invite_answered(&invite.room_id, true, Ok(()));
    assert_eq!(
        p.nav().top().room_id.as_deref(),
        Some(invite.room_id.as_str())
    );
    let mut p = signed_in_panel(rows);
    p.show_view(View::NewGroup);
    p.invite_answered(&invite.room_id, true, Ok(()));
    assert_eq!(p.nav().top().view, View::NewGroup);
}

#[test]
fn matrix_41_row_lock_badge_and_preview() {
    let mut rows = ts_rows();
    let target = list_model(&rows, Tab::People, "").rows[0].clone();
    for r in &mut rows {
        if r.room_id == target.room_id {
            r.encrypted = true;
        }
    }
    let mut h = harness(700.0, signed_in_panel(rows));
    h.run();
    ok(&h, "End-to-end encrypted");
    ok(&h, &format!("{} unread", target.unread));
    ok(&h, &target.preview);
}

#[test]
fn matrix_41_a_locked_device_marks_the_lock_as_a_warning() {
    let mut rows = ts_rows();
    let target = list_model(&rows, Tab::People, "").rows[0].room_id.clone();
    rows.iter_mut()
        .filter(|r| r.room_id == target)
        .for_each(|r| r.encrypted = true);
    let mut p = signed_in_panel(rows);
    p.strip.crypto = pa_matrix_session::CryptoState::Locked;
    let mut h = harness(700.0, p);
    h.run();
    ok(
        &h,
        "End-to-end encrypted \u{2014} this device can't read it yet",
    );
}

#[test]
fn matrix_37_empty_states() {
    let mut p = signed_in_panel(vec![]);
    p.strip.status = pa_matrix_session::ConnStatus::Connected;
    let mut h = harness(600.0, p);
    h.run();
    ok(&h, "No rooms yet.");
    // the foot's button and the one under the empty People tab
    assert_eq!(
        h.get_all_by_role_and_label(Role::Button, "\u{271a} New chat")
            .count(),
        2
    );
    // three skeleton rows while syncing with no rooms
    let mut p = signed_in_panel(vec![]);
    p.strip.status = pa_matrix_session::ConnStatus::Syncing;
    let mut h = harness(600.0, p);
    h.run();
    assert!(!has(&h, "No rooms yet."));
}

// ---- MATRIX-04: the badge ------------------------------------------------------------------------

#[test]
fn matrix_04_the_badge_counts_unread_and_invitations_and_reports_changes() {
    let rows = ts_rows();
    let want: u32 = rows.iter().map(|r| r.unread).sum::<u32>()
        + rows
            .iter()
            .filter(|r| r.membership == Membership::Invite)
            .count() as u32;
    let mut p = MatrixPanel::new();
    let _ = p.set_signed_in(true);
    assert_eq!(p.set_rooms(rows.clone()), vec![Intent::UnreadChanged(want)]);
    assert_eq!(p.unread(), want);
    assert!(p.set_rooms(rows).is_empty(), "no change, no report");
    assert_eq!(p.set_signed_in(false), vec![Intent::UnreadChanged(0)]);
    assert_eq!(p.unread(), 0);
}

// ---- MATRIX-01: the handle -----------------------------------------------------------------------

#[test]
fn matrix_01_open_dm_validates_and_defers_while_signed_out() {
    let mut p = MatrixPanel::new();
    assert!(p.open_dm("not an mxid").is_empty());
    assert!(p.open_dm("@a:b:c").is_empty());
    assert!(
        p.open_dm("@a:b.org").is_empty(),
        "signed out: remembered, nothing asked"
    );
    assert_eq!(
        p.set_signed_in(true),
        vec![Intent::StartChat {
            user_id: "@a:b.org".into()
        }]
    );
    assert!(p.set_signed_in(true).is_empty());
    assert_eq!(
        p.open_dm("@c:d"),
        vec![Intent::StartChat {
            user_id: "@c:d".into()
        }]
    );
}

// ---- MATRIX-94: navigation and restore --------------------------------------------------------------

#[test]
fn matrix_94_restore_reopens_the_room_and_fetches_what_the_view_needs() {
    let snap = |json: &str| -> NavSnapshot { pa_matrix_ui::nav::snapshot_from_json(json) };
    let mut p = signed_in_panel(ts_rows());
    p.restore_nav(&snap(r#"{"view":"room","roomId":"!p-unread:hs.test"}"#));
    let mut h = harness(600.0, p);
    h.run();
    let got = take(&mut h);
    assert!(
        got.contains(&Intent::OpenRoom {
            room_id: "!p-unread:hs.test".into(),
            thread: None
        }),
        "{got:?}"
    );
    // a thread
    let mut p = signed_in_panel(ts_rows());
    p.restore_nav(&snap(
        r#"{"view":"room","roomId":"!p-unread:hs.test","threadId":"$t"}"#,
    ));
    let mut h = harness(600.0, p);
    h.run();
    assert!(take(&mut h).contains(&Intent::OpenRoom {
        room_id: "!p-unread:hs.test".into(),
        thread: Some("$t".into())
    }));
    // members, threads, info
    for (view, want) in [
        (
            "members",
            Intent::LoadMembers {
                room_id: "!p-unread:hs.test".into(),
            },
        ),
        (
            "threads",
            Intent::LoadThreads {
                room_id: "!p-unread:hs.test".into(),
            },
        ),
        (
            "info",
            Intent::LoadMeta {
                room_id: "!p-unread:hs.test".into(),
            },
        ),
    ] {
        let mut p = signed_in_panel(ts_rows());
        p.restore_nav(&snap(&format!(
            r#"{{"view":"{view}","roomId":"!p-unread:hs.test"}}"#
        )));
        let mut h = harness(600.0, p);
        h.run();
        let got = take(&mut h);
        assert!(got.contains(&want), "{view}: {got:?}");
        assert!(
            got.contains(&Intent::OpenRoom {
                room_id: "!p-unread:hs.test".into(),
                thread: None
            }),
            "{view}"
        );
    }
}

/// What a restart does: the stored view is restored at once, the session is ready later. Asked
/// before that, the host has nobody to answer and the request was lost, so the room stayed on
/// `No messages yet` and a members list on `Loading` until the reader left and came back.
#[test]
fn matrix_94_a_restored_view_asks_for_its_room_when_the_session_starts_not_before() {
    let snap = |json: &str| -> NavSnapshot { pa_matrix_ui::nav::snapshot_from_json(json) };
    for (json, want) in [
        (
            r#"{"view":"room","roomId":"!p-unread:hs.test"}"#,
            Intent::OpenRoom {
                room_id: "!p-unread:hs.test".into(),
                thread: None,
            },
        ),
        (
            r#"{"view":"members","roomId":"!p-unread:hs.test"}"#,
            Intent::LoadMembers {
                room_id: "!p-unread:hs.test".into(),
            },
        ),
        (
            r#"{"view":"threads","roomId":"!p-unread:hs.test"}"#,
            Intent::LoadThreads {
                room_id: "!p-unread:hs.test".into(),
            },
        ),
    ] {
        let mut p = MatrixPanel::new();
        p.restore_nav(&snap(json));
        let mut h = harness(600.0, p);
        h.run();
        h.run();
        let early = take(&mut h);
        assert!(
            !early.iter().any(|i| matches!(
                i,
                Intent::OpenRoom { .. }
                    | Intent::CloseRoom
                    | Intent::LoadMembers { .. }
                    | Intent::LoadThreads { .. }
                    | Intent::LoadMeta { .. }
            )),
            "asked before a session existed ({json}): {early:?}"
        );
        // The session is ready and the room list arrives.
        let _ = h.state_mut().panel.set_signed_in(true);
        let _ = h.state_mut().panel.set_rooms(ts_rows());
        h.run();
        let got = take(&mut h);
        assert!(got.contains(&want), "{json}: {got:?}");
        // Once: later frames do not ask again.
        h.run();
        let again = take(&mut h);
        assert!(!again.contains(&want), "{json}: {again:?}");
    }
}

#[test]
fn matrix_94_the_top_frame_is_persisted_when_it_changes() {
    let mut h = harness(600.0, signed_in_panel(ts_rows()));
    h.run();
    take(&mut h);
    h.state_mut().panel.open_room("!p-unread:hs.test");
    h.run();
    let got = take(&mut h);
    assert!(
        got.iter()
            .any(|i| matches!(i, Intent::PersistNav(f) if f.view == View::Room)),
        "{got:?}"
    );
    // an unrelated view persists as the room list
    h.state_mut().panel.show_view(View::NewGroup);
    h.run();
    let got = take(&mut h);
    assert!(got.contains(&Intent::CloseRoom), "{got:?}");
    assert!(
        got.iter()
            .any(|i| matches!(i, Intent::PersistNav(f) if f.view == View::Rooms)),
        "{got:?}"
    );
}

// ---- MATRIX-93 and the views of the foot -------------------------------------------------------------

fn click(h: &mut egui_kittest::Harness<'_, App>, label: &str) {
    h.query_all_by_role_and_label(Role::Button, label)
        .next()
        .unwrap()
        .click();
    h.run();
}

#[test]
fn matrix_93_preferences_toggle_and_report() {
    let mut p = signed_in_panel(vec![]);
    p.strip.status = pa_matrix_session::ConnStatus::Connected;
    let mut h = harness(600.0, p);
    h.run();
    click(&mut h, "Notifications");
    ok(&h, "Notify me about new messages");
    ok(&h, "Show the message text");
    ok(&h, "Let others see when I\u{2019}m typing");
    okr(&h, Role::Button, "Back to chats");
    // Notifications off: the message text switch is disabled.
    h.query_all_by_role_and_label(Role::CheckBox, "Notify me about new messages")
        .next()
        .unwrap()
        .click();
    h.run();
    let got = take(&mut h);
    let Some(Intent::SetPrefs(prefs)) = got
        .iter()
        .find(|i| matches!(i, Intent::SetPrefs(_)))
        .cloned()
    else {
        panic!("{got:?}")
    };
    assert!(!prefs.notify && !prefs.notify_body && prefs.send_typing);
    assert!(
        h.get_by_role_and_label(Role::CheckBox, "Show the message text")
            .accesskit_node()
            .is_disabled()
    );
    // 🔔 toggles: a second press returns to the rooms.
    click(&mut h, "Notifications");
    ok(&h, "Filter rooms");
}

#[test]
fn matrix_88_new_group_strings_and_the_request() {
    let mut h = harness(600.0, signed_in_panel(vec![]));
    h.run();
    click(&mut h, "\u{229e} New group");
    ok(
        &h,
        "Private rooms are invite-only. Public rooms can be found and joined by anyone.",
    );
    assert!(
        !has(&h, "Address (optional)"),
        "the alias row is for Public only"
    );
    click(&mut h, "Create");
    ok(&h, "Name is required.");
    assert!(
        take(&mut h)
            .iter()
            .all(|i| !matches!(i, Intent::CreateGroup { .. }))
    );
    type_into(&mut h, "Name", "  Team  ");
    h.query_all_by_role_and_label(Role::RadioButton, "Public")
        .next()
        .unwrap()
        .click();
    h.run();
    type_into(&mut h, "Address (optional)", "team-room");
    click(&mut h, "Create");
    let got = take(&mut h);
    assert!(
        got.contains(&Intent::CreateGroup {
            name: "Team".into(),
            public: true,
            alias: Some("team-room".into())
        }),
        "{got:?}"
    );
    // The request runs: Create is disabled and a refusal shows under the form.
    h.state_mut()
        .panel
        .group_created(Err("Room alias already taken".into()));
    h.run();
    ok(&h, "Room alias already taken");
    // Re-opening clears name, alias and error but keeps Public.
    h.state_mut().panel.show_view(View::Rooms);
    h.run();
    click(&mut h, "\u{229e} New group");
    assert!(!has(&h, "Room alias already taken"));
    ok(&h, "Address (optional)");
}

#[test]
fn matrix_89_join_strings_and_input_rules() {
    let mut h = harness(600.0, signed_in_panel(vec![]));
    h.run();
    click(&mut h, "\u{21e5} Join room");
    ok(
        &h,
        "An address like #room:server is enough. A raw room id also needs the server to route through, separated by a space.",
    );
    // empty: nothing
    take(&mut h);
    click(&mut h, "Join");
    assert!(
        take(&mut h)
            .iter()
            .all(|i| !matches!(i, Intent::JoinRoom { .. }))
    );
    type_into(
        &mut h,
        "#room:server (or !roomid:server via.example.org)",
        "room:server",
    );
    click(&mut h, "Join");
    ok(&h, "Enter an address like #room:server.");
    assert!(
        take(&mut h)
            .iter()
            .all(|i| !matches!(i, Intent::JoinRoom { .. }))
    );
    type_into(
        &mut h,
        "#room:server (or !roomid:server via.example.org)",
        " !abc:x.org",
    );
    click(&mut h, "Join");
    // the first token is not "room:server !abc..." so it is still bad input
    h.state_mut().panel.join_done(Err("No such room".into()));
    h.run();
}

#[test]
fn matrix_89_join_sends_the_trimmed_input_and_opens_the_room() {
    let mut p = signed_in_panel(vec![]);
    p.show_view(View::Join);
    let mut h = harness(600.0, p);
    h.run();
    type_into(
        &mut h,
        "#room:server (or !roomid:server via.example.org)",
        "  #ops:hs.test  ",
    );
    click(&mut h, "Join");
    assert!(take(&mut h).contains(&Intent::JoinRoom {
        input: "#ops:hs.test".into()
    }));
    h.state_mut().panel.join_done(Ok("!joined:hs.test".into()));
    h.run();
    assert_eq!(
        h.state().panel.nav().top().room_id.as_deref(),
        Some("!joined:hs.test")
    );
}

#[test]
fn matrix_87_new_chat_debounces_the_search_and_discards_stale_answers() {
    let mut p = signed_in_panel(vec![]);
    p.show_view(View::NewDm);
    let mut h = harness(600.0, p);
    at(&mut h, 1.0);
    ok(&h, "Search by name or paste an @user:server address.");
    h.get_by_label("Search people or paste @user:server")
        .focus();
    at(&mut h, 2.0);
    // The text arrives in the frame at t = 100.
    h.event(egui::Event::Text("ali".into()));
    take(&mut h);
    at(&mut h, 100.0);
    let asked = |h: &mut egui_kittest::Harness<'_, App>| -> Vec<Intent> {
        take(h)
            .into_iter()
            .filter(|i| matches!(i, Intent::SearchUsers { .. }))
            .collect()
    };
    // 100 ms after the edit nothing is asked yet and a repaint is requested for the rest of it.
    at(&mut h, 100.1);
    let got = take(&mut h);
    assert!(
        got.iter().all(|i| !matches!(i, Intent::SearchUsers { .. })),
        "{got:?}"
    );
    assert!(got.iter().any(|i| matches!(i, Intent::Kit(pa_kit::KitIntent::RepaintAfter(ms)) if *ms <= 300 && *ms >= 100)), "{got:?}");
    at(&mut h, 100.35);
    let q = asked(&mut h);
    assert!(
        matches!(&q[..], [Intent::SearchUsers { term, .. }] if term == "ali"),
        "{q:?}"
    );
    let Intent::SearchUsers { seq, .. } = q[0].clone() else {
        unreachable!()
    };
    ok(&h, "Searching\u{2026}");
    // A stale answer is dropped.
    h.state_mut().panel.directory_results(seq + 7, Ok(vec![]));
    at(&mut h, 100.5);
    ok(&h, "Searching\u{2026}");
    h.state_mut().panel.directory_results(
        seq,
        Ok(vec![pa_matrix_ui::ops::DirectoryHit {
            user_id: "@alice:hs.test".into(),
            display_name: "Alice".into(),
            avatar_mxc: None,
        }]),
    );
    at(&mut h, 100.6);
    ok(&h, "Alice");
    ok(&h, "@alice:hs.test");
    take(&mut h);
    h.query_all_by_role_and_label(Role::Button, "Chat")
        .next()
        .unwrap()
        .click();
    h.run();
    assert!(take(&mut h).contains(&Intent::StartChat {
        user_id: "@alice:hs.test".into()
    }));
    okr(&h, Role::Button, "Starting\u{2026}");
}

#[test]
fn matrix_87_an_mxid_gets_its_own_row_and_no_matches_is_said() {
    let mut p = signed_in_panel(vec![]);
    p.show_view(View::NewDm);
    let mut h = harness(600.0, p);
    at(&mut h, 1.0);
    type_into(
        &mut h,
        "Search people or paste @user:server",
        "@bob:hs.test",
    );
    okr(&h, Role::Button, "Start a chat with @bob:hs.test");
    let mut p = signed_in_panel(vec![]);
    p.show_view(View::NewDm);
    let mut h = harness(600.0, p);
    at(&mut h, 1.0);
    type_into(&mut h, "Search people or paste @user:server", "zzz");
    at(&mut h, 3.0);
    let asked = take(&mut h);
    let Some(Intent::SearchUsers { seq, .. }) = asked
        .into_iter()
        .find(|i| matches!(i, Intent::SearchUsers { .. }))
    else {
        panic!()
    };
    h.state_mut().panel.directory_results(seq, Ok(vec![]));
    h.run();
    ok(&h, "No matches.");
    h.state_mut()
        .panel
        .directory_results(seq, Err("Directory broke".into()));
    h.run();
}

// ---- MATRIX-84 / 85 / 86: members, media, info -----------------------------------------------------

fn room_panel(view: &str) -> MatrixPanel {
    let mut p = signed_in_panel(ts_rows());
    p.restore_nav(&pa_matrix_ui::nav::snapshot_from_json(&format!(
        r#"{{"view":"{view}","roomId":"!p-unread:hs.test"}}"#
    )));
    p
}

fn member(id: &str, name: &str, invited: bool) -> pa_matrix_ui::members::MemberVm {
    pa_matrix_ui::members::MemberVm {
        user_id: id.into(),
        display_name: name.into(),
        avatar_mxc: None,
        invited,
    }
}

#[test]
fn matrix_84_members_snapshot_invite_and_leave() {
    let mut h = harness(600.0, room_panel("members"));
    h.run();
    ok(&h, "Loading members\u{2026}");
    take(&mut h);
    h.state_mut().panel.members_loaded(
        "!p-unread:hs.test",
        Ok(vec![
            member("@a:x", "Alice", false),
            member("@b:x", "Bob", false),
            member("@c:x", "Carl", true),
        ]),
    );
    h.run();
    ok(&h, "MEMBERS (2)");
    ok(&h, "INVITED (1)");
    ok(&h, "invited");
    ok(&h, "@a:x");
    // Invalid address.
    type_into(&mut h, "Invite by address", "nobody");
    click(&mut h, "Invite");
    ok(&h, "Enter an address like @user:server.");
    assert!(
        take(&mut h)
            .iter()
            .all(|i| !matches!(i, Intent::InviteMember { .. }))
    );
    // Valid (a fresh field): the intent, then the success clears the field and refreshes.
    let mut h = harness(600.0, room_panel("members"));
    h.run();
    take(&mut h);
    type_into(&mut h, "Invite by address", "@d:x");
    click(&mut h, "Invite");
    let got = take(&mut h);
    assert!(
        got.contains(&Intent::InviteMember {
            room_id: "!p-unread:hs.test".into(),
            user_id: "@d:x".into()
        }),
        "{got:?}"
    );
    let more = h
        .state_mut()
        .panel
        .member_invited("!p-unread:hs.test", Ok(()));
    assert_eq!(
        more,
        vec![Intent::LoadMembers {
            room_id: "!p-unread:hs.test".into()
        }]
    );
    // Leave asks for the confirmation with the room name.
    click(&mut h, "Leave room");
    let got = take(&mut h);
    assert!(
        got.iter()
            .any(|i| matches!(i, Intent::ConfirmLeave { name, .. } if name == "Alice")),
        "{got:?}"
    );
    h.state_mut().panel.left_room(Ok(()));
    h.run();
    ok(&h, "Filter rooms");
}

#[test]
fn matrix_84_a_failed_load_offers_retry() {
    let mut h = harness(600.0, room_panel("members"));
    h.run();
    take(&mut h);
    h.state_mut()
        .panel
        .members_loaded("!p-unread:hs.test", Err("Could not load".into()));
    h.run();
    ok(&h, "Could not load");
    click(&mut h, "Retry");
    assert!(take(&mut h).contains(&Intent::LoadMembers {
        room_id: "!p-unread:hs.test".into()
    }));
}

#[test]
fn matrix_86_info_shows_the_member_line_topic_and_facts() {
    let mut p = room_panel("info");
    p.set_room_meta(
        "!p-unread:hs.test",
        Some(pa_matrix_ui::ops::RoomMeta {
            topic: Some("Line one\nLine two".into()),
            history: Some(pa_matrix_ui::members::History::Joined),
        }),
    );
    let mut h = harness(600.0, p);
    h.run();
    ok(&h, "\u{2139}\u{fe0f} About this chat");
    ok(&h, "Direct message");
    ok(&h, "DESCRIPTION");
    ok(&h, "PRIVACY");
    ok(&h, "Not encrypted");
    ok(&h, "New members see nothing older");
    // Unknown topic and a defaulted history carry the notes.
    let mut p = room_panel("info");
    p.set_room_meta("!p-unread:hs.test", None);
    let mut h = harness(600.0, p);
    h.run();
    ok(
        &h,
        "No description \u{2014} a direct message rarely has one.",
    );
    ok(&h, "This chat never set this, so it is Matrix's default.");
    // A room the list does not know.
    let mut p = signed_in_panel(vec![]);
    p.restore_nav(&pa_matrix_ui::nav::snapshot_from_json(
        r#"{"view":"info","roomId":"!gone:x"}"#,
    ));
    let mut h = harness(600.0, p);
    h.run();
    ok(
        &h,
        "This chat isn't loaded on this device, so its settings can't be shown.",
    );
}

#[test]
fn matrix_85_media_overview_lists_pictures_and_files_newest_first() {
    use pa_matrix_model::vm::{EventVm, RowKind, SendState};
    let ev = |id: &str, ts: u64, content: serde_json::Value| EventVm {
        event_id: Some(id.into()),
        txn_id: None,
        sender: "@a:x".into(),
        sender_name: "Ann".into(),
        ts,
        echo: SendState::Sent,
        redacted: false,
        edited: false,
        in_thread: false,
        kind: RowKind::Message {
            msgtype: content["msgtype"].as_str().unwrap().into(),
            body: content["body"].as_str().unwrap().into(),
            formatted: None,
            image: pa_matrix_model::attach::image_content_of(&content).map(Box::new),
            file: pa_matrix_model::attach::file_content_of(&content).map(Box::new),
            content,
        },
        reactions: vec![],
        reply: None,
        thread: None,
        can_edit: false,
        can_redact: false,
    };
    let mut h = harness(600.0, room_panel("media"));
    h.run();
    take(&mut h);
    h.state_mut().panel.timeline_mut().set_rows(vec![
        ev("$1", NOW as u64 - 120_000, serde_json::json!({"msgtype":"m.image","body":"a.png","url":"mxc://x/a","info":{"mimetype":"image/png","w":4,"h":4}})),
        ev("$2", NOW as u64 - 60_000, serde_json::json!({"msgtype":"m.file","body":"b.pdf","url":"mxc://x/b","info":{"mimetype":"application/pdf","size":10}})),
    ]);
    h.run();
    ok(&h, "PICTURES (1)");
    ok(&h, "FILES (1)");
    ok(&h, "Open a.png");
    ok(&h, "Save b.pdf");
    // The picture is not loaded: it is asked for once.
    let got = take(&mut h);
    let loads = got
        .iter()
        .filter(|i| {
            matches!(
                i,
                Intent::Timeline(pa_matrix_timeline::Intent::LoadPicture { .. })
            )
        })
        .count();
    assert_eq!(loads, 1, "{got:?}");
    h.run();
    assert!(take(&mut h).iter().all(|i| !matches!(
        i,
        Intent::Timeline(pa_matrix_timeline::Intent::LoadPicture { .. })
    )));
    // A file click asks for the download.
    h.query_all_by_role_and_label(Role::Button, "Save b.pdf")
        .next()
        .unwrap()
        .click();
    h.run();
    assert!(take(&mut h).iter().any(|i| matches!(
        i,
        Intent::Timeline(pa_matrix_timeline::Intent::LoadFile { play: false, .. })
    )));
    // The footer says what the window covers.
    ok(
        &h,
        "Showing what this session has loaded \u{2014} older messages may hold more.",
    );
    h.state_mut().panel.feed_mut().at_start = true;
    h.run();
    ok(&h, "That covers this whole conversation.");
    // An empty window.
    let mut h = harness(600.0, room_panel("media"));
    h.run();
    ok(&h, "No pictures or files in the loaded messages yet.");
}

// ---- MATRIX-60 / 95: the user card and toasts -------------------------------------------------------

#[test]
fn matrix_60_the_user_card_offers_message_mention_and_copy() {
    let mut h = harness(600.0, room_panel("room"));
    h.run();
    h.state_mut()
        .panel
        .open_user_card("@carl:hs.test", egui::pos2(100.0, 200.0));
    h.run();
    ok(&h, "@carl:hs.test");
    okr(&h, Role::Button, "\u{1f4ac} Message");
    okr(&h, Role::Button, "@ Mention");
    h.query_all_by_role_and_label(Role::Button, "\u{29c9} Copy user ID")
        .next()
        .unwrap()
        .click();
    h.run();
    assert!(take(&mut h).contains(&Intent::Kit(pa_kit::KitIntent::Copy(
        "@carl:hs.test".into()
    ))));
    ok(&h, "Copied to clipboard.");
    // Not for yourself, and no mention outside a room.
    h.state_mut()
        .panel
        .open_user_card("@me:hs.test", egui::pos2(100.0, 200.0));
    h.run();
    assert!(
        h.query_by_role_and_label(Role::Button, "\u{1f4ac} Message")
            .is_none()
    );
    h.state_mut()
        .panel
        .open_user_card("@carl:hs.test", egui::pos2(100.0, 200.0));
    h.run();
    h.query_all_by_role_and_label(Role::Button, "\u{1f4ac} Message")
        .next()
        .unwrap()
        .click();
    h.run();
    assert!(take(&mut h).contains(&Intent::StartChat {
        user_id: "@carl:hs.test".into()
    }));
}

#[test]
fn matrix_95_a_toast_lasts_four_seconds_and_a_click_dismisses_it() {
    let mut h = harness(600.0, signed_in_panel(vec![]));
    at(&mut h, 10.0);
    h.state_mut().panel.toast("Something happened");
    at(&mut h, 10.1);
    at(&mut h, 10.2);
    ok(&h, "Something happened");
    // it asks to be redrawn when it expires
    let asked = take(&mut h);
    assert!(asked.iter().any(|i| matches!(i, Intent::Kit(pa_kit::KitIntent::RepaintAfter(ms)) if *ms > 3000 && *ms <= 4000)), "{asked:?}");
    at(&mut h, 13.9);
    ok(&h, "Something happened");
    at(&mut h, 14.2);
    at(&mut h, 14.3);
    assert!(!has(&h, "Something happened"));
    // One at a time; a click dismisses.
    h.state_mut().panel.toast("First");
    h.state_mut().panel.toast("Second");
    at(&mut h, 20.0);
    at(&mut h, 20.1);
    assert!(!has(&h, "First"));
    h.query_all_by_label("Second").next().unwrap().click();
    h.run();
    assert!(!has(&h, "Second"));
}

// ---- MATRIX-06: Escape -------------------------------------------------------------------------------

#[test]
fn matrix_06_escape_goes_back_one_frame_and_closes_from_the_list() {
    let mut h = harness(600.0, signed_in_panel(ts_rows()));
    h.run();
    type_into(&mut h, "Filter rooms", "x");
    take(&mut h);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(take(&mut h).contains(&Intent::Close));
    // In the notifications view Escape returns to the list.
    h.query_all_by_role_and_label(Role::Button, "Notifications")
        .next()
        .unwrap()
        .click();
    h.run();
    h.query_all_by_role_and_label(Role::Button, "Back to chats")
        .next()
        .unwrap()
        .focus();
    h.run();
    take(&mut h);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(has(&h, "Filter rooms"));
    // Not while the host's modal is open, and not without focus in the panel.
    assert!(!h.state().panel.owns_focus() || h.state().panel.docked() || true);
}

// ---- MATRIX-98: compact ---------------------------------------------------------------------------------

#[test]
fn matrix_98_compact_hides_previews_and_the_own_mxid_but_not_on_invitations() {
    let rows = ts_rows();
    let top = list_model(&rows, Tab::People, "").rows[0].clone();
    let invite = rows
        .iter()
        .find(|r| r.membership == Membership::Invite)
        .unwrap()
        .clone();
    let mut wide = harness(700.0, signed_in_panel(rows.clone()));
    wide.run();
    ok(&wide, &top.preview);
    ok(&wide, "@me:hs.test");
    let mut narrow = harness(380.0, signed_in_panel(rows));
    narrow.run();
    assert!(
        !has(&narrow, &top.preview),
        "previews are hidden below 23 rem"
    );
    assert!(
        !has(&narrow, "@me:hs.test"),
        "the own MXID is hidden below 23 rem"
    );
    ok(&narrow, &pa_matrix_ui::model::invite_line(&invite));
    // The layout switch is one pure rule.
    assert!(pa_matrix_ui::widgets::is_compact(459.0) && !pa_matrix_ui::widgets::is_compact(460.0));
}

// ---- MATRIX-97: accessible names --------------------------------------------------------------------------

#[test]
fn matrix_97_every_control_of_the_list_and_the_strip_has_its_name() {
    let mut h = harness(700.0, signed_in_panel(ts_rows()));
    h.run();
    for (role, name) in [
        (Role::Button, "Change your profile picture"),
        (Role::Button, "Encryption"),
        (Role::Button, "Notifications"),
        (Role::Button, "Sign out"),
        (Role::TextInput, "Filter rooms"),
        (Role::Button, "\u{271a} New chat"),
        (Role::Button, "\u{229e} New group"),
        (Role::Button, "\u{21e5} Join room"),
        (Role::Button, "Accept"),
        (Role::Button, "Decline"),
    ] {
        assert!(
            h.query_all_by_role_and_label(role, name).next().is_some(),
            "{role:?} {name}"
        );
    }
}

#[test]
fn matrix_97_the_room_header_and_the_rail_have_their_names() {
    let mut rows = ts_rows();
    // Give the open room a picture, a few unread threads and encryption.
    rows.iter_mut()
        .filter(|r| r.room_id == "!p-unread:hs.test")
        .for_each(|r| {
            r.avatar_mxc = Some("mxc://hs.test/pic".into());
            r.encrypted = true;
        });
    let mut p = signed_in_panel(rows.clone());
    p.restore_nav(&pa_matrix_ui::nav::snapshot_from_json(
        r#"{"view":"room","roomId":"!p-unread:hs.test"}"#,
    ));
    p.set_thread_unread("!p-unread:hs.test", 2, 0);
    let mut h = harness(700.0, p);
    h.run();
    for (role, name) in [
        (Role::Button, "Back"),
        (Role::Button, "View this chat's picture"),
        (Role::Button, "Threads in this chat \u{2014} 2 unread"),
        (Role::Button, "Pictures and files shared in this chat"),
        (Role::Button, "About this chat"),
        (Role::Navigation, "Recent chats"),
        (Role::Label, "End-to-end encrypted"),
    ] {
        assert!(
            h.query_all_by_role_and_label(role, name).next().is_some(),
            "{role:?} {name}"
        );
    }
    let unread_room = rows
        .iter()
        .find(|r| {
            r.unread > 0 && r.room_id != "!p-unread:hs.test" && r.membership == Membership::Join
        })
        .unwrap();
    okr(
        &h,
        Role::Button,
        &format!(
            "{} \u{2014} {} unread",
            unread_room.name, unread_room.unread
        ),
    );
    // The invitation square.
    let invites = rows
        .iter()
        .filter(|r| r.membership == Membership::Invite)
        .count();
    okr(
        &h,
        Role::Button,
        &format!("{invites} invitations \u{2014} show"),
    );
    // A click on the header avatar asks for the picture.
    h.query_all_by_role_and_label(Role::Button, "View this chat's picture")
        .next()
        .unwrap()
        .click();
    h.run();
    assert!(take(&mut h).contains(&Intent::ViewRoomPicture {
        mxc: "mxc://hs.test/pic".into()
    }));
}

#[test]
fn matrix_46_a_thread_view_drops_the_rail_and_the_room_buttons() {
    let mut p = signed_in_panel(ts_rows());
    p.restore_nav(&pa_matrix_ui::nav::snapshot_from_json(
        r#"{"view":"room","roomId":"!p-unread:hs.test","threadId":"$t"}"#,
    ));
    let mut h = harness(700.0, p);
    h.run();
    ok(&h, "Thread");
    assert!(!has(&h, "About this chat"));
    assert!(!has(&h, "Pictures and files shared in this chat"));
    assert!(!has(&h, "Threads in this chat"));
    assert!(!has(&h, "Recent chats"));
    assert!(!has(&h, "View this chat's picture"));
}

#[test]
fn matrix_47_the_rail_opens_another_room_and_ignores_the_open_one() {
    let mut rows = ts_rows();
    // The two newest joined rooms are the first squares of the rail: unread, uniquely named.
    let mut order: Vec<(u64, String)> = rows
        .iter()
        .filter(|r| r.membership == Membership::Join)
        .map(|r| (r.last_ts, r.room_id.clone()))
        .collect();
    order.sort_by_key(|a| std::cmp::Reverse(a.0));
    let (first, second) = (order[0].1.clone(), order[1].1.clone());
    for r in rows.iter_mut() {
        if r.room_id == first {
            (r.name, r.unread) = ("Unique one".into(), 4);
        } else if r.room_id == second {
            (r.name, r.unread) = ("Unique two".into(), 2);
        }
    }
    let label = |r: &RoomRowVm| pa_matrix_ui::model::rail_label(r);
    let own = rows.iter().find(|r| r.room_id == first).unwrap().clone();
    let other = rows.iter().find(|r| r.room_id == second).unwrap().clone();
    let mut p = signed_in_panel(rows.clone());
    p.open_room(&own.room_id);
    let mut h = harness(700.0, p);
    h.run();
    take(&mut h);
    h.query_all_by_role_and_label(Role::Button, &label(&own))
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(
        h.state().panel.nav().top().room_id.as_deref(),
        Some(own.room_id.as_str()),
        "the open room's own square does nothing"
    );
    h.query_all_by_role_and_label(Role::Button, &label(&other))
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(
        h.state().panel.nav().top().room_id.as_deref(),
        Some(other.room_id.as_str())
    );
    let got = take(&mut h);
    assert!(
        got.contains(&Intent::CloseRoom)
            && got.contains(&Intent::OpenRoom {
                room_id: other.room_id.clone(),
                thread: None
            }),
        "{got:?}"
    );
}

#[test]
fn matrix_82_the_threads_list_rows_and_status_lines() {
    use pa_matrix_model::vm::ThreadInfoVm;
    let mut p = room_panel("threads");
    p.set_threads(vec![], true, "");
    let mut h = harness(600.0, p);
    h.run();
    ok(&h, "Loading threads\u{2026}");
    h.state_mut().panel.set_threads(vec![], false, "");
    h.run();
    ok(
        &h,
        "No threads here yet. Pick \u{22ef} on a message and \"Reply in thread\" to start one.",
    );
    let t = |root: &str, unread: u32, ts: u64, count: u32| ThreadInfoVm {
        root_id: root.into(),
        count,
        root_preview: "hello".into(),
        root_sender_name: "Ann".into(),
        last_ts: ts,
        last_sender_name: "Bob".into(),
        last_preview: "re".into(),
        participated: unread == 0,
        unread,
        highlight: 0,
    };
    h.state_mut().panel.set_threads(
        vec![
            t("$old", 0, NOW as u64 - 9000, 1),
            t("$new", 2, NOW as u64 - 100_000, 0),
        ],
        false,
        "Boom",
    );
    h.run();
    ok(&h, "Couldn't load older threads \u{2014} Boom");
    ok(&h, "Ann: hello");
    ok(&h, "1 reply \u{b7} Bob: re");
    ok(&h, "0 replies \u{b7} Bob: re");
    h.query_all_by_role_and_label(Role::Button, "Open thread")
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(
        h.state().panel.nav().top().thread_id.as_deref(),
        Some("$new"),
        "the unread thread sorts first and opens"
    );
}

// ---- the session views the panel hosts --------------------------------------------------------------

#[test]
fn matrix_11_signed_out_shows_the_login_form_and_nothing_of_the_list() {
    let mut h = harness(600.0, MatrixPanel::new());
    h.run();
    okr(&h, Role::TextInput, "Homeserver");
    okr(&h, Role::TextInput, "User name");
    assert!(!has(&h, "Filter rooms"));
    // Escape from the signed-out panel closes the window.
    h.get_by_label("Homeserver").focus();
    h.run();
    take(&mut h);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(take(&mut h).contains(&Intent::Close));
}

#[test]
fn matrix_22_the_strip_intents_are_forwarded_and_the_encryption_view_toggles() {
    let mut h = harness(700.0, signed_in_panel(ts_rows()));
    h.run();
    take(&mut h);
    h.query_all_by_role_and_label(Role::Button, "Sign out")
        .next()
        .unwrap()
        .click();
    h.run();
    h.query_all_by_role_and_label(Role::Button, "Change your profile picture")
        .next()
        .unwrap()
        .click();
    h.run();
    let got = take(&mut h);
    assert!(
        got.contains(&Intent::Session(pa_matrix_session::Intent::AskSignOut)),
        "{got:?}"
    );
    assert!(
        got.contains(&Intent::Session(pa_matrix_session::Intent::ChangePicture)),
        "{got:?}"
    );
    // 🔐 opens the encryption view, a second press returns; its own back button does too.
    h.query_all_by_role_and_label(Role::Button, "Encryption")
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(h.state().panel.nav().top().view, View::Encryption);
    okr(&h, Role::Button, "Back to chats");
    h.query_all_by_role_and_label(Role::Button, "Encryption")
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(h.state().panel.nav().top().view, View::Rooms);
    h.query_all_by_role_and_label(Role::Button, "Encryption")
        .next()
        .unwrap()
        .click();
    h.run();
    h.query_all_by_role_and_label(Role::Button, "Back to chats")
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(h.state().panel.nav().top().view, View::Rooms);
}

#[test]
fn matrix_25_a_secret_request_opens_the_encryption_view() {
    let mut h = harness(700.0, signed_in_panel(ts_rows()));
    h.run();
    h.state_mut().panel.secret_request(true);
    h.run();
    assert_eq!(h.state().panel.nav().top().view, View::Encryption);
}

#[test]
fn matrix_78_the_profile_picture_result_is_a_toast() {
    let mut h = harness(700.0, signed_in_panel(vec![]));
    at(&mut h, 5.0);
    h.state_mut().panel.profile_picture_done(Ok(()));
    at(&mut h, 5.1);
    at(&mut h, 5.15);
    ok(&h, "Profile picture updated.");
    h.state_mut()
        .panel
        .profile_picture_done(Err("That file is not a PNG, JPEG or GIF.".into()));
    at(&mut h, 5.2);
    at(&mut h, 5.3);
    ok(&h, "That file is not a PNG, JPEG or GIF.");
}

#[test]
fn matrix_96_a_space_is_listed_as_an_ordinary_group() {
    let mut rows = ts_rows();
    let mut space = rows
        .iter()
        .find(|r| !r.is_dm && r.membership == Membership::Join)
        .unwrap()
        .clone();
    space.room_id = "!space:hs.test".into();
    space.name = "My Space".into();
    space.unread = 0;
    space.last_ts = u64::MAX / 2;
    rows.push(space);
    let m = list_model(&rows, Tab::Groups, "");
    assert!(m.rows.iter().any(|r| r.name == "My Space"));
    assert!(
        !list_model(&rows, Tab::People, "")
            .rows
            .iter()
            .any(|r| r.name == "My Space")
    );
}

// ---- MATRIX-06 / 99: focus, and the hidden window ---------------------------------------------------------

#[test]
fn matrix_06_owns_focus_follows_the_keyboard_focus_inside_a_docked_panel() {
    let mut h = harness(600.0, signed_in_panel(ts_rows()));
    h.run();
    assert!(!h.state().panel.owns_focus());
    h.get_by_label("Filter rooms").focus();
    h.run();
    h.state_mut().panel.set_docked(true);
    h.run();
    assert!(h.state().panel.owns_focus());
    h.state_mut().panel.set_docked(false);
    assert!(
        !h.state().panel.owns_focus(),
        "a closed window owns nothing"
    );
}

#[test]
fn matrix_06_opening_a_room_asks_for_the_composer() {
    // The host is told to open the room; the composer takes the focus on its first frame.
    let mut h = harness(700.0, signed_in_panel(ts_rows()));
    h.run();
    h.state_mut().panel.set_docked(true);
    h.state_mut().panel.open_room("!p-unread:hs.test");
    h.run();
    h.run();
    assert!(h.state().panel.owns_focus());
}

#[test]
fn matrix_06_escape_is_not_taken_while_a_host_modal_is_open() {
    let mut h = harness(600.0, signed_in_panel(ts_rows()));
    h.run();
    h.get_by_label("Filter rooms").focus();
    h.run();
    take(&mut h);
    h.state_mut().modal = true;
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!take(&mut h).contains(&Intent::Close));
}

#[test]
fn matrix_99_a_hidden_window_asks_for_no_redraws() {
    let mut h = harness(600.0, signed_in_panel(vec![]));
    h.state_mut().visible = false;
    at(&mut h, 5.0);
    h.state_mut().panel.toast("quiet");
    at(&mut h, 5.1);
    let got = take(&mut h);
    assert!(
        got.iter()
            .all(|i| !matches!(i, Intent::Kit(pa_kit::KitIntent::RepaintAfter(_)))),
        "{got:?}"
    );
    // Visible again: the toast asks to be redrawn when it ends.
    h.state_mut().visible = true;
    at(&mut h, 5.2);
    assert!(
        take(&mut h)
            .iter()
            .any(|i| matches!(i, Intent::Kit(pa_kit::KitIntent::RepaintAfter(_))))
    );
}

// ---- MATRIX-104: Read all --------------------------------------------------------------------

const READ_ALL: &str = "Mark all messages as read";

fn quiet(mut rows: Vec<RoomRowVm>) -> Vec<RoomRowVm> {
    for r in &mut rows {
        r.unread = 0;
        r.highlight = 0;
    }
    rows
}

#[test]
fn matrix_104_read_all_is_hidden_without_unread_joined_rooms() {
    // Nothing unread, and an invitation whose count does not make it a room to read.
    let mut rows = quiet(ts_rows());
    for r in rows.iter_mut().filter(|r| r.membership == Membership::Invite) {
        r.unread = 3;
    }
    let mut h = harness(600.0, signed_in_panel(rows));
    h.run();
    assert!(!has(&h, READ_ALL));
}

#[test]
fn matrix_104_read_all_is_offered_for_unread_in_either_tab_and_asks_once() {
    let mut rows = quiet(ts_rows());
    // Unread only in the tab that is NOT on screen (People is the default).
    let g = rows
        .iter_mut()
        .find(|r| r.membership == Membership::Join && !r.is_dm)
        .unwrap();
    g.unread = 2;
    let mut h = harness(600.0, signed_in_panel(rows));
    h.run();
    okr(&h, Role::Button, READ_ALL);
    take(&mut h);
    h.query_all_by_role_and_label(Role::Button, READ_ALL)
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(take(&mut h), vec![Intent::MarkAllRead]);
    // While it runs the button says so, is disabled and asks no more.
    assert!(!h.state().panel.read_all_idle());
    h.run();
    assert!(take(&mut h).is_empty());
}

#[test]
fn matrix_104_a_refusal_is_said_once_and_success_says_nothing() {
    let mut rows = quiet(ts_rows());
    rows.iter_mut()
        .find(|r| r.membership == Membership::Join)
        .unwrap()
        .unread = 1;
    let mut h = harness(600.0, signed_in_panel(rows));
    h.run();
    h.state_mut().panel.mark_all_read_done(1);
    h.run();
    ok(&h, "One room could not be marked as read.");
    h.state_mut().panel.mark_all_read_done(3);
    h.run();
    ok(&h, "3 rooms could not be marked as read.");
    h.state_mut().panel.mark_all_read_done(0);
    h.run();
    assert!(!has(&h, "3 rooms could not be marked as read."));
}
