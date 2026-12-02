//! The picker, the empty states, the lobby and the busy notice, drawn headless with egui_kittest
//! and read back through AccessKit: strings, order, buttons and every way a dialog ends.

mod common;

use common::*;
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use pa_arcade::Intent;
use pa_wire::{ClientMsg, ServerMsg};
use serde_json::json;

fn y(h: &Harness<'static, App>, label: &str) -> f32 {
    h.get_by_label(label).rect().center().y
}

fn x(h: &Harness<'static, App>, label: &str) -> f32 {
    h.get_by_label(label).rect().center().x
}

fn count(h: &Harness<'static, App>, label: &str) -> usize {
    h.query_all_by_label(label).count()
}

fn lobby_msg(h: &mut Harness<'static, App>, v: serde_json::Value) -> Vec<Intent> {
    let out = h.state_mut().a.on_server_msg(&ServerMsg::ArcadeLobby(v));
    settle(h);
    out
}

fn state(members: &[&str], you_are_host: bool, mode: &str) -> serde_json::Value {
    json!({"cabinet":"3,4","game":"doom","mode":mode,"members":members,"host":members.first().copied().unwrap_or(""),"youAreHost":you_are_host,"max":4,"started":false})
}

fn lobby_open(fleet: &Fleet) -> (Harness<'static, App>, Vec<Intent>) {
    let (mut h, _) = picker(fleet, vec![game("keen", false), game("doom", true)], None);
    take(&mut h);
    click(&mut h, "Multiplayer — up to 4 players");
    let out = take(&mut h);
    (h, out)
}

#[test]
fn the_picker_lists_catalog_games_in_catalog_order_with_their_buttons() {
    let fleet = Fleet::default();
    // The allow-list's own order is ignored: the catalog's order wins (ARCADE-05).
    let (h, _) = picker(
        &fleet,
        vec![game("keen", false), game("doom", true), game("wolf", false)],
        Some(vec!["wolf".into(), "doom".into(), "keen".into()]),
    );
    assert!(has(&h, "🕹 Arcade"));
    assert!(y(&h, "Title keen") < y(&h, "Title doom") && y(&h, "Title doom") < y(&h, "Title wolf"));
    assert!(has(&h, "Blurb keen") && has(&h, "Blurb wolf"));
    // ARCADE-07: the suffix only on a multiplayer game.
    assert!(has(&h, "Blurb doom · up to 4P"));
    // ARCADE-09: 👥 only on the multiplayer row; ARCADE-10: delete on every row.
    assert_eq!(count(&h, "Multiplayer — up to 4 players"), 1);
    assert_eq!(count(&h, "Delete this game’s saved data"), 3);
    // ARCADE-51: house dialog, Cancel in the footer.
    assert!(has(&h, "Cancel"));
}

#[test]
fn the_allow_list_filters_and_both_empty_states_have_their_wording() {
    let fleet = Fleet::default();
    let (h, _) = picker(
        &fleet,
        vec![game("keen", false), game("doom", true)],
        Some(vec!["doom".into(), "gone".into()]),
    );
    assert!(has(&h, "Title doom") && !has(&h, "Title keen"));
    // Games exist but none is enabled here.
    let (h, _) = picker(&fleet, vec![game("keen", false)], Some(vec![]));
    assert!(has(&h, "No games are enabled for this cabinet."));
    assert!(!has(&h, "Title keen"));
    // No games at all.
    let (h, _) = picker(&fleet, vec![], None);
    assert!(has(&h, "No games are installed."));
    assert!(has(
        &h,
        "Add content to the server's ARCADE_CONTENT_DIR (see docs/design.md)."
    ));
    assert!(
        y(&h, "No games are installed.")
            < y(
                &h,
                "Add content to the server's ARCADE_CONTENT_DIR (see docs/design.md)."
            )
    );
}

#[test]
fn a_title_with_markup_is_shown_as_text_arcade_49() {
    let fleet = Fleet::default();
    let mut g = game("keen", false);
    g.title = "<b>Bold</b> & <script>x</script>".into();
    g.blurb = "<img src=x onerror=1>".into();
    let (h, _) = picker(&fleet, vec![g], None);
    assert!(has(&h, "<b>Bold</b> & <script>x</script>"));
    assert!(has(&h, "<img src=x onerror=1>"));
}

#[test]
fn dismissing_the_picker_restores_input_by_every_route() {
    // Cancel button, ✕, Esc and the app opening another modal: the same close path.
    #[allow(clippy::type_complexity)]
    let routes: [(&str, fn(&mut Harness<'static, App>)); 4] = [
        ("cancel", |h| click(h, "Cancel")),
        ("x", |h| click(h, "Close")),
        ("esc", |h| {
            h.key_press(Key::Escape);
            h.run();
        }),
        ("modal", |h| {
            let o = h.state_mut().a.set_other_modal_open(true);
            h.state_mut().out.extend(o);
            h.run();
        }),
    ];
    for (name, route) in routes {
        let fleet = Fleet::default();
        let (mut h, _) = picker(&fleet, vec![game("keen", false)], None);
        take(&mut h);
        route(&mut h);
        let out = take(&mut h);
        assert_eq!(kb(&out), [true], "{name}");
        assert!(
            !h.state().a.dialog_open() && !h.state().a.keyboard_blocked(),
            "{name}"
        );
        assert_eq!(fleet.count(), 0, "{name}: no game started");
    }
}

#[test]
fn choosing_a_row_closes_the_picker_without_restoring_input() {
    let fleet = Fleet::default();
    let (mut h, _) = picker(&fleet, vec![game("keen", false)], None);
    take(&mut h);
    click(&mut h, "Title keen");
    let out = take(&mut h);
    assert!(kb(&out).is_empty(), "the cabinet takes the keyboard over");
    assert!(!h.state().a.dialog_open() && h.state().a.cabinet_open());
}

#[test]
fn delete_save_needs_two_clicks_within_2_5s() {
    let fleet = Fleet::default();
    let (mut h, _) = picker(&fleet, vec![game("keen", false)], None);
    take(&mut h);
    let del = "Delete this game’s saved data";
    click(&mut h, del);
    assert!(sends(&take(&mut h)).is_empty(), "the first click only arms");
    click(&mut h, del);
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ArcadeSaveReset("keen".into())]
    );
    // Armed, then left alone for longer than 2.5 s: disarmed, the next click arms again.
    let fleet = Fleet::default();
    let (mut h, _) = picker(&fleet, vec![game("keen", false)], None);
    take(&mut h);
    click(&mut h, del);
    for _ in 0..16 {
        h.step();
    }
    click(&mut h, del);
    assert!(
        sends(&take(&mut h)).is_empty(),
        "disarmed after the timeout"
    );
    click(&mut h, del);
    assert_eq!(sends(&take(&mut h)).len(), 1);
}

#[test]
fn the_lobby_shows_connecting_then_the_members_and_the_host_controls() {
    let fleet = Fleet::default();
    let (mut h, out) = lobby_open(&fleet);
    assert_eq!(
        sends(&out),
        vec![ClientMsg::ArcadeLobbyJoin {
            game: "doom".into(),
            cabinet: "3,4".into()
        }]
    );
    assert!(has(&h, "👥 Title doom — Multiplayer"));
    assert!(has(&h, "Connecting to the lobby…"));
    assert!(h.state().a.dialog_open() && h.state().a.keyboard_blocked());

    // The host alone: the start button is disabled and says why.
    lobby_msg(&mut h, state(&["alice"], true, "dm"));
    assert!(!has(&h, "Connecting to the lobby…"));
    assert!(has(&h, "Players (1/4):") && has(&h, "• alice"));
    assert!(has(&h, "Deathmatch") && has(&h, "Co-op"));
    assert!(x(&h, "Deathmatch") < x(&h, "Co-op"));
    assert!(
        h.get_by_label("Waiting for players…")
            .accesskit_node()
            .is_disabled()
    );
    assert!(!has(&h, "Start (1P)"));

    // A second member: Start (2P) is enabled; the mode buttons and Start send their messages.
    lobby_msg(&mut h, state(&["alice", "bob"], true, "dm"));
    assert!(has(&h, "Players (2/4):") && has(&h, "• bob") && has(&h, "Start (2P)"));
    take(&mut h);
    click(&mut h, "Co-op");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ArcadeLobbyMode {
            cabinet: "3,4".into(),
            mode: "coop".into()
        }]
    );
    click(&mut h, "Deathmatch");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ArcadeLobbyMode {
            cabinet: "3,4".into(),
            mode: "dm".into()
        }]
    );
    click(&mut h, "Start (2P)");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ArcadeLobbyStart("3,4".into())]
    );
}

#[test]
fn a_non_host_sees_the_mode_as_text_and_no_start() {
    let fleet = Fleet::default();
    let (mut h, _) = lobby_open(&fleet);
    lobby_msg(&mut h, state(&["alice", "bob"], false, "coop"));
    assert!(has(&h, "Mode: Co-op — waiting for the host to start…"));
    assert!(!has(&h, "Start (2P)") && !has(&h, "Deathmatch"));
    lobby_msg(&mut h, state(&["alice", "bob"], false, "dm"));
    assert!(has(&h, "Mode: Deathmatch — waiting for the host to start…"));
}

#[test]
fn a_lobby_with_no_members_shows_a_dash_and_max_falls_back_to_4() {
    let fleet = Fleet::default();
    let (mut h, _) = lobby_open(&fleet);
    let mut m = state(&[], false, "dm");
    m["max"] = json!(0);
    lobby_msg(&mut h, m);
    assert!(has(&h, "Players (0/4):") && has(&h, "—"));
}

#[test]
fn lobby_messages_for_another_cabinet_or_a_started_match_are_ignored_arcade_57() {
    let fleet = Fleet::default();
    let (mut h, _) = lobby_open(&fleet);
    lobby_msg(&mut h, state(&["alice"], true, "dm"));
    let mut other = state(&["zed", "yan"], true, "dm");
    other["cabinet"] = json!("9,9");
    lobby_msg(&mut h, other);
    assert!(has(&h, "• alice") && !has(&h, "• zed"));
    let mut started = state(&["alice", "bob"], false, "dm");
    started["started"] = json!(true);
    lobby_msg(&mut h, started);
    assert!(
        has(&h, "Players (1/4):") && !has(&h, "• bob"),
        "never rendered as a lobby"
    );
}

#[test]
fn the_busy_notice_has_its_two_texts_and_a_close_that_sends_no_leave() {
    let fleet = Fleet::default();
    let (mut h, _) = lobby_open(&fleet);
    lobby_msg(
        &mut h,
        json!({"cabinet":"3,4","busy":true,"reason":"running","game":"doom"}),
    );
    assert!(has(&h, "A match is already running at this cabinet."));
    assert!(has(&h, "Wait for it to finish, then try again."));
    assert!(
        y(&h, "A match is already running at this cabinet.")
            < y(&h, "Wait for it to finish, then try again.")
    );
    take(&mut h);
    click_wide_close(&mut h);
    let out = take(&mut h);
    assert!(
        sends(&out).is_empty(),
        "a Leave for a match never joined would be a no-op"
    );
    assert_eq!(kb(&out), [true]);
    assert!(!h.state().a.dialog_open());

    let (mut h, _) = lobby_open(&fleet);
    lobby_msg(
        &mut h,
        json!({"cabinet":"3,4","busy":true,"reason":"othergame","game":"x"}),
    );
    assert!(has(&h, "This cabinet is busy with another game."));
    assert!(!has(&h, "Wait for it to finish, then try again."));
}

#[test]
fn closed_dissolves_the_lobby_and_restores_input_arcade_36_52() {
    let fleet = Fleet::default();
    let (mut h, _) = lobby_open(&fleet);
    lobby_msg(&mut h, state(&["alice", "bob"], false, "dm"));
    take(&mut h);
    let out = lobby_msg(&mut h, json!({"cabinet":"3,4","closed":true}));
    assert_eq!(
        kb(&out),
        [true],
        "the oracle left the keyboard dead on this path"
    );
    assert!(
        sends(&out).is_empty(),
        "no Leave: the lobby is already gone"
    );
    assert!(!h.state().a.dialog_open());
}

#[test]
fn dismissing_the_lobby_leaves_it_arcade_37_51() {
    for route in 0..3 {
        let fleet = Fleet::default();
        let (mut h, _) = lobby_open(&fleet);
        lobby_msg(&mut h, state(&["alice"], true, "dm"));
        take(&mut h);
        let mut out = Vec::new();
        match route {
            0 => click(&mut h, "Cancel"),
            1 => {
                h.key_press(Key::Escape);
                h.run();
            }
            _ => {
                out = h.state_mut().a.set_other_modal_open(true);
                h.run();
            }
        }
        out.extend(take(&mut h));
        assert_eq!(
            sends(&out),
            vec![ClientMsg::ArcadeLobbyLeave("3,4".into())],
            "route {route}"
        );
        assert_eq!(kb(&out), [true], "route {route}");
    }
}

#[test]
fn a_started_launch_replaces_the_lobby_dialog_without_a_leave() {
    let fleet = Fleet::default();
    let (mut h, _) = lobby_open(&fleet);
    lobby_msg(&mut h, state(&["alice", "bob"], true, "dm"));
    take(&mut h);
    let launch = json!({"cabinet":"3,4","game":"doom","alias":"ar-0123456789ab","nodes":2,"mode":"dm","host":true,"iceServers":[]});
    let out = h
        .state_mut()
        .a
        .on_server_msg(&ServerMsg::ArcadeLaunch(launch));
    h.run();
    assert!(sends(&out).is_empty() && kb(&out).is_empty());
    assert!(!h.state().a.dialog_open() && h.state().a.cabinet_open());
    assert_eq!(fleet.count(), 1);
}
