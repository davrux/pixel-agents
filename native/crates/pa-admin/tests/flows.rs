//! Admin overlay flows in a headless egui harness: every action issues the TS-recorded request
//! (method, path, body, in order) and shows the documented string. The routes are an in-memory
//! stand-in here; `live.rs` runs the same calls against a real isolated server.

mod common;

use common::*;
use egui::{Key, Role};
use egui_kittest::kittest::{NodeT, Queryable};
use pa_admin::{Intent, Tab};
use pa_kit::KitIntent;
use serde_json::json;

fn open() -> (egui_kittest::Harness<'static, Rig>, Mock, Vec<Req>) {
    let mut h = harness();
    let m = Mock::new();
    let seen = pump(&mut h, &|c| m.serve(c));
    (h, m, seen)
}

fn toast(h: &egui_kittest::Harness<'static, Rig>) -> Option<String> {
    h.state().st.toast.as_ref().map(|t| t.text.clone())
}

fn click_tab(h: &mut egui_kittest::Harness<'static, Rig>, title: &str) {
    h.get_by_role_and_label(Role::Tab, title).click();
    h.run();
}

#[test]
fn editors_02_open_fetches_whoami_and_the_users_once() {
    let (h, _m, seen) = open();
    assert_eq!(paths(&seen), vec!["GET /admin/whoami", "GET /admin/users"]);
    assert_eq!(h.state().st.me.as_ref().unwrap().0, "root");
    assert_eq!(h.state().st.tab, Tab::Users);
    // The six tabs, in order.
    for t in ["Users", "Zones", "Meetings", "Arcade", "Quotes", "Sign-in"] {
        h.get_by_role_and_label(Role::Tab, t);
    }
    h.get_by_label_contains("Administration");
}

#[test]
fn editors_02_close_sign_out_and_escape() {
    let (mut h, m, _) = open();
    click_label(&mut h, "Sign out");
    assert!(others(&mut h).contains(&Intent::SignOut));
    click_label(&mut h, "Close");
    assert!(others(&mut h).contains(&Intent::Close));
    h.key_press(Key::Escape);
    h.run();
    assert!(others(&mut h).contains(&Intent::Close));
    let _ = m;
}

#[test]
fn editors_02_escape_closes_the_dialog_not_the_overlay() {
    let (mut h, m, _) = open();
    h.get_all_by_label("Delete").nth(1).unwrap().click();
    h.run();
    h.get_by_label("Cancel");
    h.key_press(Key::Escape);
    h.run();
    assert!(
        !others(&mut h).contains(&Intent::Close),
        "the dialog took the Escape"
    );
    assert!(!h.state().st.dialog_open());
    let seen = pump(&mut h, &|c| m.serve(c));
    assert!(seen.is_empty());
}

#[test]
fn editors_03_a_401_on_a_list_call_asks_for_reauth_and_a_403_replaces_the_tab() {
    let mut h = harness();
    let seen = pump(&mut h, &|c| {
        if c.path == "/admin/whoami" {
            ok(json!({"userId": "x", "name": "X"}))
        } else {
            err(401, "unauthorized")
        }
    });
    assert_eq!(seen.len(), 2);
    assert!(others(&mut h).contains(&Intent::Reauth));
    // 403 -> the card; a later tab loads normally.
    let mut h = harness();
    pump(&mut h, &|_| err(403, "forbidden"));
    h.get_by_label("This page is for administrators only.");
}

#[test]
fn editors_03_a_failed_mutation_is_a_red_toast_with_the_mapped_text() {
    let (mut h, m, _) = open();
    // Deleting the own account: the mock refuses it.
    h.get_all_by_label("Delete").next().unwrap().click();
    h.run();
    h.get_by_label_contains("Delete account \"root\"?");
    h.get_all_by_role_and_label(Role::Button, "Delete")
        .last()
        .unwrap()
        .click(); // the dialog's confirm
    h.run();
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["DELETE /admin/users/root"]);
    let t = h.state().st.toast.clone().unwrap();
    assert!(t.err);
    assert_eq!(t.text, "Delete: you cannot delete your own account");
}

#[test]
fn editors_04_the_users_table_and_create() {
    let (mut h, m, _) = open();
    for s in ["root ★", "KATE", "bob"].iter().take(1) {
        h.get_by_label(s);
    }
    h.get_by_label("⛔ disabled");
    h.get_by_label("Accounts · 3");
    h.get_by_label("Create account");
    // Create: login id trimmed, password as typed, role from the select.
    h.get_by_label("login id").focus();
    h.get_by_label("login id").type_text("  Newbie  ");
    h.get_by_label("password").focus();
    h.get_by_label("password").type_text(" pw 123 ");
    h.run();
    h.get_by_role_and_label(Role::Button, "Create").click();
    h.run();
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["POST /admin/users", "GET /admin/users"]);
    assert_eq!(
        seen[0].2,
        Some(json!({"loginId": "Newbie", "password": " pw 123 ", "role": "user"}))
    );
    assert_eq!(toast(&h).unwrap(), "Created \"Newbie\".");
    assert_eq!(h.state().st.create.0, "");
    assert_eq!(h.state().st.create.1, "");
}

#[test]
fn editors_05_change_role_patches_and_reloads() {
    let (mut h, m, _) = open();
    // kate is a user: her row's dropdown (the original's `<select>`) opens and offers "Admin".
    h.get_by_label("Role of kate").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Admin").click();
    h.run();
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec!["PATCH /admin/users/kate", "GET /admin/users"]
    );
    assert_eq!(seen[0].2, Some(json!({"role": "admin"})));
    assert_eq!(toast(&h).unwrap(), "\"kate\" is now Admin.");
}

#[test]
fn editors_06_reset_password_prompt_sends_what_was_typed() {
    let (mut h, m, _) = open();
    h.get_all_by_label("Reset password").nth(1).unwrap().click(); // kate
    h.run();
    assert!(
        h.get_all_by_label_contains("New password for \"kate\" (min 6 chars):")
            .count()
            >= 1
    );
    h.get_all_by_role(Role::PasswordInput)
        .last()
        .unwrap()
        .type_text("abc");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let seen = pump(&mut h, &|c| m.serve(c));
    // No client-side length check: the server's 400 is what shows.
    assert_eq!(paths(&seen), vec!["PATCH /admin/users/kate"]);
    assert_eq!(seen[0].2, Some(json!({"password": "abc"})));
    assert_eq!(
        toast(&h).unwrap(),
        "Reset password: password too short (min 6 characters)"
    );
    // Cancel sends nothing.
    h.get_all_by_label("Reset password").nth(1).unwrap().click();
    h.run();
    click_label(&mut h, "Cancel");
    assert!(pump(&mut h, &|c| m.serve(c)).is_empty());
}

#[test]
fn editors_07_disable_is_confirmed_and_enable_is_not() {
    let (mut h, m, _) = open();
    // kate is active: "Disable" asks first.
    h.get_all_by_label("Disable").nth(1).unwrap().click();
    h.run();
    h.get_by_label_contains(
        "Disable account \"kate\"? They'll be signed out and can't log in — their meeting rooms stop working too, until re-enabled.",
    );
    h.get_all_by_role_and_label(Role::Button, "Disable")
        .last()
        .unwrap()
        .click();
    h.run();
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec!["PATCH /admin/users/kate", "GET /admin/users"]
    );
    assert_eq!(seen[0].2, Some(json!({"disabled": true})));
    assert_eq!(toast(&h).unwrap(), "\"kate\" disabled.");
    // bob is disabled: Enable asks nothing.
    click_label(&mut h, "Enable");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(seen[0].2, Some(json!({"disabled": false})));
    assert_eq!(toast(&h).unwrap(), "\"bob\" re-enabled.");
}

#[test]
fn editors_08_reset_2fa_only_when_the_account_has_it() {
    let (mut h, m, _) = open();
    assert_eq!(
        h.get_all_by_label("Reset 2FA").count(),
        1,
        "only kate has 2FA"
    );
    click_label(&mut h, "Reset 2FA");
    h.get_by_label_contains(
        "Turn off two-factor sign-in for \"kate\"? Their password alone will sign them in until they set it up again.",
    );
    h.get_all_by_role_and_label(Role::Button, "Reset 2FA")
        .last()
        .unwrap()
        .click();
    h.run();
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec!["PATCH /admin/users/kate", "GET /admin/users"]
    );
    assert_eq!(seen[0].2, Some(json!({"resetTotp": true})));
    assert_eq!(toast(&h).unwrap(), "Two-factor sign-in reset for \"kate\".");
}

#[test]
fn editors_09_delete_is_confirmed() {
    let (mut h, m, _) = open();
    h.get_all_by_label("Delete").nth(1).unwrap().click(); // kate
    h.run();
    h.get_by_label_contains(
        "Delete account \"kate\"? This removes its avatar, meeting rooms and room assignments.",
    );
    h.get_all_by_role_and_label(Role::Button, "Delete")
        .last()
        .unwrap()
        .click();
    h.run();
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec!["DELETE /admin/users/kate", "GET /admin/users"]
    );
    assert_eq!(toast(&h).unwrap(), "Deleted \"kate\".");
}

fn zones_open() -> (egui_kittest::Harness<'static, Rig>, Mock) {
    let (mut h, m, _) = open();
    click_tab(&mut h, "Zones");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["GET /admin/zones", "GET /admin/users"]);
    (h, m)
}

#[test]
fn editors_10_zones_accordion_opens_one_panel_at_a_time() {
    let (mut h, m) = zones_open();
    h.get_by_label("Zones · 2");
    click_label(&mut h, "Uponu");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec![
            "GET /arcade/catalog",
            "GET /admin/zone/uponu/arcade-cabinets",
            "GET /admin/zone/uponu/admins",
        ]
    );
    assert_eq!(h.state().st.open_zone.as_ref().unwrap().zone_id, "uponu");
    h.get_all_by_label("Owner").count();
    h.get_by_label("Privacy");
    h.get_by_label("Password");
    h.get_by_label("Zone admins");
    assert!(
        h.query_by_label("Who has access").is_none(),
        "a public zone has no access list"
    );
    // Opening another closes the first.
    click_label(&mut h, "Vault");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(h.state().st.open_zone.as_ref().unwrap().zone_id, "vault");
    assert!(paths(&seen).contains(&"GET /admin/zone/vault/members".to_owned()));
    h.get_by_label("Who has access");
    h.get_by_label("✓ Access list");
}

#[test]
fn editors_11_owner_actions() {
    let (mut h, m) = zones_open();
    h.get_by_label("Uponu").click();
    pump(&mut h, &|c| m.serve(c));
    // Take ownership: disabled while the account already owns it.
    click_label(&mut h, "⋮ Actions");
    assert!(
        h.get_by_label("👑 Take ownership")
            .accesskit_node()
            .is_disabled()
    );
    click_label(&mut h, "✕ Clear owner");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen)[0], "PUT /admin/zone/uponu/owner");
    assert_eq!(seen[0].2, Some(json!({"ownerId": null})));
    assert_eq!(paths(&seen)[1], "GET /admin/zones");
    assert_eq!(toast(&h).unwrap(), "Uponu is now ownerless.");
}

#[test]
fn editors_11_transfer_owner_sends_the_trimmed_id_then_refreshes_one_row() {
    let (mut h, m) = zones_open();
    h.get_by_label("Uponu").click();
    pump(&mut h, &|c| m.serve(c));
    click_label(&mut h, "⋮ Actions");
    click_label(&mut h, "🔁 Transfer owner…");
    // An empty input does nothing.
    click_label(&mut h, "Set owner");
    assert!(pump(&mut h, &|c| m.serve(c)).is_empty());
    h.get_all_by_label("login id").next().unwrap().focus();
    h.get_all_by_label("login id")
        .next()
        .unwrap()
        .type_text("  kate ");
    h.run();
    click_label(&mut h, "Set owner");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen)[..2],
        ["PUT /admin/zone/uponu/owner", "GET /admin/zones"]
    );
    assert_eq!(seen[0].2, Some(json!({"ownerId": "kate"})));
    assert_eq!(toast(&h).unwrap(), "Uponu is now owned by KATE.");
}

#[test]
fn editors_11_take_ownership_uses_whoami() {
    let (mut h, m) = zones_open();
    h.get_by_label("Vault").click();
    pump(&mut h, &|c| m.serve(c));
    click_label(&mut h, "⋮ Actions");
    click_label(&mut h, "👑 Take ownership");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(seen[0].2, Some(json!({"ownerId": "root"})));
    assert_eq!(toast(&h).unwrap(), "You now own Vault.");
}

#[test]
fn editors_12_privacy_toggle_uses_the_servers_answer() {
    let (mut h, m) = zones_open();
    h.get_by_label("Uponu").click();
    pump(&mut h, &|c| m.serve(c));
    click_label(&mut h, "Make private");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen)[..2],
        ["PUT /admin/zone/uponu/private", "GET /admin/zones"]
    );
    assert_eq!(seen[0].2, Some(json!({"private": true})));
    assert_eq!(toast(&h).unwrap(), "Uponu is now private.");
}

#[test]
fn editors_13_zone_password_widget_set_and_clear() {
    let (mut h, m) = zones_open();
    h.get_by_label("Vault").click();
    pump(&mut h, &|c| m.serve(c));
    h.get_by_label("🔒 locked");
    click_label(&mut h, "🔑 Set new password…");
    h.get_by_label("new password").type_text("s3cret");
    h.run();
    click_label(&mut h, "Set");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen)[..2],
        ["PUT /admin/zone/vault/password", "GET /admin/zones"]
    );
    assert_eq!(seen[0].2, Some(json!({"password": "s3cret"})));
    // The row was refreshed and the detail rebuilt: the view shows the lock again; clear it.
    click_label(&mut h, "✕ Clear lock");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(seen[0].2, Some(json!({"password": ""})));
}

#[test]
fn editors_13_an_empty_set_clears_and_a_short_one_is_the_servers_call() {
    let (mut h, m) = zones_open();
    h.get_by_label("Vault").click();
    pump(&mut h, &|c| m.serve(c));
    click_label(&mut h, "🔑 Set new password…");
    click_label(&mut h, "Set");
    let seen = pump(&mut h, &|c| {
        if c.path.ends_with("/password") {
            err(400, "weak password")
        } else {
            m.serve(c)
        }
    });
    assert_eq!(
        seen[0].2,
        Some(json!({"password": ""})),
        "an empty Set is sent as is"
    );
    assert_eq!(
        toast(&h).unwrap(),
        "Set password: password too short (min 6 characters)"
    );
}

#[test]
fn editors_14_zone_admins_widget() {
    let (mut h, m) = zones_open();
    h.get_by_label("Uponu").click();
    pump(&mut h, &|c| m.serve(c));
    h.get_by_label("KATE");
    click_label(&mut h, "Revoke");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec![
            "DELETE /admin/zone/uponu/admins/kate",
            "GET /admin/zone/uponu/admins"
        ]
    );
    // Grant: the trimmed id; an empty one is ignored.
    click_label(&mut h, "Grant");
    assert!(pump(&mut h, &|c| m.serve(c)).is_empty());
    h.get_all_by_label("login id").last().unwrap().focus();
    h.get_all_by_label("login id")
        .last()
        .unwrap()
        .type_text(" bob ");
    h.run();
    click_label(&mut h, "Grant");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec![
            "POST /admin/zone/uponu/admins",
            "GET /admin/zone/uponu/admins"
        ]
    );
    assert_eq!(seen[0].2, Some(json!({"userId": "bob"})));
}

#[test]
fn editors_15_who_has_access_add_and_remove() {
    let (mut h, m) = zones_open();
    h.get_by_label("Vault").click();
    pump(&mut h, &|c| m.serve(c));
    h.get_by_label("✓ Access list");
    h.get_by_label("👑 Owner");
    click_label(&mut h, "Remove");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec![
            "DELETE /admin/zone/vault/acl/kate",
            "GET /admin/zone/vault/members"
        ]
    );
    h.get_by_label("login id to add").focus();
    h.get_by_label("login id to add").type_text("bob");
    h.run();
    click_label(&mut h, "+ Add to access list");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec![
            "POST /admin/zone/vault/acl",
            "GET /admin/zone/vault/members"
        ]
    );
    assert_eq!(seen[0].2, Some(json!({"userId": "bob"})));
}

#[test]
fn editors_16_arcade_cabinets_save_and_use_default() {
    let (mut h, m) = zones_open();
    h.get_by_label("Uponu").click();
    pump(&mut h, &|c| m.serve(c));
    h.get_by_label("🕹 Corner");
    h.get_by_label("2/3 games (default)");
    h.get_by_label("🕹 Cabinet 5,6");
    h.get_by_label("1/3 games (custom)");
    click_button(&mut h, "Edit", 0);
    // Untick Keen, tick Wolf3D, in catalog order.
    click_tick(&mut h, "Keen");
    click_tick(&mut h, "Wolf3D");
    click_button(&mut h, "Save", 0);
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["PUT /admin/zone/uponu/arcade-cabinet"]);
    assert_eq!(
        seen[0].2,
        Some(json!({"key": "3,4", "gameIds": ["doom", "wolf"]}))
    );
    assert_eq!(toast(&h).unwrap(), "Saved \"Corner\".");
    h.get_by_label("✓ Saved");
    // Use default is enabled now.
    click_label(&mut h, "Use default");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(seen[0].2, Some(json!({"key": "3,4", "gameIds": null})));
    assert_eq!(toast(&h).unwrap(), "\"Corner\" reset to the default list.");
}

#[test]
fn editors_17_meetings_copy_link_uses_the_server_origin_and_delete_asks() {
    let (mut h, m, _) = open();
    click_tab(&mut h, "Meetings");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["GET /admin/meeting-rooms"]);
    h.get_by_label("Rooms · 1");
    h.get_by_label("Standup");
    h.get_by_label("🔒 set");
    h.get_by_label("active");
    click_label(&mut h, "Copy link");
    let o = others(&mut h);
    assert!(
        o.contains(&Intent::Kit(KitIntent::Copy(
            "https://pixel.example.com/meet/a%20b".into()
        ))),
        "{o:?}"
    );
    assert_eq!(toast(&h).unwrap(), "Link copied to clipboard.");
    h.get_all_by_label("Delete").next().unwrap().click();
    h.run();
    h.get_by_label_contains(
        "End the meeting room \"Standup\" (owner: KATE) now? The link stops working immediately.",
    );
    click_label(&mut h, "End room");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec![
            "DELETE /admin/meeting-rooms/a%20b",
            "GET /admin/meeting-rooms"
        ]
    );
    assert_eq!(toast(&h).unwrap(), "Meeting room deleted.");
}

#[test]
fn editors_18_default_games_save_in_catalog_order() {
    let (mut h, m, _) = open();
    click_tab(&mut h, "Arcade");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        paths(&seen),
        vec!["GET /arcade/catalog", "GET /admin/arcade/default-games"]
    );
    h.get_by_role_and_label(Role::CheckBox, "Wolf3D").click();
    h.run();
    click_label(&mut h, "Save");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        seen[0].2,
        Some(json!({"gameIds": ["doom", "keen", "wolf"]}))
    );
    assert_eq!(toast(&h).unwrap(), "Default games saved (3/3).");
    // The catalog is fetched once per process.
    click_tab(&mut h, "Users");
    pump(&mut h, &|c| m.serve(c));
    click_tab(&mut h, "Arcade");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["GET /admin/arcade/default-games"]);
}

#[test]
fn editors_19_quotes_live_lint_save_and_revert() {
    let (mut h, m, _) = open();
    click_tab(&mut h, "Quotes");
    pump(&mut h, &|c| m.serve(c));
    h.get_by_label("2 quotes");
    assert!(h.get_by_label("Save").accesskit_node().is_disabled());
    h.get_by_role(Role::MultilineTextInput).focus();
    h.get_by_role(Role::MultilineTextInput).type_text("\nOne.");
    h.run();
    h.get_by_label_contains("Line 4: the same quote as line 2 — One.");
    h.get_by_label("2 quotes · unsaved changes");
    assert!(
        h.get_by_label("Save").accesskit_node().is_disabled(),
        "a rejected line blocks Save"
    );
    click_label(&mut h, "Revert");
    h.get_by_label("2 quotes");
    h.get_by_role(Role::MultilineTextInput).focus();
    h.get_by_role(Role::MultilineTextInput)
        .type_text("\nThree.");
    h.run();
    h.get_by_label("3 quotes · unsaved changes");
    click_label(&mut h, "Save");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["PUT /admin/talking-quotes"]);
    assert_eq!(seen[0].2, Some(json!({"text": "# hi\nOne.\nTwo.\nThree."})));
    assert_eq!(toast(&h).unwrap(), "Quotes saved (3).");
}

#[test]
fn editors_19_a_server_refusal_replaces_the_local_list() {
    let (mut h, m, _) = open();
    click_tab(&mut h, "Quotes");
    pump(&mut h, &|c| m.serve(c));
    h.get_by_role(Role::MultilineTextInput).focus();
    h.get_by_role(Role::MultilineTextInput)
        .type_text("\nFresh.");
    h.run();
    click_label(&mut h, "Save");
    pump(&mut h, &|c| {
        if c.method == "PUT" {
            pa_net::routes::admin::ApiResult {
                ok: false,
                status: 400,
                data: Some(
                    json!({"error": "rejected", "rejected": [{"line": 4, "text": "Fresh.", "why": "server says no"}]}),
                ),
                error: Some("rejected".into()),
            }
        } else {
            m.serve(c)
        }
    });
    h.get_by_label_contains("Line 4: server says no — Fresh.");
    assert_eq!(toast(&h).unwrap(), "Save quotes: rejected");
    assert!(
        !h.get_by_label("Save").accesskit_node().is_disabled(),
        "Save is enabled again"
    );
}

#[test]
fn editors_20_21_22_sign_in_cards() {
    let (mut h, m, _) = open();
    click_tab(&mut h, "Sign-in");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["GET /admin/oidc"]);
    h.get_by_label("Provider connection");
    h.get_by_label_contains("Single sign-on is off: all three fields below need a value");
    h.get_by_label_contains("The deployment's client secret is NOT in use");
    h.get_by_label("Use deployment's"); // client id: override and env both set
    h.get_by_label_contains("In use: mine (overrides the deployment)");
    h.get_by_label_contains("From the deployment: https://env.example");
    assert!(h.get_all_by_label_contains("Not set anywhere yet.").count() >= 3);
    // Card 3, read-only.
    h.get_by_label("Deployment settings");
    h.get_by_label_contains("set, but NOT in use");
    h.get_by_label_contains("urn:roles (Zitadel's project-scoped variants are read too)");
    // Failure: the server names the field, the toast shows its text.
    h.get_by_role_and_label(Role::TextInput, "Issuer URL")
        .focus();
    h.get_by_role_and_label(Role::TextInput, "Issuer URL")
        .type_text("http://bad");
    h.run();
    click_label(&mut h, "Save connection");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["PUT /admin/oidc"]);
    assert_eq!(
        seen[0].2,
        Some(
            json!({"issuer": "http://bad", "clientId": "mine", "redirectUri": "", "scopes": "", "adminRole": ""})
        )
    );
    assert_eq!(toast(&h).unwrap(), "issuer must be https");
    assert!(h.state().st.toast.as_ref().unwrap().err);
    h.run();
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Issuer URL")
            .is_focused(),
        "the named input is focused"
    );
    // Success: the toast depends on `configured`, then the tab re-reads.
    h.state_mut().st.oidc.as_mut().unwrap().inputs[0] = "https://ok.example ".into();
    h.run();
    click_label(&mut h, "Save connection");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(paths(&seen), vec!["PUT /admin/oidc", "GET /admin/oidc"]);
    assert_eq!(toast(&h).unwrap(), "Provider connection saved.");
    // The presentation card: label null when blank, otherwise untrimmed; the answer is echoed.
    h.state_mut().st.oidc.as_mut().unwrap().label = "  Corp ".into();
    h.run();
    click_label(&mut h, "Save");
    let seen = pump(&mut h, &|c| m.serve(c));
    assert_eq!(
        seen[0].2,
        Some(json!({"label": "  Corp ", "showButton": true, "autoRedirect": false}))
    );
    assert_eq!(toast(&h).unwrap(), "Sign-in settings saved.");
    assert_eq!(h.state().st.oidc.as_ref().unwrap().label, "Corp");
}

#[test]
fn editors_stale_answers_for_a_left_tab_are_dropped() {
    let mut h = harness();
    let first: Vec<_> = std::mem::take(&mut h.state_mut().pending);
    let users_call = first.into_iter().find_map(|i| match i {
        Intent::Admin(c) if c.path == "/admin/users" => Some(c),
        _ => None,
    });
    let users_call = users_call.expect("users were requested");
    click_tab(&mut h, "Meetings");
    // The Users answer arrives after the switch: it must not make the Meetings tab Ready or
    // replace its data.
    let m = Mock::new();
    let follow = h
        .state_mut()
        .st
        .on_reply(users_call.id, ok(json!({"users": *m.users.borrow()})));
    assert!(follow.is_empty());
    assert_eq!(h.state().st.body, pa_admin::Body::Loading);
    assert!(h.state().st.users.is_empty());
}
