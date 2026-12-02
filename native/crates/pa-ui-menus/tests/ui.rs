//! The menus driven through AccessKit (egui_kittest) against a real `pa_scene::Scene` view and a
//! mock network: strings, enabled states, popover exclusivity and emitted messages equal ui.md
//! 3.8, 3.9, 3.20, 3.21 and 3.22 (UI-27..51, UI-82, UI-84, UI-85, UI-88; WIRE-28..34, WIRE-52;
//! SCENE-17, SCENE-70).

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_kit::KitIntent;
use pa_kit::testing::harness_state;
use pa_net::NetError;
use pa_scene::{DialogRequest, Scene, SceneIntent};
use pa_shared::zones::ZoneConfig;
use pa_ui_menus::{Intent, MenuState, Popover, TopBar};
use pa_wire::{ClientMsg, ServerMsg, ViewerIdentity, ViewerSettings};
use serde_json::{Value, json};

struct App {
    scene: Scene,
    menus: MenuState,
    out: Vec<Intent>,
}

fn zone(
    id: &str,
    label: &str,
    owner: Option<&str>,
    private: bool,
    pets: Option<Vec<&str>>,
) -> ZoneConfig {
    serde_json::from_value(json!({
        "id": id, "label": label, "ownerId": owner, "private": private, "locked": false,
        "pets": pets,
    }))
    .unwrap()
}

fn ident(user: &str, name: &str, admin: bool, zone_admin: bool) -> ServerMsg {
    ServerMsg::ViewerIdentity(ViewerIdentity {
        user_id: user.into(),
        username: name.into(),
        is_admin: admin,
        zone_admin,
        agent_token: "tok-secret".into(),
        ..ViewerIdentity::default()
    })
}

fn scene_for(identity: ServerMsg) -> Scene {
    let mut s = Scene::new("uponu");
    s.on_message(identity);
    s.on_message(ServerMsg::ZoneList {
        zones: vec![
            zone("uponu", "Office", None, false, None),
            zone("mine", "My Room", Some("ada"), true, Some(vec!["dog_0"])),
            zone("theirs", "Their Room", Some("bob"), false, None),
        ],
        current: "uponu".into(),
    });
    let sprites: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/inputs/characterSpritesLoaded.json"
        ))
        .unwrap(),
    )
    .unwrap();
    s.on_message(ServerMsg::CharacterSpritesLoaded(sprites));
    let pets: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/inputs/petSpritesLoaded.json"
        ))
        .unwrap(),
    )
    .unwrap();
    s.on_message(ServerMsg::PetSpritesLoaded(pets));
    s
}

fn app_with<'a>(scene: Scene) -> Harness<'a, App> {
    let mut h = harness_state(
        (1400.0, 4200.0),
        App {
            scene,
            menus: MenuState::default(),
            out: Vec::new(),
        },
        |ui, a| {
            let view = a.scene.view().clone();
            let out = TopBar::show(ui.ctx(), &view, &mut a.menus);
            a.out.extend(out);
        },
    );
    h.run();
    h
}

fn app<'a>(admin: bool) -> Harness<'a, App> {
    app_with(scene_for(ident("ada", "Ada", admin, false)))
}

fn take(h: &mut Harness<'_, App>) -> Vec<Intent> {
    h.run();
    std::mem::take(&mut h.state_mut().out)
}

fn sends(v: &[Intent]) -> Vec<ClientMsg> {
    v.iter()
        .filter_map(|i| {
            if let Intent::Send(m) = i {
                Some(m.clone())
            } else {
                None
            }
        })
        .collect()
}

fn has<S>(h: &Harness<'_, S>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn field<'a>(h: &'a Harness<'_, App>, name: &'a str) -> egui_kittest::Node<'a> {
    let role = if name == "New password" {
        egui::accesskit::Role::PasswordInput
    } else {
        egui::accesskit::Role::TextInput
    };
    h.get_by_role_and_label(role, name)
}

fn deliver(h: &mut Harness<'_, App>, msg: ServerMsg) -> Vec<Intent> {
    let app = h.state_mut();
    let view = app.scene.view().clone();
    let intents = app.scene.on_message(msg);
    let mut out = Vec::new();
    for i in &intents {
        if let Some(v) = app.menus.on_scene_intent(i, &view) {
            out.extend(v);
        }
    }
    h.run();
    out
}

// -------------------------------------------------------------------------------------- the bar

#[test]
fn ui_27_the_bar_has_its_buttons_in_order_and_the_zone_label() {
    let h = app(false);
    for l in [
        "\u{1f50a} Audio",
        "\u{1f6aa} Office \u{25be}",
        "\u{1f310} Space",
        "Menu",
    ] {
        assert!(has(&h, l), "missing {l}");
    }
    // A non-admin signed-in viewer has an account, so no Assets button.
    assert!(!has(&h, "\u{1f3a8} Assets"));
    // Desktop-only and call-only buttons are absent by default.
    assert!(!has(&h, "Close app") && !has(&h, "Toggle developer tools"));
    assert!(!has(&h, "\u{1f3a7} Mumble") && !has(&h, "Mute your mic"));
    let a = h.get_by_label("\u{1f50a} Audio").rect().left();
    let z = h.get_by_label("\u{1f6aa} Office \u{25be}").rect().left();
    let s = h.get_by_label("\u{1f310} Space").rect().left();
    let m = h.get_by_label("Menu").rect().left();
    assert!(a < z && z < s && s < m);
}

#[test]
fn ui_27_admin_gets_assets_and_the_host_flags_add_the_rest() {
    let mut h = app(true);
    assert!(has(&h, "\u{1f3a8} Assets"));
    h.state_mut().menus.bar.desktop = true;
    h.state_mut().menus.bar.mumble_supported = true;
    h.state_mut().menus.bar.call_connected = true;
    h.state_mut().menus.bar.mic_muted = true;
    h.state_mut().menus.bar.matrix_unread = 120;
    h.run();
    assert!(has(&h, "Close app") && has(&h, "Toggle developer tools"));
    assert!(has(&h, "\u{1f3a7} Mumble"));
    // Muted: `Unmute your mic`, and Matrix is disabled with its title until an identity exists.
    assert!(has(&h, "Unmute your mic"));
    assert!(has(&h, "Connecting\u{2026}"));
    h.get_by_label("Close app").click();
    h.run();
    assert_eq!(
        take(&mut h),
        vec![Intent::Bar(pa_ui_menus::BarAction::Close)]
    );
    assert_eq!(pa_ui_menus::badge_text(120), "99+");
    assert_eq!(pa_ui_menus::badge_text(7), "7");
}

#[test]
fn ui_27_a_collapsed_toolbar_hides_space_and_assets() {
    let mut h = app(true);
    h.state_mut().menus.collapsed = true;
    h.run();
    assert!(!has(&h, "\u{1f310} Space") && !has(&h, "\u{1f3a8} Assets"));
}

#[test]
fn ui_28_exactly_one_popover_at_a_time_and_the_toggle_rule() {
    let mut h = app(false);
    click(&mut h, "\u{1f6aa} Office \u{25be}");
    assert_eq!(h.state().menus.open, Popover::Zones);
    assert!(has(&h, "Travel"));
    click(&mut h, "\u{1f310} Space");
    assert_eq!(h.state().menus.open, Popover::Space);
    assert!(!has(&h, "Travel"), "opening one closes the other");
    click(&mut h, "\u{1f310} Space");
    assert_eq!(h.state().menus.open, Popover::None);
    // The menu button toggles None when any of menu|settings|help is current.
    click(&mut h, "Menu");
    assert_eq!(h.state().menus.open, Popover::Menu);
    click(&mut h, "\u{2699} Settings");
    assert_eq!(h.state().menus.open, Popover::Settings);
    click(&mut h, "Menu");
    assert_eq!(h.state().menus.open, Popover::None);
    // Help from the menu.
    click(&mut h, "Menu");
    click(&mut h, "\u{2753} Help");
    assert_eq!(h.state().menus.open, Popover::Help);
}

#[test]
fn ui_28_an_open_character_editor_asks_before_any_menu_change() {
    let mut h = app(false);
    h.state_mut().menus.editor_open = true;
    click(&mut h, "\u{1f310} Space");
    assert_eq!(h.state().menus.open, Popover::None, "nothing changed yet");
    assert_eq!(take(&mut h), vec![Intent::LeaveEditor(Popover::Space)]);
    // The editor said yes.
    let i = h.state_mut().menus.apply_menu(Popover::Space);
    assert_eq!(sends(&i), vec![ClientMsg::RequestZones]);
    assert!(!h.state().menus.editor_open);
}

#[test]
fn ui_29_a_press_outside_closes_the_popover_and_inside_does_not() {
    let mut h = app(false);
    click(&mut h, "\u{1f6aa} Office \u{25be}");
    assert_eq!(h.state().menus.open, Popover::Zones);
    // Inside the panel.
    h.get_by_label("Travel").click();
    h.run();
    assert_eq!(h.state().menus.open, Popover::Zones);
    // On the world.
    h.hover_at(egui::pos2(900.0, 600.0));
    h.event(egui::Event::PointerButton {
        pos: egui::pos2(900.0, 600.0),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    assert_eq!(h.state().menus.open, Popover::None);
}

#[test]
fn ui_29_the_scene_dismissing_popovers_closes_them() {
    let mut h = app(false);
    click(&mut h, "\u{1f6aa} Office \u{25be}");
    let r = deliver_intent(&mut h, SceneIntent::DismissPopovers);
    assert!(r.is_some());
    assert_eq!(h.state().menus.open, Popover::None);
}

fn deliver_intent(h: &mut Harness<'_, App>, i: SceneIntent) -> Option<Vec<Intent>> {
    let app = h.state_mut();
    let view = app.scene.view().clone();
    let r = app.menus.on_scene_intent(&i, &view);
    h.run();
    r
}

// ------------------------------------------------------------------------------ menu and zones

#[test]
fn ui_30_the_menu_panel_rows_follow_the_role() {
    let mut h = app(false);
    click(&mut h, "Menu");
    assert!(has(&h, "Ada"));
    assert!(has(&h, "@ada"));
    assert!(has(&h, "\u{2699} Settings") && has(&h, "\u{2753} Help"));
    assert!(has(&h, "\u{1f6aa} Log out"));
    assert!(!has(&h, "\u{1f6e1} Admin site"));
    assert!(!has(&h, "\u{2605} Admin"));
    // Not collapsed: Space is on the bar, not in the menu.
    assert!(!has(&h, "\u{1f310} Space Zones"));
    assert!(has(&h, "\u{25a4} Collapse toolbar tools into \u{2630}"));
    click(&mut h, "\u{25a4} Collapse toolbar tools into \u{2630}");
    assert!(h.state().menus.collapsed);
    assert!(has(&h, "\u{1f310} Space Zones"));
    assert!(has(&h, "\u{25a4} Expand toolbar show all buttons"));
    assert!(!has(&h, "\u{1f3a8} Assets Chars \u{b7} Furniture"));
}

#[test]
fn ui_30_an_admin_sees_the_admin_site_and_the_assets_row() {
    let mut h = app(true);
    h.state_mut().menus.collapsed = true;
    h.run();
    click(&mut h, "Menu");
    assert!(has(&h, "\u{2605} Admin"));
    assert!(has(&h, "\u{1f3a8} Assets Chars \u{b7} Furniture"));
    click(&mut h, "\u{1f6e1} Admin site");
    assert_eq!(take(&mut h), vec![Intent::OpenAdmin]);
    click(&mut h, "\u{1f6aa} Log out");
    assert_eq!(take(&mut h), vec![Intent::LogOut]);
}

#[test]
fn ui_31_zone_quick_travel_marks_here_and_goes() {
    let mut h = app(false);
    click(&mut h, "\u{1f6aa} Office \u{25be}");
    assert!(has(&h, "\u{1f6aa} Office \u{25cf} here"));
    assert!(has(&h, "\u{1f6aa} My Room Go"));
    click(&mut h, "\u{1f6aa} My Room Go");
    assert_eq!(take(&mut h), vec![Intent::GoToZone("mine".into())]);
    // Clicking the current zone does nothing.
    click(&mut h, "\u{1f6aa} Office \u{25cf} here");
    assert_eq!(take(&mut h), vec![]);
}

#[test]
fn ui_31_before_the_first_zone_list_the_button_says_zone() {
    let h = app_with(Scene::new("uponu"));
    assert!(has(&h, "\u{1f6aa} Zone \u{25be}"));
}

// ---------------------------------------------------------------------------------- space panel

#[test]
fn wire_52_opening_space_requests_the_zone_list() {
    let mut h = app(false);
    click(&mut h, "\u{1f310} Space");
    assert_eq!(sends(&take(&mut h)), vec![ClientMsg::RequestZones]);
    // Closing and opening again asks again; nothing else asks.
    click(&mut h, "\u{1f310} Space");
    assert_eq!(sends(&take(&mut h)), vec![]);
    click(&mut h, "\u{1f310} Space");
    assert_eq!(sends(&take(&mut h)), vec![ClientMsg::RequestZones]);
    click(&mut h, "\u{1f6aa} Office \u{25be}");
    assert_eq!(sends(&take(&mut h)), vec![]);
}

#[test]
fn ui_32_the_space_table_shows_controls_by_role() {
    // An ordinary signed-in viewer who owns `mine`.
    let mut h = app(false);
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    assert!(has(&h, "You: Ada"));
    assert!(has(&h, "My Room \u{1f510}"));
    assert!(has(&h, "mine \u{b7} \u{1f43e}1"));
    assert!(has(&h, "uponu \u{b7} \u{1f43e}all"));
    assert!(has(&h, "\u{25cf} here"));
    // Owner of `mine`: admins and settings, on that row only; no edit anywhere.
    assert_eq!(h.query_all_by_label("Zone admins").count(), 1);
    assert_eq!(h.query_all_by_label("Privacy & access").count(), 1);
    assert!(!has(&h, "Pets in this zone") && !has(&h, "\u{270e}") && !has(&h, "\u{2715}"));
    assert!(!has(&h, "Take ownership"));
    assert!(!has(&h, "\u{1f4cd} Set arrival point (this zone)"));
    assert_eq!(h.query_all_by_label("Go").count(), 2);
}

#[test]
fn ui_32_a_global_admin_edits_every_zone_and_takes_ownerless_ones() {
    let mut h = app(true);
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    assert!(has(&h, "You: \u{2605} Ada (admin)"));
    assert_eq!(h.query_all_by_label("Pets in this zone").count(), 3);
    assert_eq!(h.query_all_by_label("\u{270e}").count(), 3);
    // The default zone has no delete.
    assert_eq!(h.query_all_by_label("\u{2715}").count(), 2);
    assert_eq!(h.query_all_by_label("Zone admins").count(), 3);
    // Only the ownerless zone offers ownership.
    assert_eq!(h.query_all_by_label("Take ownership").count(), 1);
    assert!(has(&h, "\u{1f4cd} Set arrival point (this zone)"));
    click(&mut h, "Take ownership");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ZoneSetOwner {
            id: "uponu".into(),
            owner_id: Some("ada".into())
        }]
    );
}

#[test]
fn ui_32_a_zone_admin_edits_the_current_zone_only() {
    let mut h = app_with(scene_for(ident("ada", "Ada", false, true)));
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    assert_eq!(h.query_all_by_label("Pets in this zone").count(), 1);
    // The default zone: edit, but no delete.
    assert_eq!(h.query_all_by_label("\u{2715}").count(), 0);
    assert!(has(&h, "\u{1f4cd} Set arrival point (this zone)"));
}

#[test]
fn ui_32_the_arrival_point_button_arms_the_pick_and_closes_menus() {
    let mut h = app_with(scene_for(ident("ada", "Ada", false, true)));
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    click(&mut h, "\u{1f4cd} Set arrival point (this zone)");
    let out = take(&mut h);
    assert!(out.contains(&Intent::ArmArrivePick));
    assert!(out.contains(&Intent::Status(
        "Click a floor tile to set where players arrive in this zone.".into()
    )));
    assert_eq!(h.state().menus.open, Popover::None);
}

#[test]
fn ui_32_go_travels() {
    let mut h = app(false);
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    h.query_all_by_label("Go").next().unwrap().click();
    h.run();
    assert_eq!(take(&mut h), vec![Intent::GoToZone("mine".into())]);
}

#[test]
fn ui_33_delete_asks_first_and_sends_delete_zone() {
    let mut h = app(true);
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    h.query_all_by_label("\u{2715}").next().unwrap().click();
    h.run();
    assert!(has(&h, "Delete zone \"My Room\" and its layouts?"));
    // Cancel: nothing sent.
    click(&mut h, "Cancel");
    assert_eq!(sends(&take(&mut h)), vec![]);
    h.query_all_by_label("\u{2715}").next().unwrap().click();
    h.run();
    click(&mut h, "Delete");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::DeleteZone("mine".into())]
    );
}

#[test]
fn ui_33_rename_prompts_with_the_label_and_refuses_a_blank_name() {
    let mut h = app(true);
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    h.query_all_by_label("\u{270e}").next().unwrap().click();
    h.run();
    assert!(has(&h, "Rename zone \"Office\":"));
    // Confirm with the default value: an edit with the same label.
    click(&mut h, "OK");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::EditZone {
            id: "uponu".into(),
            label: Some("Office".into()),
            arrive: None
        }]
    );
}

// ------------------------------------------------------------------------------ zone settings

fn open_settings_dialog(h: &mut Harness<'_, App>) {
    click(h, "\u{1f310} Space");
    take(h);
    click(h, "Privacy & access");
    let out = take(h);
    assert_eq!(
        sends(&out),
        vec![
            ClientMsg::ZoneMembers("mine".into()),
            ClientMsg::RequestUserList
        ]
    );
    deliver(
        h,
        ServerMsg::UserList(json!({"users": [
            {"userId": "bob", "name": "Bob", "isAdmin": false},
            {"userId": "eve", "name": "Eve", "isAdmin": true},
        ]})),
    );
    let msg = ServerMsg::ZoneMembers(json!({
        "id": "mine",
        "owner": {"userId": "ada", "name": "Ada", "isAdmin": false},
        "admins": [{"userId": "zed", "name": "Zed", "isAdmin": true}],
        "acl": [{"userId": "bob", "name": "Bob", "isAdmin": false}],
    }));
    deliver(h, msg);
}

#[test]
fn ui_34_the_zone_settings_dialog_lists_who_has_access_and_toggles_privacy() {
    let mut h = app(false);
    open_settings_dialog(&mut h);
    assert!(has(&h, "Zone settings \u{2014} My Room"));
    assert!(has(&h, "\u{1f510} Private"));
    assert!(has(
        &h,
        "Only the access list above (plus the owner, zone-admins and global admins) may enter."
    ));
    assert!(has(&h, "Ada"));
    assert!(has(&h, "\u{2605} Zed"));
    assert!(has(&h, "\u{1f451} owner"));
    assert!(has(&h, "\u{1f6e0} zone-admin (edits the layout)"));
    assert!(has(&h, "\u{2713} access list"));
    // Optimistic privacy toggle.
    click(&mut h, "\u{1f510} Private");
    assert!(has(&h, "\u{1f513} Public"));
    assert!(has(&h, "Anyone can enter."));
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ZoneSetPrivate {
            id: "mine".into(),
            private: false
        }]
    );
}

#[test]
fn ui_34_remove_from_the_access_list_and_add_with_clean_name() {
    let mut h = app(false);
    open_settings_dialog(&mut h);
    click(&mut h, "Remove");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ZoneAclRemove {
            id: "mine".into(),
            user_id: "bob".into()
        }]
    );
    // The first `login id` input is the access list's.
    let mut inputs = h.query_all_by_label("login id");
    let first = inputs.next().unwrap();
    first.focus();
    drop(inputs);
    h.run();
    h.query_all_by_label("login id")
        .next()
        .unwrap()
        .type_text("  eve   ");
    h.run();
    click(&mut h, "Add to access list");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ZoneAclAdd {
            id: "mine".into(),
            user_id: "eve".into()
        }]
    );
}

#[test]
fn ui_34_invite_sends_and_reports_each_answer() {
    let mut h = app(false);
    open_settings_dialog(&mut h);
    let second = h.query_all_by_label("login id").nth(1).unwrap();
    second.focus();
    h.run();
    h.query_all_by_label("login id")
        .nth(1)
        .unwrap()
        .type_text("bob");
    h.run();
    click(&mut h, "Invite");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ZoneInvite {
            id: "mine".into(),
            user_id: "bob".into()
        }]
    );
    assert!(has(&h, "Inviting bob\u{2026}"));
    deliver(
        &mut h,
        ServerMsg::ZoneInviteSent(json!({"targetUserId": "bob"})),
    );
    assert!(has(&h, "Invite sent to bob."));
    deliver(
        &mut h,
        ServerMsg::ZoneInviteSent(json!({"error": "not online"})),
    );
    assert!(has(&h, "That user is not online right now."));
    deliver(
        &mut h,
        ServerMsg::ZoneInviteSent(json!({"error": "no such user"})),
    );
    assert!(has(&h, "Could not invite: no such user."));
}

#[test]
fn ui_34_the_entry_password_widget_is_pa_admins_and_its_calls_are_routed() {
    let mut h = app(false);
    open_settings_dialog(&mut h);
    assert!(has(&h, "\u{2014} not locked"));
    click(&mut h, "\u{1f511} Set new password\u{2026}");
    h.run();
    click(&mut h, "Set");
    let out = take(&mut h);
    let call = out
        .iter()
        .find_map(|i| match i {
            Intent::Admin(pa_admin::Intent::Admin(c)) => Some(c.clone()),
            _ => None,
        })
        .expect("an admin call");
    assert_eq!(call.method, "PUT");
    assert_eq!(call.path, "/admin/zone/mine/password");
    // The answer goes back to the widget that asked.
    let r = pa_net::routes::admin::ApiResult {
        ok: true,
        status: 200,
        data: Some(json!({"locked": true})),
        error: None,
    };
    assert!(h.state().menus.space.owns_call(call.id));
    h.state_mut().menus.on_admin_reply(call.id, &r);
    h.run();
    assert!(has(&h, "\u{1f512} locked"));
}

#[test]
fn ui_86_the_zone_admins_dialog_loads_through_pa_admin() {
    let mut h = app(true);
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    h.query_all_by_label("Zone admins").nth(1).unwrap().click();
    h.run();
    let out = take(&mut h);
    assert!(sends(&out).contains(&ClientMsg::RequestUserList));
    assert!(has(&h, "Zone admins \u{2014} My Room"));
    assert!(has(&h, "Zone admins may edit this zone's layout"));
    let call = out
        .iter()
        .find_map(|i| match i {
            Intent::Admin(pa_admin::Intent::Admin(c)) => Some(c.clone()),
            _ => None,
        })
        .expect("the list call");
    assert_eq!(call.path, "/admin/zone/mine/admins");
}

// ---------------------------------------------------------------------------------- invite flow

#[test]
fn ui_35_the_invitee_is_asked_and_the_answer_is_sent() {
    let mut h = app(false);
    let prompt = SceneIntent::Open(DialogRequest::InvitePrompt {
        zone_id: "mine".into(),
        zone_label: "My Room".into(),
        from_name: "Bob".into(),
    });
    assert!(deliver_intent(&mut h, prompt.clone()).is_some());
    assert!(has(
        &h,
        "Bob invites you into their zone \u{201c}My Room\u{201d}. Join now?"
    ));
    click(&mut h, "Join");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ZoneInviteRespond {
            zone_id: "mine".into(),
            accept: true
        }]
    );
    // Declining is also sent.
    deliver_intent(&mut h, prompt);
    click(&mut h, "Cancel");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::ZoneInviteRespond {
            zone_id: "mine".into(),
            accept: false
        }]
    );
}

#[test]
fn scene_17_the_server_prompt_and_acceptance_travel_through_the_scene() {
    let mut s = scene_for(ident("ada", "Ada", false, false));
    let i = s.on_message(ServerMsg::ZoneInvitePrompt(
        json!({"zoneId": "mine", "zoneLabel": "My Room", "fromName": "Bob"}),
    ));
    assert!(matches!(
        i.as_slice(),
        [SceneIntent::Open(DialogRequest::InvitePrompt { from_name, .. })] if from_name == "Bob"
    ));
    let go = s.on_message(ServerMsg::ZoneInviteAccepted("mine".into()));
    assert!(go.contains(&SceneIntent::Restart {
        zone: "mine".into(),
        arrive: true
    }));
}

// -------------------------------------------------------------------------------------- help

#[test]
fn ui_36_help_shows_every_section_and_row() {
    let mut h = app(false);
    click(&mut h, "Menu");
    click(&mut h, "\u{2753} Help");
    assert!(has(&h, "Controls"));
    assert!(has(&h, "MOVE & CAMERA"));
    assert!(has(&h, "W A S D / Arrows"));
    assert!(has(
        &h,
        "Toggle the performance overlay (FPS, frame time, textures)"
    ));
}

// ---------------------------------------------------------------------------------- settings

fn open_settings(h: &mut Harness<'_, App>) -> Vec<Intent> {
    click(h, "Menu");
    click(h, "\u{2699} Settings");
    take(h)
}

#[test]
fn ui_88_opening_settings_refetches_sso_and_totp_and_defaults_apply() {
    let mut h = app(false);
    let out = open_settings(&mut h);
    assert_eq!(
        out,
        vec![
            Intent::Account {
                method: "GET",
                path: "/auth/oauth/link/status".into(),
                body: None
            },
            Intent::Account {
                method: "GET",
                path: "/account/totp".into(),
                body: None
            },
        ]
    );
    // Defaults before settingsLoaded.
    let s = ViewerSettings::default();
    assert!(s.sound_enabled && s.camera_follow && !s.iframe_overlay && !s.always_show_labels);
    assert_eq!(s.warp_style, "matrix");
    assert_eq!(s.helmet, "");
    // Close and reopen: fetched again (once the first answers are in).
    ok_status(&mut h, json!({"enabled": false}), json!({"enabled": false}));
    click(&mut h, "Menu");
    take(&mut h);
    let out = open_settings(&mut h);
    assert_eq!(out.len(), 2);
    // An identity application while open coalesces with the requests in flight.
    let r = deliver_intent(&mut h, SceneIntent::IdentityApplied).unwrap();
    assert!(r.is_empty());
}

#[test]
fn ui_39_the_structure_of_the_panel_for_a_signed_in_user() {
    let mut h = app(true);
    open_settings(&mut h);
    for l in [
        "User ID",
        "\u{2605} Admin",
        "Display name",
        "New password",
        "Change password",
        "Agent token",
        "Copy",
        "Regenerate",
        "Your avatar",
        "\u{2728} Create",
        "\u{270f} Edit",
        "Save as template",
        "Start from a template",
        "Agents' avatar",
        "Sound notifications",
        "Volume",
        "Show player names",
        "Camera follows you",
        "Web pages open as an overlay",
        "How you arrive and leave",
        "Your helmet",
        "Shown on your avatar. Empty = your login id.",
        "Your agents authenticate with this token (--token); keep it secret.",
        "Pick a skin to keep your agents' look consistent.",
        "On: a window over the world. Off: a column beside it, and the world makes room.",
        "Everyone sees this one \u{2014} it plays on your avatar and on your agents.",
    ] {
        assert!(has(&h, l), "missing {l}");
    }
    // Edit and Save-as-template are disabled until the avatar art exists.
    assert!(
        h.get_by_label("\u{270f} Edit")
            .accesskit_node()
            .is_disabled()
    );
    // Not on the desktop: no updater, no change-server.
    assert!(!has(&h, "Check for updates") && !has(&h, "Change server"));
}

#[test]
fn ui_39_a_plain_user_has_no_save_as_template() {
    let mut h = app(false);
    open_settings(&mut h);
    assert!(!has(&h, "Save as template"));
    assert!(!has(&h, "\u{2605} Admin"));
}

#[test]
fn ui_40_the_name_field_is_not_overwritten_while_it_has_focus() {
    let mut h = app(false);
    open_settings(&mut h);
    let name = field(&h, "Display name").value();
    assert_eq!(name.as_deref(), Some("Ada"));
    field(&h, "Display name").focus();
    h.run();
    field(&h, "Display name").type_text("x");
    h.run();
    // A new identity arrives while typing.
    h.state_mut()
        .scene
        .on_message(ident("ada", "Server Name", false, false));
    h.run();
    assert_eq!(field(&h, "Display name").value().as_deref(), Some("Adax"));
}

#[test]
fn ui_41_the_display_name_is_trimmed_cut_and_sent_as_set_username() {
    let mut h = app(false);
    open_settings(&mut h);
    field(&h, "Display name").focus();
    h.run();
    field(&h, "Display name").type_text("   Grace  ");
    h.run();
    // Blur by pressing Enter.
    h.key_press(egui::Key::Enter);
    h.run();
    let out = take(&mut h);
    assert!(
        sends(&out).contains(&ClientMsg::SetUsername("Ada   Grace".into())),
        "{out:?}"
    );
}

#[test]
fn ui_42_a_short_password_is_refused_locally_and_a_long_one_is_sent() {
    let mut h = app(false);
    open_settings(&mut h);
    field(&h, "New password").focus();
    h.run();
    field(&h, "New password").type_text("12345");
    h.run();
    click(&mut h, "Change password");
    assert!(has(&h, "Password must be at least 6 characters."));
    assert_eq!(sends(&take(&mut h)), vec![]);
    click(&mut h, "OK");
    field(&h, "New password").focus();
    h.run();
    field(&h, "New password").type_text("6");
    h.run();
    click(&mut h, "Change password");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::SetPassword("123456".into())]
    );
    assert!(has(&h, "Password changed."));
    assert_eq!(field(&h, "New password").value().as_deref(), Some(""));
}

#[test]
fn ui_43_the_agent_token_copies_and_regeneration_asks_first() {
    let mut h = app(false);
    open_settings(&mut h);
    assert!(has(&h, "tok-secret"));
    click(&mut h, "Copy");
    assert_eq!(
        take(&mut h),
        vec![Intent::Kit(KitIntent::Copy("tok-secret".into()))]
    );
    click(&mut h, "Regenerate");
    assert!(has(
        &h,
        "Regenerate your agent token? The old one stops working."
    ));
    click(&mut h, "Cancel");
    assert_eq!(sends(&take(&mut h)), vec![]);
    click(&mut h, "Regenerate");
    h.query_all_by_label("Regenerate").last().unwrap().click();
    h.run();
    assert_eq!(sends(&take(&mut h)), vec![ClientMsg::RegenerateAgentToken]);
}

fn ok_status(h: &mut Harness<'_, App>, sso: Value, totp: Value) {
    let a = h.state_mut();
    let mut out = a.menus.on_account_reply("/auth/oauth/link/status", Ok(sso));
    out.extend(a.menus.on_account_reply("/account/totp", Ok(totp)));
    a.out.extend(out);
    h.run();
}

#[test]
fn ui_44_the_sso_block_is_hidden_until_a_provider_is_configured() {
    let mut h = app(false);
    open_settings(&mut h);
    assert!(!has(&h, "Zitadel: not connected"));
    ok_status(
        &mut h,
        json!({"enabled": false, "label": "Zitadel"}),
        json!({"enabled": false, "hasPassword": true}),
    );
    assert!(!has(&h, "Zitadel: not connected"));
    ok_status(
        &mut h,
        json!({"enabled": true, "label": "Zitadel", "linked": false, "canDisconnect": true}),
        json!({"enabled": false, "hasPassword": true}),
    );
    assert!(has(&h, "Zitadel: not connected"));
    assert!(has(&h, "Connect Zitadel"));
    assert!(has(
        &h,
        "Connect your Zitadel account and you can sign in with it instead of a password. Your avatar, agents and settings stay as they are."
    ));
}

#[test]
fn ui_44_connect_opens_the_browser_polls_and_cancel_stops() {
    let mut h = app(false);
    open_settings(&mut h);
    ok_status(
        &mut h,
        json!({"enabled": true, "label": "Zitadel", "linked": false, "canDisconnect": true}),
        json!({"enabled": false, "hasPassword": true}),
    );
    take(&mut h);
    click(&mut h, "Connect Zitadel");
    let out = take(&mut h);
    assert_eq!(
        out,
        vec![Intent::Account {
            method: "POST",
            path: "/auth/oauth/link/start".into(),
            body: None
        }]
    );
    let reply = h.state_mut().menus.on_account_reply(
        "/auth/oauth/link/start",
        Ok(json!({"authUrl": "https://idp.example/a", "deviceCode": "dc", "intervalSeconds": 0.2})),
    );
    assert_eq!(
        reply,
        vec![
            Intent::Kit(KitIntent::OpenLink("https://idp.example/a".into())),
            Intent::SsoPoll {
                device_code: "dc".into(),
                interval_ms: 1000,
                expires_ms: 600_000
            },
        ]
    );
    h.run();
    assert!(has(&h, "Zitadel: waiting for your browser\u{2026}"));
    assert!(has(
        &h,
        "Finish signing in to Zitadel in the tab that opened, then confirm the connection there."
    ));
    click(&mut h, "Cancel");
    assert_eq!(take(&mut h), vec![Intent::SsoCancel]);
    assert!(has(&h, "Zitadel: not connected"));
}

#[test]
fn ui_44_a_timed_out_link_returns_silently_and_a_refusal_alerts() {
    let mut h = app(false);
    open_settings(&mut h);
    ok_status(
        &mut h,
        json!({"enabled": true, "label": "Zitadel", "linked": false, "canDisconnect": true}),
        json!({"enabled": false, "hasPassword": true}),
    );
    click(&mut h, "Connect Zitadel");
    h.state_mut().menus.on_account_reply(
        "/auth/oauth/link/start",
        Ok(json!({"authUrl": "https://idp.example/a", "deviceCode": "dc"})),
    );
    h.run();
    let out = h
        .state_mut()
        .menus
        .on_sso_end(pa_ui_menus::SsoEnd::TimedOut);
    assert!(out.is_empty(), "no alert, no refetch");
    h.run();
    assert!(has(&h, "Zitadel: not connected"));
    // And a refusal alerts, then re-fetches.
    click(&mut h, "Connect Zitadel");
    h.state_mut().menus.on_account_reply(
        "/auth/oauth/link/start",
        Ok(json!({"authUrl": "https://idp.example/a", "deviceCode": "dc"})),
    );
    let out = h
        .state_mut()
        .menus
        .on_sso_end(pa_ui_menus::SsoEnd::Refused("Nope.".into()));
    assert_eq!(out.len(), 1);
    h.run();
    assert!(has(&h, "Nope."));
}

#[test]
fn ui_44_linked_disconnect_asks_and_respects_the_block() {
    let mut h = app(false);
    open_settings(&mut h);
    ok_status(
        &mut h,
        json!({"enabled": true, "label": "Zitadel", "linked": true, "canDisconnect": true}),
        json!({"enabled": false, "hasPassword": true}),
    );
    assert!(has(&h, "Zitadel: connected"));
    assert!(has(&h, "Signing in with Zitadel signs you in as ada."));
    take(&mut h);
    click(&mut h, "Disconnect");
    assert!(has(
        &h,
        "Disconnect Zitadel from this account? You will sign in with your password again."
    ));
    h.query_all_by_label("Disconnect").last().unwrap().click();
    h.run();
    assert_eq!(
        take(&mut h),
        vec![Intent::Account {
            method: "POST",
            path: "/auth/oauth/link/disconnect".into(),
            body: None
        }]
    );
    // Blocked: the button is disabled and the server's reason is the hint.
    ok_status(
        &mut h,
        json!({"enabled": true, "label": "Zitadel", "linked": true, "canDisconnect": false,
               "disconnectBlockedReason": "It is your only way in."}),
        json!({"enabled": false, "hasPassword": true}),
    );
    assert!(h.get_by_label("Disconnect").accesskit_node().is_disabled());
    assert!(has(&h, "It is your only way in."));
}

#[test]
fn ui_44_a_failed_disconnect_alerts_with_the_servers_words_then_refetches() {
    let mut h = app(false);
    open_settings(&mut h);
    h.state_mut()
        .menus
        .on_account_reply("/auth/oauth/link/status", Ok(json!({"enabled": true})));
    let out = h.state_mut().menus.on_account_reply(
        "/auth/oauth/link/disconnect",
        Err(NetError::Status {
            status: 409,
            reason: "Cannot do that.".into(),
        }),
    );
    assert_eq!(out.len(), 1);
    h.run();
    assert!(has(&h, "Cannot do that."));
}

#[test]
fn ui_45_the_totp_block_states_and_hints() {
    let mut h = app(false);
    open_settings(&mut h);
    // A failed call hides the block.
    h.state_mut()
        .menus
        .on_account_reply("/account/totp", Err(NetError::Unauthorized));
    h.run();
    assert!(!has(&h, "Two-factor sign-in: off"));
    ok_status(
        &mut h,
        json!({"enabled": false}),
        json!({"enabled": false, "hasPassword": false}),
    );
    assert!(has(&h, "Two-factor sign-in: off"));
    assert!(h.get_by_label("Set up").accesskit_node().is_disabled());
    assert!(has(
        &h,
        "Set a password first \u{2014} two-factor protects signing in with it. Single sign-on uses your provider\u{2019}s own."
    ));
    ok_status(
        &mut h,
        json!({"enabled": false}),
        json!({"enabled": false, "hasPassword": true}),
    );
    assert!(!h.get_by_label("Set up").accesskit_node().is_disabled());
    ok_status(
        &mut h,
        json!({"enabled": false}),
        json!({"enabled": true, "hasPassword": true, "recoveryCodesLeft": 1}),
    );
    assert!(has(&h, "Two-factor sign-in: on"));
    assert!(has(
        &h,
        "Signing in with your password also asks for a code from your authenticator app. 1 recovery code left."
    ));
    assert!(has(&h, "New recovery codes") && has(&h, "Turn off") && !has(&h, "Set up"));
    ok_status(
        &mut h,
        json!({"enabled": false}),
        json!({"enabled": true, "hasPassword": true, "recoveryCodesLeft": 8}),
    );
    assert!(has(
        &h,
        "Signing in with your password also asks for a code from your authenticator app. 8 recovery codes left."
    ));
}

#[test]
fn ui_45_setup_scans_a_qr_confirms_with_code_and_password_and_shows_codes_once() {
    let mut h = app(false);
    open_settings(&mut h);
    ok_status(
        &mut h,
        json!({"enabled": false}),
        json!({"enabled": false, "hasPassword": true}),
    );
    take(&mut h);
    click(&mut h, "Set up");
    let out = take(&mut h);
    assert_eq!(
        out,
        vec![Intent::Account {
            method: "POST",
            path: "/account/totp/setup".into(),
            body: Some(json!({}))
        }]
    );
    h.state_mut().menus.on_account_reply(
        "/account/totp/setup",
        Ok(json!({"secret": "JBSWY3DPEHPK3PXP", "qrSvg": "<svg/>",
                  "uri": "otpauth://totp/Pixel:ada?secret=JBSWY3DPEHPK3PXP&issuer=Pixel"})),
    );
    h.run();
    assert!(has(
        &h,
        "Scan this with your authenticator app (or type the key below it), then enter the 6-digit code it shows and your password."
    ));
    assert!(has(&h, "QR code for your authenticator app"));
    assert!(has(&h, "JBSW Y3DP EHPK 3PXP"));
    assert!(has(&h, "Turn on"));
    // Wrong code: the dialog reopens with the server's words.
    h.get_by_label("Code").focus();
    h.run();
    h.get_by_label("Code").type_text("123456");
    h.get_by_label("Password").focus();
    h.run();
    h.get_by_label("Password").type_text("hunter22");
    h.run();
    click(&mut h, "Turn on");
    let out = take(&mut h);
    assert_eq!(
        out,
        vec![Intent::Account {
            method: "POST",
            path: "/account/totp/enable".into(),
            body: Some(json!({"code": "123456", "password": "hunter22"}))
        }]
    );
    h.state_mut().menus.on_account_reply(
        "/account/totp/enable",
        Err(NetError::Status {
            status: 400,
            reason: "Wrong code.".into(),
        }),
    );
    h.run();
    assert!(has(&h, "Wrong code."));
    assert!(has(&h, "JBSW Y3DP EHPK 3PXP"), "the QR stays for the retry");
    // Cancel: the enrolment is cancelled on the server.
    click(&mut h, "Cancel");
    let out = take(&mut h);
    assert_eq!(
        out,
        vec![Intent::Account {
            method: "POST",
            path: "/account/totp/cancel".into(),
            body: Some(json!({}))
        }]
    );
    // A successful enable shows the recovery codes, then re-fetches the state.
    h.state_mut().menus.on_account_reply(
        "/account/totp/enable",
        Ok(json!({"recoveryCodes": ["aaaa-bbbb", "cccc-dddd"]})),
    );
    h.run();
    assert!(has(&h, "Close"));
    h.get_by_label_contains("Your recovery codes").click();
    h.run();
    click(&mut h, "Copy and close");
    assert_eq!(
        take(&mut h)
            .into_iter()
            .filter(|i| matches!(i, Intent::Kit(_)))
            .collect::<Vec<_>>(),
        vec![Intent::Kit(KitIntent::Copy("aaaa-bbbb\ncccc-dddd".into()))]
    );
}

#[test]
fn ui_45_a_setup_that_cannot_start_alerts_with_the_servers_text_or_the_fallback() {
    let mut h = app(false);
    open_settings(&mut h);
    h.state_mut().menus.on_account_reply(
        "/account/totp/setup",
        Err(NetError::Status {
            status: 409,
            reason: "Already enrolled.".into(),
        }),
    );
    h.run();
    assert!(has(&h, "Already enrolled."));
    click(&mut h, "OK");
    h.state_mut()
        .menus
        .on_account_reply("/account/totp/setup", Ok(json!({"secret": "X"})));
    h.run();
    assert!(has(&h, "Could not start the setup."));
    click(&mut h, "OK");
    h.state_mut().menus.on_account_reply(
        "/account/totp/setup",
        Err(NetError::Transport("refused".into())),
    );
    h.run();
    assert!(has(&h, "Could not reach the server \u{2014} try again."));
}

#[test]
fn ui_45_turn_off_and_new_codes_ask_for_code_and_password() {
    let mut h = app(false);
    open_settings(&mut h);
    ok_status(
        &mut h,
        json!({"enabled": false}),
        json!({"enabled": true, "hasPassword": true, "recoveryCodesLeft": 3}),
    );
    take(&mut h);
    click(&mut h, "Turn off");
    assert!(has(
        &h,
        "Turn off two-factor sign-in? Your password alone will sign you in again."
    ));
    h.get_by_label("Code").focus();
    h.run();
    h.get_by_label("Code").type_text("654321");
    h.get_by_label("Password").focus();
    h.run();
    h.get_by_label("Password").type_text("pw");
    h.run();
    h.query_all_by_label("Turn off").last().unwrap().click();
    h.run();
    assert_eq!(
        take(&mut h),
        vec![Intent::Account {
            method: "POST",
            path: "/account/totp/disable".into(),
            body: Some(json!({"code": "654321", "password": "pw"}))
        }]
    );
    // The failure reopens the form with its error; the default text is the fallback.
    h.state_mut().menus.on_account_reply(
        "/account/totp/disable",
        Err(NetError::Status {
            status: 400,
            reason: String::new(),
        }),
    );
    h.run();
    assert!(has(&h, "That did not work \u{2014} try again."));
    click(&mut h, "Cancel");
    take(&mut h);
    click(&mut h, "New recovery codes");
    assert!(has(
        &h,
        "Replace your recovery codes? The old ones stop working."
    ));
    assert!(has(&h, "Replace"));
}

// ------------------------------------------------------------------------------ toggles etc.

#[test]
fn ui_48_the_toggles_send_their_messages() {
    let mut h = app(false);
    open_settings(&mut h);
    click(&mut h, "Sound notifications");
    click(&mut h, "Show player names");
    click(&mut h, "Camera follows you");
    click(&mut h, "Web pages open as an overlay");
    let out = take(&mut h);
    assert_eq!(
        out,
        vec![
            Intent::Send(ClientMsg::SetSoundEnabled(false)),
            Intent::Send(ClientMsg::SetAlwaysShowLabels(true)),
            Intent::CameraFollow(false),
            Intent::Send(ClientMsg::SetIframeOverlay(true)),
        ]
    );
    // And back: the checkboxes show what was just chosen.
    click(&mut h, "Sound notifications");
    assert_eq!(
        take(&mut h),
        vec![Intent::Send(ClientMsg::SetSoundEnabled(true))]
    );
}

#[test]
fn ui_48_settings_loaded_is_shown() {
    let mut h = app(false);
    h.state_mut()
        .scene
        .on_message(ServerMsg::SettingsLoaded(ViewerSettings {
            sound_enabled: false,
            always_show_labels: true,
            alert_volume: 0.4,
            camera_follow: false,
            iframe_overlay: true,
            warp_style: "beam".into(),
            helmet: "moss-stripe".into(),
            kart_spec: "balanced".into(),
        }));
    open_settings(&mut h);
    let checked = |h: &Harness<'_, App>, l: &str| {
        h.get_by_label(l).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    assert!(!checked(&h, "Sound notifications"));
    assert!(checked(&h, "Show player names"));
    assert!(!checked(&h, "Camera follows you"));
    assert!(checked(&h, "Web pages open as an overlay"));
}

#[test]
fn ui_49_warp_styles_in_order_and_a_click_sends_the_id() {
    let mut h = app(false);
    open_settings(&mut h);
    let labels: Vec<&str> = pa_ui_menus::warp_choices()
        .iter()
        .map(|s| s.label)
        .collect();
    assert_eq!(
        labels,
        ["Matrix", "Beam", "Phoenix", "Implosion", "Smoke", "Fold"]
    );
    for l in &labels {
        assert!(has(&h, l));
    }
    click(&mut h, "Implosion");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::SetWarpStyle("implode".into())]
    );
}

#[test]
fn ui_50_the_helmet_picker_has_one_plus_sixty_swatches_and_sends_the_id() {
    let mut h = app(false);
    open_settings(&mut h);
    assert!(has(&h, "Your own colours"));
    assert!(has(&h, "Cherry twin stripe"));
    let total = pa_shared::race::helmets().len();
    assert_eq!(total, 60);
    let mut n = 0;
    for hm in pa_shared::race::helmets() {
        if has(&h, &hm.label) {
            n += 1;
        }
    }
    assert_eq!(n, 60);
    click(&mut h, "Midnight spots");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::SetHelmet("midnight-spots".into())]
    );
    click(&mut h, "Your own colours");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::SetHelmet(String::new())]
    );
}

#[test]
fn wire_33_skins_and_templates_send_their_messages() {
    let mut h = app(false);
    open_settings(&mut h);
    // The template rows both offer the gallery's skins by name.
    assert!(h.query_all_by_label("Nora").count() >= 2);
    h.query_all_by_label("Nora").next().unwrap().click();
    h.run();
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::AvatarFromTemplate("char_0".into())]
    );
    // The agents' row: the random tile first, then a pinned skin with the viewer's name.
    click(&mut h, "Default (random skin)");
    let out = take(&mut h);
    assert_eq!(out[0], Intent::RememberSkin(None));
    assert_eq!(
        out[1],
        Intent::Send(ClientMsg::SetCharacter {
            skin: String::new(),
            name: Some("Ada".into())
        })
    );
    h.query_all_by_label("Ida").last().unwrap().click();
    h.run();
    let out = take(&mut h);
    assert_eq!(out[0], Intent::RememberSkin(Some("char_1".into())));
    assert_eq!(
        out[1],
        Intent::Send(ClientMsg::SetCharacter {
            skin: "char_1".into(),
            name: Some("Ada".into())
        })
    );
}

#[test]
fn ui_39_save_as_template_prompts_and_sends_the_name() {
    let mut s = scene_for(ident("ada", "Ada", true, false));
    // The viewer's own avatar exists.
    s.on_message(ServerMsg::PlayerAvatar(json!({"id": "pa:ada", "data": {"name": "Ada", "url": "/art/avatar/ada?v=1", "artFrame": {"w": 16, "h": 32}}})));
    s.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
        user_id: "ada".into(),
        username: "Ada".into(),
        is_admin: true,
        player_skin: Some("pa:ada".into()),
        ..ViewerIdentity::default()
    }));
    let mut h = app_with(s);
    open_settings(&mut h);
    assert!(
        !h.get_by_label("\u{270f} Edit")
            .accesskit_node()
            .is_disabled()
    );
    click(&mut h, "Save as template");
    assert!(has(&h, "Name for the new template:"));
    assert!(has(&h, "Save"));
    click(&mut h, "Save");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::AvatarToTemplate("Ada".into())]
    );
    // Create and Edit close the menus and ask the app.
    click(&mut h, "\u{270f} Edit");
    assert!(take(&mut h).contains(&Intent::OpenAvatarEditor));
    assert_eq!(h.state().menus.open, Popover::None);
}

// ------------------------------------------------------------------------------------ updates

fn desktop_settings<'a>() -> Harness<'a, App> {
    let mut h = app(false);
    h.state_mut().menus.bar.desktop = true;
    h.run();
    open_settings(&mut h);
    h
}

#[test]
fn ui_84_the_update_flow_strings() {
    let mut h = desktop_settings();
    assert!(has(&h, "Check for updates") && has(&h, "Change server"));
    click(&mut h, "Check for updates");
    assert_eq!(take(&mut h), vec![Intent::CheckUpdates]);
    // Busy: the button says so and is disabled (the in-flight guard).
    assert!(has(&h, "Checking\u{2026}"));
    assert!(
        h.get_by_label("Checking\u{2026}")
            .accesskit_node()
            .is_disabled()
    );
    let m = &mut h.state_mut().menus;
    assert!(
        m.on_update_event(pa_ui_menus::UpdateEvent::UpToDate("1.2.3".into()))
            .is_empty()
    );
    h.run();
    assert!(has(&h, "You are up to date (published: 1.2.3)."));
    assert!(has(&h, "Check for updates"));
    for (ev, text) in [
        (
            pa_ui_menus::UpdateEvent::Unsupported("sandbox".into()),
            "Self-update is not available here: sandbox.",
        ),
        (
            pa_ui_menus::UpdateEvent::Error("boom".into()),
            "Update check failed: boom",
        ),
        (
            pa_ui_menus::UpdateEvent::NoUpdater,
            "This build cannot self-update yet \u{2014} update it by hand once, from the release page.",
        ),
        (pa_ui_menus::UpdateEvent::Failed("oops".into()), "oops"),
    ] {
        click(&mut h, "Check for updates");
        take(&mut h);
        h.state_mut().menus.on_update_event(ev);
        h.run();
        assert!(has(&h, text), "{text}");
    }
}

#[test]
fn ui_84_available_asks_then_downloads_and_installs() {
    let mut h = desktop_settings();
    click(&mut h, "Check for updates");
    take(&mut h);
    h.state_mut()
        .menus
        .on_update_event(pa_ui_menus::UpdateEvent::Available("2.0.0".into()));
    h.run();
    assert!(has(
        &h,
        "Update to 2.0.0? The app downloads the update and restarts."
    ));
    click(&mut h, "Update and restart");
    assert_eq!(take(&mut h), vec![Intent::DownloadUpdate]);
    assert!(has(&h, "Downloading\u{2026}"));
    h.state_mut()
        .menus
        .on_update_event(pa_ui_menus::UpdateEvent::Progress(41.6));
    h.run();
    assert!(has(&h, "Downloading\u{2026} 42 %"));
    let i = h
        .state_mut()
        .menus
        .on_update_event(pa_ui_menus::UpdateEvent::Downloaded {
            ok: true,
            error: None,
        });
    assert_eq!(i, vec![Intent::InstallUpdate]);
    h.run();
    assert!(has(&h, "Restarting\u{2026}"));
    assert!(has(
        &h,
        "Installing 2.0.0 \u{2014} the app restarts itself."
    ));
}

#[test]
fn ui_84_declining_and_a_failed_download() {
    let mut h = desktop_settings();
    click(&mut h, "Check for updates");
    take(&mut h);
    h.state_mut()
        .menus
        .on_update_event(pa_ui_menus::UpdateEvent::Available("2.0.0".into()));
    h.run();
    click(&mut h, "Cancel");
    h.run();
    assert!(has(&h, "Check for updates"), "reset silently");
    click(&mut h, "Check for updates");
    take(&mut h);
    h.state_mut()
        .menus
        .on_update_event(pa_ui_menus::UpdateEvent::Available("2.0.0".into()));
    h.run();
    click(&mut h, "Update and restart");
    take(&mut h);
    h.state_mut()
        .menus
        .on_update_event(pa_ui_menus::UpdateEvent::Downloaded {
            ok: false,
            error: None,
        });
    h.run();
    assert!(has(&h, "Download failed: unknown error"));
}

#[test]
fn ui_84_change_server_confirms_first() {
    let mut h = desktop_settings();
    click(&mut h, "Change server");
    assert!(has(
        &h,
        "Disconnect and connect to a different server? You will need to sign in again."
    ));
    click(&mut h, "Cancel");
    assert_eq!(take(&mut h), vec![]);
    click(&mut h, "Change server");
    h.query_all_by_role_and_label(egui::accesskit::Role::Button, "Change server")
        .last()
        .unwrap()
        .click();
    h.run();
    assert_eq!(take(&mut h), vec![Intent::ChangeServer]);
}

// --------------------------------------------------------------------------------- pets editor

#[test]
fn ui_82_the_pets_editor_sends_the_enabled_slots_or_null_when_all() {
    let mut h = app(true);
    click(&mut h, "\u{1f310} Space");
    take(&mut h);
    // `mine` lists only dog_0.
    h.query_all_by_label("Pets in this zone")
        .nth(1)
        .unwrap()
        .click();
    h.run();
    assert!(has(&h, "\u{1f43e} pets \u{2014} My Room"));
    for n in ["Emma", "DackelPomm", "Loui", "Daisy", "Rudi", "Frieda"] {
        assert!(has(&h, n), "{n}");
    }
    assert_eq!(
        h.get_by_label("Emma").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    assert_eq!(
        h.get_by_label("Loui").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
    click(&mut h, "Loui");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::SetZonePets {
            id: "mine".into(),
            pets: Some(vec!["dog_0".into(), "cat_0".into()])
        }]
    );
    click(&mut h, "All");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::SetZonePets {
            id: "mine".into(),
            pets: None
        }]
    );
    click(&mut h, "None");
    assert_eq!(
        sends(&take(&mut h)),
        vec![ClientMsg::SetZonePets {
            id: "mine".into(),
            pets: Some(vec![])
        }]
    );
    // Close sends nothing; the card is not modal, so the bar still works under it.
    h.query_all_by_label("Close").last().unwrap().click();
    h.run();
    assert_eq!(sends(&take(&mut h)), vec![]);
    assert!(!has(&h, "\u{1f43e} pets \u{2014} My Room"));
}

#[test]
fn ui_82_a_press_inside_the_card_does_not_close_the_popover() {
    let mut h = app(true);
    click(&mut h, "\u{1f310} Space");
    h.query_all_by_label("Pets in this zone")
        .next()
        .unwrap()
        .click();
    h.run();
    click(&mut h, "Loui");
    assert_eq!(h.state().menus.open, Popover::Space);
}

// -------------------------------------------------------------------------- autocomplete (85)

#[test]
fn ui_85_the_user_list_feeds_the_suggestions_with_a_star_for_admins() {
    let mut h = app(false);
    open_settings_dialog(&mut h);
    let second = h.query_all_by_label("login id").nth(1).unwrap();
    second.focus();
    h.run();
    h.run();
    assert!(has(&h, "Bob (bob)"));
    assert!(has(&h, "\u{2605} Eve (eve)"));
    h.get_by_label("Bob (bob)").click();
    h.run();
    assert_eq!(
        h.query_all_by_label("login id")
            .nth(1)
            .unwrap()
            .value()
            .as_deref(),
        Some("bob")
    );
}
