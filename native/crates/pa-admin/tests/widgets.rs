//! The widgets the Space panel embeds, on their own (no overlay): the autocomplete (EDITORS-23), the
//! zone password editor (EDITORS-13) and the zone-admins list (EDITORS-14, UI-86), with the
//! in-game `<Action> failed: <error>.` line.

mod common;

use common::{err, ok};
use egui::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_admin::widgets::{AcUser, AutocompleteOpts, ZoneAdminsState, ZonePasswordState};
use pa_admin::{Intent, fmt_date, source_line};
use pa_kit::testing::harness_state;
use serde_json::json;

fn users(n: usize) -> Vec<AcUser> {
    (0..n)
        .map(|i| AcUser {
            user_id: format!("user{i:02}"),
            label: if i % 2 == 0 {
                format!("Name {i}")
            } else {
                format!("user{i:02}")
            },
            is_admin: i == 3,
        })
        .collect()
}

#[test]
fn editors_23_at_most_twenty_matches_and_empty_shows_the_first_twenty() {
    let all = users(50);
    let f = pa_admin::filter_users(&all, "");
    assert_eq!(f.len(), 20);
    assert_eq!(f[0].user_id, "user00");
    assert_eq!(f[19].user_id, "user19");
    assert_eq!(
        pa_admin::filter_users(&all, "   ").len(),
        20,
        "the query is trimmed"
    );
    assert_eq!(
        pa_admin::filter_users(&all, "user4").len(),
        10,
        "user40..user49 by id"
    );
}

#[test]
fn editors_23_substring_on_id_or_label_case_insensitive() {
    let all = users(10);
    let by_label = pa_admin::filter_users(&all, "NAME 4");
    assert_eq!(by_label.len(), 1);
    assert_eq!(by_label[0].user_id, "user04");
    let by_id = pa_admin::filter_users(&all, " ER07 ");
    assert_eq!(by_id.len(), 1);
    assert_eq!(by_id[0].user_id, "user07");
    assert!(pa_admin::filter_users(&all, "zzz").is_empty());
}

#[test]
fn editors_23_the_suggestion_text() {
    let all = users(5);
    assert_eq!(all[0].suggestion(), "Name 0 (user00)");
    assert_eq!(all[3].suggestion(), "★ user03 (user03)");
}

struct Ac {
    users: Vec<AcUser>,
    draft: String,
    picked: Option<String>,
}

#[test]
fn editors_23_the_list_shows_before_typing_and_a_pick_fills_the_input() {
    let mut h = harness_state(
        (640.0, 480.0),
        Ac {
            users: users(30),
            draft: String::new(),
            picked: None,
        },
        |ui, s| {
            let o = AutocompleteOpts {
                placeholder: "login id".into(),
                ..AutocompleteOpts::default()
            };
            if let Some(p) = pa_admin::login_autocomplete(ui, &s.users, &mut s.draft, &o) {
                s.picked = Some(p);
            }
        },
    );
    h.run();
    assert!(
        h.query_by_label("Name 2 (user02)").is_none(),
        "closed until the input has focus"
    );
    h.get_by_label("login id").focus();
    h.run();
    h.get_by_label("Name 2 (user02)");
    assert_eq!(h.get_all_by_role(Role::Button).count(), 20, "twenty rows");
    h.get_by_label("Name 2 (user02)").click();
    h.run();
    assert_eq!(h.state().picked.as_deref(), Some("user02"));
    assert_eq!(h.state().draft, "user02");
    assert!(
        h.query_by_label("Name 4 (user04)").is_none(),
        "the list closes after a pick"
    );
}

struct Pw {
    st: ZonePasswordState,
    out: Vec<Intent>,
}

fn reply_for(out: &[Intent]) -> u64 {
    match out.last() {
        Some(Intent::Admin(c)) => c.id,
        other => panic!("no call: {other:?}"),
    }
}

#[test]
fn editors_13_widget_alone_shows_its_own_failure_line() {
    let mut h = harness_state(
        (700.0, 200.0),
        Pw {
            st: ZonePasswordState::new("vault", true),
            out: Vec::new(),
        },
        |ui, s| {
            let i = pa_admin::zone_password(ui, &mut s.st);
            s.out.extend(i);
        },
    );
    h.run();
    h.get_by_label("🔒 locked");
    h.get_by_label("🔑 Set new password…").click();
    h.run();
    h.get_by_label("new password").type_text("abc");
    h.run();
    h.get_by_label("Set").click();
    h.run();
    let Intent::Admin(c) = h.state().out.last().cloned().unwrap() else {
        panic!()
    };
    assert_eq!(
        (c.method, c.path.as_str()),
        ("PUT", "/admin/zone/vault/password")
    );
    assert_eq!(c.body, Some(json!({"password": "abc"})));
    let id = reply_for(&h.state().out);
    let ev = h.state_mut().st.on_reply(id, &err(400, "weak password"));
    assert!(matches!(
        ev,
        Some(pa_admin::WidgetEvent::Failed {
            action: "Set password",
            ..
        })
    ));
    h.run();
    h.get_by_label("Set password failed: weak password.");
    // A success adopts the server's `locked` and returns to the view.
    h.get_by_label("Set").click();
    h.run();
    let id = reply_for(&h.state().out);
    let ev = h
        .state_mut()
        .st
        .on_reply(id, &ok(json!({"ok": true, "locked": false})));
    assert_eq!(
        ev,
        Some(pa_admin::WidgetEvent::PasswordChanged { locked: false })
    );
    h.run();
    h.get_by_label("— not locked");
    assert!(
        h.get_by_label("✕ Clear lock")
            .accesskit_node()
            .is_disabled()
    );
}

struct Ad {
    st: ZoneAdminsState,
    users: Vec<AcUser>,
    out: Vec<Intent>,
}

#[test]
fn ui_86_zone_admins_widget_alone() {
    let mut h = harness_state(
        (700.0, 300.0),
        Ad {
            st: ZoneAdminsState::new("uponu"),
            users: users(3),
            out: Vec::new(),
        },
        |ui, s| {
            let i = pa_admin::zone_admins(ui, &mut s.st, &s.users);
            s.out.extend(i);
        },
    );
    h.run();
    // The first frame fetches the list.
    let Intent::Admin(c) = h.state().out[0].clone() else {
        panic!()
    };
    assert_eq!(
        (c.method, c.path.as_str(), c.body),
        ("GET", "/admin/zone/uponu/admins", None)
    );
    h.get_by_label("No zone-admins yet.");
    let r = ok(json!({"admins": [{"userId": "kate", "name": "Kate", "isAdmin": true}]}));
    h.state_mut().st.on_reply(c.id, &r);
    h.run();
    h.get_by_label("★ Kate");
    // A failed load: `<Action> failed: <error>.`
    h.state_mut().st.refresh();
    h.run();
    let id = reply_for(&h.state().out);
    h.state_mut().st.on_reply(id, &err(403, "forbidden"));
    h.run();
    h.get_by_label("Load zone admins failed: forbidden.");
    // And with no error text at all.
    h.state_mut().st.refresh();
    h.run();
    let id = reply_for(&h.state().out);
    h.state_mut().st.on_reply(
        id,
        &pa_net::routes::admin::ApiResult {
            ok: false,
            status: 0,
            data: None,
            error: None,
        },
    );
    h.run();
    h.get_by_label("Load zone admins failed.");
}

#[test]
fn editors_17_dates_are_utc_en_us_shaped() {
    assert_eq!(fmt_date(0.0), "Jan 1, 1970 00:00 UTC");
    assert_eq!(fmt_date(1_700_000_000_000.0), "Nov 14, 2023 22:13 UTC");
    assert_eq!(fmt_date(951_782_400_000.0), "Feb 29, 2000 00:00 UTC");
    assert_eq!(fmt_date(f64::NAN), "Invalid Date");
}

#[test]
fn editors_20_source_lines() {
    assert_eq!(
        source_line("  x ", "env"),
        "In use: x (overrides the deployment)"
    );
    assert_eq!(source_line("x", ""), "In use: x");
    assert_eq!(source_line("   ", "env"), "From the deployment: env");
    assert_eq!(source_line("", ""), "Not set anywhere yet.");
}
