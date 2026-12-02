//! A rig that drives the overlay in a headless egui harness against an in-memory stand-in for the
//! admin routes, and records the requests it issued in order.
#![allow(dead_code, missing_docs)]

use std::cell::RefCell;

use egui_kittest::Harness;
use pa_admin::{AdminCall, AdminOverlay, AdminState, Intent};
use pa_kit::testing::harness_state;
use pa_net::routes::admin::ApiResult;
use serde_json::{Value, json};

pub struct Rig {
    pub st: AdminState,
    pub pending: Vec<Intent>,
}

pub type Req = (String, String, Option<Value>);

pub fn ok(v: Value) -> ApiResult {
    ApiResult {
        ok: true,
        status: 200,
        data: Some(v),
        error: None,
    }
}

pub fn err(status: u16, e: &str) -> ApiResult {
    ApiResult {
        ok: false,
        status,
        data: Some(json!({"error": e})),
        error: Some(e.to_owned()),
    }
}

/// What the app does: show the overlay, queue its intents.
pub fn harness() -> Harness<'static, Rig> {
    // The tab choice persists for the process (EDITORS-02), and tests share a process.
    let mut st = AdminState::new("https://pixel.example.com");
    st.tab = pa_admin::Tab::Users;
    harness_with(st)
}

pub fn harness_with(st: AdminState) -> Harness<'static, Rig> {
    let mut h = harness_state(
        (1400.0, 1000.0),
        Rig {
            st,
            pending: Vec::new(),
        },
        |ui, rig| {
            let i = AdminOverlay::show(ui.ctx(), &mut rig.st);
            rig.pending.extend(i);
        },
    );
    h.run();
    h
}

/// Answers every queued admin call through `server` (feeding replies back, then running the frame so
/// follow-up calls are issued) until nothing is left. Returns the requests in order.
pub fn pump(h: &mut Harness<'static, Rig>, server: &dyn Fn(&AdminCall) -> ApiResult) -> Vec<Req> {
    let mut seen: Vec<Req> = Vec::new();
    for _ in 0..30 {
        h.run();
        let batch: Vec<Intent> = std::mem::take(&mut h.state_mut().pending);
        let mut any = false;
        for i in batch {
            match i {
                Intent::Admin(c) => {
                    any = true;
                    seen.push((c.method.to_owned(), c.path.clone(), c.body.clone()));
                    let r = server(&c);
                    let follow = h.state_mut().st.on_reply(c.id, r);
                    h.state_mut().pending.extend(follow);
                }
                other => h.state_mut().pending.push(other),
            }
        }
        if !any {
            break;
        }
    }
    h.run();
    seen
}

/// Non-admin intents the rig collected (Close, SignOut, Kit...).
pub fn others(h: &mut Harness<'static, Rig>) -> Vec<Intent> {
    std::mem::take(&mut h.state_mut().pending)
}

pub struct Mock {
    pub users: RefCell<Vec<Value>>,
    pub zones: RefCell<Vec<Value>>,
}

pub fn user(id: &str, role: &str, totp: bool, disabled: bool) -> Value {
    json!({"userId": id, "username": id.to_uppercase(), "role": role, "hasPassword": true, "disabled": disabled, "totp": totp})
}

pub fn zone(id: &str, label: &str, owner: Option<&str>, private: bool, locked: bool) -> Value {
    json!({"id": id, "label": label, "locked": locked, "ownerId": owner, "ownerName": owner.map(str::to_uppercase), "private": private})
}

impl Mock {
    pub fn new() -> Mock {
        Mock {
            users: RefCell::new(vec![
                user("root", "admin", false, false),
                user("kate", "user", true, false),
                user("bob", "user", false, true),
            ]),
            zones: RefCell::new(vec![
                zone("uponu", "Uponu", Some("root"), false, false),
                zone("vault", "Vault", None, true, true),
            ]),
        }
    }

    pub fn serve(&self, c: &AdminCall) -> ApiResult {
        let p = c.path.as_str();
        match (c.method, p) {
            ("GET", "/admin/whoami") => ok(json!({"userId": "root", "name": "ROOT"})),
            ("GET", "/admin/users") => ok(json!({"users": *self.users.borrow()})),
            ("GET", "/admin/zones") => ok(json!({"zones": *self.zones.borrow()})),
            ("GET", "/admin/meeting-rooms") => ok(json!({"rooms": [{
                "slug": "a b", "ownerId": "kate", "ownerName": "KATE", "label": "Standup",
                "createdAt": 1_700_000_000_000_i64, "expiresAt": 1_700_003_600_000_i64,
                "hasPassword": true, "expired": false, "ownerDisabled": false}]})),
            ("GET", "/arcade/catalog") => ok(json!({"games": [
                {"id": "doom", "title": "Doom"}, {"id": "keen", "title": "Keen"}, {"id": "wolf", "title": "Wolf3D"}]})),
            ("GET", "/admin/arcade/default-games") => ok(json!({"gameIds": ["doom", "keen"]})),
            ("PUT", "/admin/arcade/default-games") => {
                ok(json!({"ok": true, "gameIds": c.body.as_ref().unwrap()["gameIds"]}))
            }
            ("GET", "/admin/talking-quotes") => ok(
                json!({"text": "# hi\nOne.\nTwo.", "count": 2, "maxQuoteLength": 120, "maxTextLength": 65536}),
            ),
            ("PUT", "/admin/talking-quotes") => {
                let t = c.body.as_ref().unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .replace('\r', "");
                ok(json!({"text": t, "count": 3}))
            }
            ("GET", "/admin/oidc") => ok(oidc_payload()),
            ("PUT", "/admin/oidc") => {
                let b = c.body.as_ref().unwrap();
                if b.get("issuer").and_then(Value::as_str) == Some("http://bad") {
                    return ApiResult {
                        ok: false,
                        status: 400,
                        data: Some(json!({"error": "issuer must be https", "field": "issuer"})),
                        error: Some("issuer must be https".into()),
                    };
                }
                ok(
                    json!({"ok": true, "presentation": {"label": "Corp", "showButton": true, "autoRedirect": false}, "configured": true, "secretActive": false}),
                )
            }
            ("POST", "/admin/users") => ok(
                json!({"ok": true, "user": user(c.body.as_ref().unwrap()["loginId"].as_str().unwrap(), "user", false, false)}),
            ),
            ("PATCH", _) => {
                let id = p.rsplit('/').next().unwrap();
                let b = c.body.as_ref().unwrap();
                if b.get("password")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.chars().count() < 6)
                {
                    return err(400, "weak password");
                }
                let role = b.get("role").and_then(Value::as_str).unwrap_or("user");
                ok(json!({"ok": true, "user": user(id, role, false, false)}))
            }
            ("DELETE", _) if p.starts_with("/admin/users/") => {
                if p.ends_with("/root") {
                    err(409, "cannot delete yourself")
                } else {
                    ok(json!({"ok": true}))
                }
            }
            ("PUT", _) if p.ends_with("/owner") => ok(
                json!({"ok": true, "ownerId": c.body.as_ref().unwrap()["ownerId"], "ownerName": "KATE"}),
            ),
            ("PUT", _) if p.ends_with("/private") => {
                ok(json!({"ok": true, "private": c.body.as_ref().unwrap()["private"]}))
            }
            ("PUT", _) if p.ends_with("/password") => {
                ok(json!({"ok": true, "locked": c.body.as_ref().unwrap()["password"] != ""}))
            }
            ("GET", _) if p.ends_with("/members") => ok(
                json!({"owner": {"userId": "root", "name": "ROOT", "isAdmin": true},
                "admins": [], "acl": [{"userId": "kate", "name": "KATE", "isAdmin": false}]}),
            ),
            ("GET", _) if p.ends_with("/admins") => {
                ok(json!({"admins": [{"userId": "kate", "name": "KATE", "isAdmin": false}]}))
            }
            ("GET", _) if p.ends_with("/arcade-cabinets") => ok(json!({"cabinets": [
                {"key": "3,4", "name": "Corner", "override": null, "effective": ["doom", "keen"]},
                {"key": "5,6", "name": null, "override": ["wolf"], "effective": ["wolf"]}]})),
            ("PUT", _) if p.ends_with("/arcade-cabinet") => {
                let b = c.body.as_ref().unwrap();
                let eff = if b["gameIds"].is_null() {
                    json!(["doom", "keen"])
                } else {
                    b["gameIds"].clone()
                };
                ok(json!({"ok": true, "effective": eff}))
            }
            ("POST" | "DELETE", _) => ok(json!({"ok": true})),
            other => panic!("the mock has no route for {other:?}"),
        }
    }
}

pub fn oidc_payload() -> Value {
    json!({
        "configured": false,
        "presentation": {"label": null, "showButton": true, "autoRedirect": false},
        "maxLabelLength": 32, "callbackPath": "/auth/oauth/callback",
        "connection": {
            "issuer": {"value": "https://env.example", "override": "", "env": "https://env.example", "source": "env"},
            "clientId": {"value": "abc", "override": "mine", "env": "env-id", "source": "admin"},
            "redirectUri": {"value": "", "override": "", "env": "", "source": "unset"},
            "scopes": {"value": "", "override": "", "env": "", "source": "unset"},
            "adminRole": {"value": "", "override": "", "env": "", "source": "unset"}
        },
        "secret": {"configured": true, "active": false},
        "environment": {"envLabel": "Zitadel", "rolesClaim": "urn:roles", "claimExisting": true, "endSession": false}
    })
}

pub fn paths(reqs: &[Req]) -> Vec<String> {
    reqs.iter().map(|(m, p, _)| format!("{m} {p}")).collect()
}

/// Scrolls the node into view (the overlay body scrolls), then clicks it.
pub fn click_label(h: &mut Harness<'static, Rig>, label: &str) {
    egui_kittest::kittest::Queryable::get_by_label(&*h, label).scroll_to_me();
    h.run();
    egui_kittest::kittest::Queryable::get_by_label(&*h, label).click();
    h.run();
}

/// The same for the `n`-th button of that name (document order).
pub fn click_button(h: &mut Harness<'static, Rig>, label: &str, n: usize) {
    use egui_kittest::kittest::Queryable;
    h.get_all_by_role_and_label(egui::Role::Button, label)
        .nth(n)
        .unwrap()
        .scroll_to_me();
    h.run();
    h.get_all_by_role_and_label(egui::Role::Button, label)
        .nth(n)
        .unwrap()
        .click();
    h.run();
}

/// Clicks the tick box of that name (a game in a list of the original's checkboxes).
pub fn click_tick(h: &mut Harness<'static, Rig>, label: &str) {
    use egui_kittest::kittest::Queryable;
    h.get_by_role_and_label(egui::Role::CheckBox, label)
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(egui::Role::CheckBox, label).click();
    h.run();
}
