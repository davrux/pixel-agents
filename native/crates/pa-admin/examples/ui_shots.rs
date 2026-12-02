//! Pictures of this crate's surfaces (the admin overlay: every tab, a zone's detail panel, the
//! owner menu and the dialogs above it) for `native/scripts/ui-compare.sh`, which sets them beside
//! the original client's (`native/tools/ui-compare/shots/admin.mts`).
//!
//!   cargo run -p pa-admin --example ui_shots -- <out-dir> [shot ...]
//!
//! Every surface is drawn by `AdminOverlay::show`, the function the application calls, over state
//! the stand-in server below answers with: the same rows `ADMIN_STUB` of the reference shots
//! answers with. No window is opened and no server is contacted.

use std::path::Path;

use pa_admin::{AdminCall, AdminOverlay, AdminState, Intent, Tab};
use pa_kit::testing::{Cut, picture, run_pictures};
use pa_net::routes::admin::ApiResult;
use serde_json::{Value, json};

/// The overlay is a `<dialog>` of `min(64rem, 94vw)` by `min(90vh, 50rem)`, centred in the window.
const OVERLAY: Cut = Cut::LikeReferenceAt(160.0, 45.0);

fn ok(v: Value) -> ApiResult {
    ApiResult {
        ok: true,
        status: 200,
        data: Some(v),
        error: None,
    }
}

fn user(id: &str, name: &str, role: &str, has_password: bool, disabled: bool, totp: bool) -> Value {
    json!({"userId": id, "username": name, "role": role, "hasPassword": has_password,
        "disabled": disabled, "totp": totp})
}

/// The answers of `ADMIN_STUB` in `shots/admin.mts`.
fn serve(c: &AdminCall, oidc_configured: bool) -> ApiResult {
    let p = c.path.as_str();
    let games = json!([
        {"id": "doom", "title": "Doom"}, {"id": "keen", "title": "Commander Keen"},
        {"id": "wolf", "title": "Wolfenstein 3D"}
    ]);
    ok(match (c.method, p) {
        ("GET", "/admin/whoami") => json!({"userId": "shots", "name": "shots"}),
        ("GET", "/admin/users") => json!({"users": [
            user("shots", "shots", "admin", true, false, false),
            user("kate", "Kate", "user", true, false, true),
            user("bob", "Bob", "user", true, true, false),
            user("ida", "Ida", "user", false, false, false),
        ]}),
        ("GET", "/admin/zones") => json!({"zones": [
            {"id": "uponu", "label": "uponu", "locked": false, "ownerId": "shots", "ownerName": "shots", "private": false},
            {"id": "vault", "label": "Vault", "locked": true, "ownerId": null, "ownerName": null, "private": true},
            {"id": "lobby", "label": "Lobby", "locked": true, "ownerId": "kate", "ownerName": "Kate", "private": false},
        ]}),
        ("GET", _) if p.ends_with("/members") => json!({
            "owner": {"userId": "kate", "name": "Kate", "isAdmin": false}, "admins": [],
            "acl": [{"userId": "shots", "name": "shots", "isAdmin": true},
                    {"userId": "ida", "name": "Ida", "isAdmin": false}]}),
        ("GET", _) if p.ends_with("/admins") => {
            json!({"admins": [{"userId": "kate", "name": "Kate", "isAdmin": false}]})
        }
        ("GET", _) if p.ends_with("/arcade-cabinets") => json!({"cabinets": [
            {"key": "12,8", "name": "Retro corner", "override": null, "effective": ["doom", "keen", "wolf"]},
            {"key": "20,3", "name": "", "override": ["doom"], "effective": ["doom"]}]}),
        ("GET", "/admin/meeting-rooms") => json!({"rooms": [
            {"slug": "standup-1", "ownerId": "kate", "ownerName": "Kate", "label": "Standup",
             "createdAt": 1_700_000_000_000_i64, "expiresAt": 1_700_086_400_000_i64,
             "hasPassword": true, "expired": false, "ownerDisabled": false},
            {"slug": "old-one", "ownerId": "bob", "ownerName": "Bob", "label": "",
             "createdAt": 1_699_827_200_000_i64, "expiresAt": 1_699_913_600_000_i64,
             "hasPassword": false, "expired": true, "ownerDisabled": true}]}),
        ("GET", "/arcade/catalog") => json!({"games": games}),
        ("GET", "/admin/arcade/default-games") => json!({"gameIds": ["doom", "keen"]}),
        ("GET", "/admin/talking-quotes") => json!({
            "text": "# Morning\nGood morning, everyone.\nHas anybody seen my stapler?\n\n# Later\nThe coffee machine is plotting something.\nHas anybody seen my stapler?\n",
            "count": 3, "maxQuoteLength": 120, "maxTextLength": 65536}),
        ("GET", "/admin/oidc") => {
            let c = oidc_configured;
            let f = |value: &str, over: &str, env: &str, src: &str| json!({"value": value, "override": over, "env": env, "source": src});
            json!({
                "configured": c,
                "presentation": {"label": null, "showButton": true, "autoRedirect": false},
                "maxLabelLength": 32, "callbackPath": "/auth/oauth/callback",
                "connection": {
                    "issuer": if c { f("https://id.example.com", "https://id.example.com", "https://login.example.org", "admin") } else { f("", "", "", "unset") },
                    "clientId": if c { f("123@pixels", "123@pixels", "", "admin") } else { f("", "", "", "unset") },
                    "redirectUri": f("", "", "", "unset"),
                    "scopes": f("openid profile email", "", "openid profile", "env"),
                    "adminRole": f("", "", "", "unset")},
                "secret": {"configured": true, "active": !c},
                "environment": {"envLabel": "Zitadel", "rolesClaim": "urn:zitadel:iam:org:project:roles",
                    "claimExisting": true, "endSession": false}})
        }
        _ => json!({"ok": true}),
    })
}

/// One frame-by-frame staging of the overlay: the stand-in server answers every call at once, and
/// `act` runs on the frame after the first answers have landed (the body is `Ready` by then).
struct Stage {
    st: AdminState,
    frame: usize,
    oidc_configured: bool,
}

impl Stage {
    fn new(tab: Tab) -> Stage {
        let mut st = AdminState::new("https://pixel.example.com");
        st.tab = tab;
        Stage {
            st,
            frame: 0,
            oidc_configured: true,
        }
    }

    /// Answers `intents` (and what they lead to) through the stand-in server.
    fn answer(&mut self, intents: Vec<Intent>) {
        let mut q: Vec<Intent> = intents;
        while let Some(i) = q.pop() {
            if let Intent::Admin(c) = i {
                let r = serve(&c, self.oidc_configured);
                q.extend(self.st.on_reply(c.id, r));
            }
        }
    }

    fn frame(&mut self, ctx: &egui::Context, act: &dyn Fn(&mut AdminState) -> Vec<Intent>) {
        let intents = AdminOverlay::show(ctx, &mut self.st);
        self.answer(intents);
        self.frame += 1;
        if self.frame == 2 {
            let more = act(&mut self.st);
            self.answer(more);
        }
    }
}

fn shot(
    out: &Path,
    name: &str,
    tab: Tab,
    cut: Cut,
    oidc_configured: bool,
    act: &dyn Fn(&mut AdminState) -> Vec<Intent>,
) -> Result<(), String> {
    let mut stage = Stage::new(tab);
    stage.oidc_configured = oidc_configured;
    picture(out, name, cut, |ctx| {
        stage.frame(ctx, act);
    })
}

fn plain(out: &Path, name: &str, tab: Tab) -> Result<(), String> {
    shot(out, name, tab, OVERLAY, true, &|_| Vec::new())
}

fn main() {
    // A dialog's box is centred in the window; the reference picture is the box alone.
    let centred = |w: f32, h: f32| {
        Cut::Rect(egui::Rect::from_min_size(
            egui::pos2((1600.0 - w) / 2.0, (900.0 - h) / 2.0),
            egui::vec2(w, h),
        ))
    };
    run_pictures(&mut [
        ("admin-users", &mut |out, name| plain(out, name, Tab::Users)),
        ("admin-users-dialog", &mut |out, name| {
            shot(
                out,
                name,
                Tab::Users,
                Cut::LikeReferenceAt(606.7, 345.3),
                true,
                &|st| {
                    st.prompt_reset_password("ida");
                    Vec::new()
                },
            )
        }),
        ("admin-users-confirm", &mut |out, name| {
            let _ = centred;
            shot(
                out,
                name,
                Tab::Users,
                Cut::LikeReferenceAt(560.0, 364.6),
                true,
                &|st| {
                    st.prompt_delete_user("kate");
                    Vec::new()
                },
            )
        }),
        ("admin-zones", &mut |out, name| plain(out, name, Tab::Zones)),
        ("admin-zone-detail", &mut |out, name| {
            shot(out, name, Tab::Zones, OVERLAY, true, &|st| {
                st.toggle_zone("uponu")
            })
        }),
        ("admin-zone-private", &mut |out, name| {
            shot(out, name, Tab::Zones, OVERLAY, true, &|st| {
                st.toggle_zone("vault")
            })
        }),
        ("admin-zone-menu", &mut |out, name| {
            shot(out, name, Tab::Zones, OVERLAY, true, &|st| {
                let i = st.toggle_zone("lobby");
                if let Some(d) = st.open_zone.as_mut() {
                    d.menu_open = true;
                }
                i
            })
        }),
        ("admin-zone-transfer", &mut |out, name| {
            shot(out, name, Tab::Zones, OVERLAY, true, &|st| {
                let i = st.toggle_zone("lobby");
                if let Some(d) = st.open_zone.as_mut() {
                    d.transfer = Some(String::new());
                }
                i
            })
        }),
        ("admin-meetings", &mut |out, name| {
            plain(out, name, Tab::Meetings)
        }),
        ("admin-arcade", &mut |out, name| {
            plain(out, name, Tab::Arcade)
        }),
        ("admin-quotes", &mut |out, name| {
            plain(out, name, Tab::Quotes)
        }),
        ("admin-quotes-dirty", &mut |out, name| {
            shot(out, name, Tab::Quotes, OVERLAY, true, &|st| {
                if let Some(q) = st.quotes.as_mut() {
                    q.text.push_str(&format!(
                        "Has anybody seen my stapler?\n{}\nA fresh line.",
                        "x".repeat(130)
                    ));
                    q.relint();
                }
                Vec::new()
            })
        }),
        ("admin-signin", &mut |out, name| {
            plain(out, name, Tab::SignIn)
        }),
        ("admin-signin-unset", &mut |out, name| {
            shot(out, name, Tab::SignIn, OVERLAY, false, &|_| Vec::new())
        }),
    ]);
}
