//! The overlay itself (`client/src/admin/main.ts`): shell, six tabs, toast, confirmations.
//!
//! Recorded deviations: a slow answer for a tab the user has left is dropped (editors.md §4.1);
//! `Copy link` builds the link from the server origin (EDITORS-17); `Sign out` and a 401 never
//! navigate on the desktop (EDITORS-71: the desktop sign-out is posted and the user is told);
//! dates print in UTC.

use std::collections::{BTreeSet, HashMap};

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use pa_client_core::Panels;
use pa_client_core::app::AppControl;
use pa_client_core::egui::{self, Color32, RichText, Ui, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::server_io::ServerAccess;
use serde_json::{Value, json};

use super::api::{
    AdminUser, AdminZone, ArcadeGame, Cabinet, MeetingRoom, OidcSettings, TalkingQuotes, ZoneMembers, decode, list_of,
};
use super::lint::{Rejected, check_quotes, status_text};
use super::widgets::{AcUser, Calls, WidgetEvent, ZoneAdminsWidget, ZonePasswordWidget};
use crate::files;
use crate::http::{Reply, Request, enc};
use crate::shared::js_trim;

const TOAST_ERR: Color32 = Color32::from_rgb(0xf0, 0xa6, 0xa2);
const FLASH_SECS: f64 = 1.6;
pub const ADMINS_ONLY: &str = "This page is for administrators only.";

/// The tabs, in the order of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Tab {
    #[default]
    Users,
    Zones,
    Meetings,
    Arcade,
    Quotes,
    SignIn,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Users,
        Tab::Zones,
        Tab::Meetings,
        Tab::Arcade,
        Tab::Quotes,
        Tab::SignIn,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Tab::Users => "Users",
            Tab::Zones => "Zones",
            Tab::Meetings => "Meetings",
            Tab::Arcade => "Arcade",
            Tab::Quotes => "Quotes",
            Tab::SignIn => "Sign-in",
        }
    }
}

/// `fail()`'s code-to-text map.
pub fn fail_text(prefix: &str, error: Option<&str>) -> String {
    let text = match error {
        None | Some("") => "failed",
        Some("last admin") => "the last admin cannot be removed or demoted",
        Some("weak password") => "password too short (min 6 characters)",
        Some("user exists") => "a user with that login id already exists",
        Some("invalid login id") => "invalid login id",
        Some("cannot delete yourself") => "you cannot delete your own account",
        Some("cannot disable yourself") => "you cannot disable your own account",
        Some("forbidden") => "not allowed",
        Some(other) => other,
    };
    format!("{prefix}: {text}")
}

/// `fmtDate`: `toLocaleString('en-US', {year, month: 'short', day: 'numeric', hour: '2-digit',
/// minute: '2-digit'})` in the viewer's own zone, i.e. `Nov 14, 2023, 11:13 PM`.
pub fn fmt_date(ms: f64) -> String {
    if !ms.is_finite() {
        return "Invalid Date".into();
    }
    let offset = chrono::Local::now().offset().local_minus_utc();
    fmt_date_at(ms, offset)
}

/// [`fmt_date`] in a zone `offset_secs` east of UTC.
pub fn fmt_date_at(ms: f64, offset_secs: i32) -> String {
    use chrono::{TimeZone, Utc};
    let Some(t) = Utc.timestamp_millis_opt(ms.floor() as i64).single() else {
        return "Invalid Date".into();
    };
    let Some(zone) = chrono::FixedOffset::east_opt(offset_secs) else {
        return "Invalid Date".into();
    };
    // (Chromium prints U+202F here, which the pixel font draws as a plain space.)
    t.with_timezone(&zone).format("%b %-d, %Y, %I:%M %p").to_string()
}

/// What an answer is for.
#[derive(Debug, Clone, PartialEq)]
enum Call {
    Whoami,
    Users,
    Zones,
    Meetings,
    Catalog,
    Defaults,
    Quotes,
    Oidc,
    CreateUser(String),
    Role(String, String),
    Password(String),
    Disable(String, bool),
    ResetTotp(String),
    DeleteUser(String),
    Owner(String, &'static str),
    Private(String),
    Members(String),
    AclAdd(String),
    AclRemove(String),
    Cabinets(String),
    CabinetSave(String, String, bool),
    DeleteMeeting,
    SaveDefaults(usize, usize),
    SaveQuotes,
    SaveConnection,
    SavePresentation,
}

enum Confirm {
    Disable(String),
    ResetTotp(String),
    Delete(String),
    EndRoom(String, String),
    /// The reset-password prompt.
    Password {
        id: String,
        text: String,
        shown: bool,
    },
}

/// One zone's open detail panel.
#[derive(Default)]
struct ZoneDetail {
    id: String,
    transfer: Option<String>,
    members: Option<ZoneMembers>,
    acl_input: String,
    password: ZonePasswordWidget,
    admins: ZoneAdminsWidget,
    cabinets: Option<Vec<Cabinet>>,
    /// Per cabinet: editor open, ticked ids.
    cabinet_edit: HashMap<String, BTreeSet<String>>,
    /// The Actions dropdown is open.
    menu: bool,
    /// The transfer field was just opened and takes the focus.
    fresh: bool,
}

#[derive(Default)]
struct OidcForm {
    fields: [String; 5],
    label: String,
    show_button: bool,
    auto_redirect: bool,
    focus: Option<usize>,
}

const OIDC_KEYS: [&str; 5] = ["issuer", "clientId", "redirectUri", "scopes", "adminRole"];

#[derive(Resource, Default)]
pub struct AdminUi {
    tab: Tab,
    /// Bumped on every tab change and refetch; an answer for an older generation is dropped.
    generation: u64,
    was_open: bool,
    me: Option<(String, String)>,
    toast: Option<(String, bool)>,
    /// Sign out / sign in again, for core's app control (sent at the end of the frame).
    app_control: Option<AppControl>,
    forbidden: bool,
    calls: Calls<(u64, Call)>,
    users: Vec<AdminUser>,
    zones: Vec<AdminZone>,
    rooms: Vec<MeetingRoom>,
    games: Option<Vec<ArcadeGame>>,
    defaults: Option<BTreeSet<String>>,
    quotes: Option<TalkingQuotes>,
    quotes_text: String,
    quotes_saved: String,
    quotes_rejected: Option<Vec<Rejected>>,
    oidc: Option<OidcSettings>,
    oidc_form: OidcForm,
    loaded: bool,
    // forms
    new_id: String,
    new_pw: String,
    new_admin: bool,
    detail: Option<ZoneDetail>,
    confirm: Option<Confirm>,
    flash: HashMap<&'static str, (String, f64)>,
}

impl AdminUi {
    fn get(&mut self, access: &ServerAccess, call: Call, path: &str) {
        self.calls
            .start(access, (self.generation, call), Request::new("GET", path));
    }
    fn send(&mut self, access: &ServerAccess, call: Call, method: &'static str, path: String, body: Option<Value>) {
        let mut r = Request::new(method, path);
        if let Some(b) = body {
            r = r.json(&b);
        }
        self.calls.start(access, (self.generation, call), r);
    }
    fn ok(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), false));
    }
    fn fail(&mut self, prefix: &str, error: Option<String>) {
        self.toast = Some((fail_text(prefix, error.as_deref()), true));
    }
    fn flash(&mut self, key: &'static str, text: &str, now: f64) {
        self.flash.insert(key, (text.to_owned(), now));
    }
    fn ac_users(&self) -> Vec<AcUser> {
        self.users
            .iter()
            .map(|u| AcUser {
                user_id: u.user_id.clone(),
                label: u.label().to_owned(),
                is_admin: u.is_admin(),
            })
            .collect()
    }

    /// Enter a tab: everything is refetched (the arcade catalog once per process).
    fn load(&mut self, access: &ServerAccess) {
        self.generation += 1;
        self.forbidden = false;
        self.loaded = false;
        match self.tab {
            Tab::Users => self.get(access, Call::Users, "/admin/users"),
            Tab::Zones => {
                self.get(access, Call::Zones, "/admin/zones");
                self.get(access, Call::Users, "/admin/users");
            }
            Tab::Meetings => self.get(access, Call::Meetings, "/admin/meeting-rooms"),
            Tab::Arcade => {
                if self.games.is_none() {
                    self.get(access, Call::Catalog, "/arcade/catalog");
                }
                self.get(access, Call::Defaults, "/admin/arcade/default-games");
            }
            Tab::Quotes => self.get(access, Call::Quotes, "/admin/talking-quotes"),
            Tab::SignIn => self.get(access, Call::Oidc, "/admin/oidc"),
        }
    }

    fn on_list_status(&mut self, r: &Reply) -> bool {
        if r.status == 401 {
            self.reauth();
            return false;
        }
        if r.status == 403 {
            self.forbidden = true;
            return false;
        }
        true
    }

    /// A 401 on a list call (EDITORS-71): the session is gone — back to the sign-in (the browser's
    /// `/login`, the desktop's sign-in screen).
    fn reauth(&mut self) {
        self.toast = Some(("Your session has ended — sign in again.".into(), true));
        self.app_control = Some(AppControl::SessionExpired);
    }

    fn reply(&mut self, access: &ServerAccess, call: Call, r: Reply, now: f64) {
        let j = r.json();
        match call {
            Call::Whoami => {
                if r.ok() {
                    let s = |k: &str| j.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
                    self.me = Some((s("userId"), s("name")));
                }
            }
            Call::Users => {
                if self.tab == Tab::Users && !self.on_list_status(&r) {
                    return;
                }
                if r.ok() {
                    self.users = list_of(&j, "users");
                    self.loaded = true;
                }
            }
            Call::Zones => {
                if self.on_list_status(&r) {
                    self.zones = list_of(&j, "zones");
                    self.loaded = true;
                }
            }
            Call::Meetings => {
                if self.on_list_status(&r) {
                    self.rooms = list_of(&j, "rooms");
                    self.loaded = true;
                }
            }
            Call::Catalog => self.games = Some(list_of(&j, "games")),
            Call::Defaults => {
                if self.on_list_status(&r) {
                    self.defaults = j
                        .get("gameIds")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect());
                    self.loaded = true;
                }
            }
            Call::Quotes => {
                if !self.on_list_status(&r) {
                    return;
                }
                if !r.ok() {
                    return self.fail("Load quotes", r.error());
                }
                let q: TalkingQuotes = decode(&j);
                self.quotes_text = q.text.clone();
                self.quotes_saved = q.text.clone();
                self.quotes_rejected = None;
                self.quotes = Some(q);
                self.loaded = true;
            }
            Call::Oidc => {
                if !self.on_list_status(&r) {
                    return;
                }
                if !r.ok() {
                    return self.fail("Load sign-in settings", r.error());
                }
                let o: OidcSettings = decode(&j);
                let c = &o.connection;
                self.oidc_form = OidcForm {
                    fields: [&c.issuer, &c.client_id, &c.redirect_uri, &c.scopes, &c.admin_role]
                        .map(|f| f.override_value.clone()),
                    label: o.presentation.label.clone().unwrap_or_default(),
                    show_button: o.presentation.show_button,
                    auto_redirect: o.presentation.auto_redirect,
                    focus: None,
                };
                self.oidc = Some(o);
                self.loaded = true;
            }
            Call::CreateUser(id) => {
                if r.ok() {
                    self.ok(format!("Created \"{id}\"."));
                    self.new_id.clear();
                    self.new_pw.clear();
                    self.load(access);
                } else {
                    self.fail("Create", r.error());
                }
            }
            Call::Role(id, role) => {
                if r.ok() {
                    self.ok(format!(
                        "\"{id}\" is now {}.",
                        if role == "admin" { "Admin" } else { "User" }
                    ));
                    self.load(access);
                } else {
                    // The select reverts: the table is drawn from `users`, which never changed.
                    self.fail("Change role", r.error());
                }
            }
            Call::Password(id) => {
                if r.ok() {
                    self.ok(format!("Password reset for \"{id}\"."));
                } else {
                    self.fail("Reset password", r.error());
                }
            }
            Call::Disable(id, d) => {
                if r.ok() {
                    self.ok(if d {
                        format!("\"{id}\" disabled.")
                    } else {
                        format!("\"{id}\" re-enabled.")
                    });
                    self.load(access);
                } else {
                    self.fail(if d { "Disable" } else { "Enable" }, r.error());
                }
            }
            Call::ResetTotp(id) => {
                if r.ok() {
                    self.ok(format!("Two-factor sign-in reset for \"{id}\"."));
                    self.load(access);
                } else {
                    self.fail("Reset 2FA", r.error());
                }
            }
            Call::DeleteUser(id) => {
                if r.ok() {
                    self.ok(format!("Deleted \"{id}\"."));
                    self.load(access);
                } else {
                    self.fail("Delete", r.error());
                }
            }
            Call::Owner(label, prefix) => {
                if r.ok() {
                    let name = j.get("ownerName").and_then(Value::as_str);
                    self.ok(match (prefix, name) {
                        ("Take ownership", _) => format!("You now own {label}."),
                        (_, None) => format!("{label} is now ownerless."),
                        (_, Some(n)) => format!("{label} is now owned by {n}."),
                    });
                    if let Some(d) = self.detail.as_mut() {
                        d.transfer = None;
                    }
                    self.refresh_zones(access);
                } else {
                    self.fail(prefix, r.error());
                }
            }
            Call::Private(label) => {
                if r.ok() {
                    let p = j.get("private").and_then(Value::as_bool).unwrap_or(false);
                    self.ok(format!("{label} is now {}.", if p { "private" } else { "public" }));
                    self.refresh_zones(access);
                } else {
                    self.fail("Set private", r.error());
                }
            }
            Call::Members(zone) => {
                if let Some(d) = self.detail.as_mut().filter(|d| d.id == zone)
                    && r.ok()
                {
                    d.members = Some(decode(&j));
                }
            }
            Call::AclAdd(ref zone) | Call::AclRemove(ref zone) => {
                let add = matches!(call, Call::AclAdd(_));
                let zone = zone.clone();
                if r.ok() {
                    if add && let Some(d) = self.detail.as_mut() {
                        d.acl_input.clear();
                    }
                    self.get(
                        access,
                        Call::Members(zone.clone()),
                        &format!("/admin/zone/{}/members", enc(&zone)),
                    );
                } else {
                    self.fail(if add { "Add" } else { "Remove" }, r.error());
                }
            }
            Call::Cabinets(zone) => {
                if !r.ok() {
                    return self.fail("Load arcade cabinets", r.error());
                }
                if let Some(d) = self.detail.as_mut().filter(|d| d.id == zone) {
                    d.cabinets = Some(list_of(&j, "cabinets"));
                }
            }
            Call::CabinetSave(zone, key, reset) => {
                if !r.ok() {
                    return self.fail(
                        if reset {
                            "Reset cabinet games"
                        } else {
                            "Save cabinet games"
                        },
                        r.error(),
                    );
                }
                let eff: Vec<String> = j
                    .get("effective")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default();
                let mut label = key.clone();
                if let Some(d) = self.detail.as_mut().filter(|d| d.id == zone)
                    && let Some(cabs) = d.cabinets.as_mut()
                    && let Some(c) = cabs.iter_mut().find(|c| c.key == key)
                {
                    label = c.label();
                    c.effective = eff.clone();
                    c.override_games = if reset { None } else { Some(eff.clone()) };
                    if let Some(set) = d.cabinet_edit.get_mut(&key) {
                        *set = eff.into_iter().collect();
                    }
                }
                if reset {
                    self.flash("cabinet", "✓ Reset", now);
                    self.ok(format!("\"{label}\" reset to the default list."));
                } else {
                    self.flash("cabinet", "✓ Saved", now);
                    self.ok(format!("Saved \"{label}\"."));
                }
            }
            Call::DeleteMeeting => {
                if r.ok() {
                    self.ok("Meeting room deleted.");
                    self.load(access);
                } else {
                    self.fail("Delete", r.error());
                }
            }
            Call::SaveDefaults(n, m) => {
                if r.ok() {
                    self.flash("defaults", "✓ Saved", now);
                    self.ok(format!("Default games saved ({n}/{m})."));
                } else {
                    self.fail("Save default games", r.error());
                }
            }
            Call::SaveQuotes => {
                if r.ok() {
                    let text = j.get("text").and_then(Value::as_str).unwrap_or("").to_owned();
                    let count = j.get("count").and_then(Value::as_u64).unwrap_or(0);
                    self.quotes_text = text.clone();
                    self.quotes_saved = text;
                    self.quotes_rejected = None;
                    self.flash("quotes", "✓ Saved", now);
                    self.ok(format!("Quotes saved ({count})."));
                } else {
                    if let Some(list) = j.get("rejected").and_then(Value::as_array) {
                        self.quotes_rejected = Some(
                            list.iter()
                                .map(|x| Rejected {
                                    line: x.get("line").and_then(Value::as_u64).unwrap_or(0) as usize,
                                    text: x.get("text").and_then(Value::as_str).unwrap_or("").to_owned(),
                                    why: x.get("why").and_then(Value::as_str).unwrap_or("").to_owned(),
                                })
                                .collect(),
                        );
                    }
                    self.fail("Save quotes", r.error());
                }
            }
            Call::SaveConnection => {
                if r.ok() {
                    self.flash("connection", "✓ Saved", now);
                    let configured = j.get("configured").and_then(Value::as_bool).unwrap_or(false);
                    self.ok(if configured {
                        "Provider connection saved."
                    } else {
                        "Saved — single sign-on is still incomplete."
                    });
                    self.load(access);
                } else {
                    let field = j.get("field").and_then(Value::as_str).unwrap_or("");
                    self.oidc_form.focus = OIDC_KEYS.iter().position(|k| *k == field);
                    self.toast = Some((
                        r.error()
                            .unwrap_or_else(|| "Could not save the provider connection.".into()),
                        true,
                    ));
                }
            }
            Call::SavePresentation => {
                if r.ok() {
                    self.oidc_form.label = j
                        .get("presentation")
                        .and_then(|p| p.get("label"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    self.flash("presentation", "✓ Saved", now);
                    self.ok("Sign-in settings saved.");
                } else {
                    self.fail("Save sign-in settings", r.error());
                }
            }
        }
    }

    /// `refreshZoneRow`: re-read the zone list; the open detail keeps its widgets.
    fn refresh_zones(&mut self, access: &ServerAccess) {
        self.get(access, Call::Zones, "/admin/zones");
    }
}

pub fn admin_overlay(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    mut st: ResMut<AdminUi>,
    viewer: Option<Res<pa_client_core::net::Viewer>>,
    access: Option<Res<ServerAccess>>,
    mut control: MessageWriter<AppControl>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let st = &mut *st;
    if let Some(c) = st.app_control.take() {
        control.write(c);
    }
    let Some(access) = access else { return Ok(()) };
    let open = panels.is_open("admin") && viewer.as_ref().is_none_or(|v| v.is_admin);
    if !open {
        if panels.is_open("admin") {
            // EDITORS-01: global admins only.
            panels.close("admin");
        }
        st.was_open = false;
        return Ok(());
    }
    let now = ctx.input(|i| i.time);
    if !st.was_open {
        st.was_open = true;
        st.toast = None;
        st.detail = None;
        st.confirm = None;
        st.calls
            .start(&access, (0, Call::Whoami), Request::new("GET", "/admin/whoami"));
        st.load(&access);
    }
    for ((call_gen, call), r) in st.calls.drain() {
        // Mutations always land; a list answer for a tab the user has left is dropped.
        let is_list = matches!(
            call,
            Call::Users | Call::Zones | Call::Meetings | Call::Defaults | Call::Quotes | Call::Oidc
        );
        if is_list && call_gen != st.generation {
            continue;
        }
        st.reply(&access, call, r, now);
    }
    if st.calls.busy() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    // Backdrop + the modal.
    let screen = ctx.content_rect();
    let mut close = false;
    egui::Area::new(egui::Id::new("pa-adm-backdrop"))
        .order(egui::Order::Background)
        .fixed_pos(screen.min)
        .show(&ctx, |ui| {
            ui.painter().rect_filled(screen, 0.0, pa_client_core::kit::BACKDROP);
            if ui.allocate_rect(screen, egui::Sense::click()).clicked() && st.confirm.is_none() {
                close = true;
            }
        });
    let size = Vec2::new(
        (64.0 * tok::REM).min(screen.width() * 0.94),
        (screen.height() * 0.9).min(50.0 * tok::REM),
    );
    egui::Window::new("Administration")
        .id(egui::Id::new("pa-adm"))
        .order(egui::Order::Middle)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .fixed_size(size)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(
            egui::Frame::new()
                .fill(tok::DEEP_INSET)
                .corner_radius(egui::CornerRadius::same(14)),
        )
        .show(&ctx, |ui| {
            ui.set_min_size(size);
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
            let o = ui.max_rect().min;
            let w = size.x;
            let p = ui.painter().clone();
            // #pa-adm-head and #pa-adm-tabs: one surface, a 1 px rule under the head.
            p.rect_filled(
                egui::Rect::from_min_size(o, Vec2::new(w, 128.0)),
                egui::CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 },
                tok::SURFACE,
            );
            p.rect_filled(
                egui::Rect::from_min_size(o + Vec2::new(0.0, 72.0), Vec2::new(w, 1.0)),
                0,
                tok::BORDER,
            );
            kit::paint_bold(
                &p,
                o.x + 22.0,
                o.y + 34.0,
                "🛡 Administration",
                &egui::FontId::proportional(21.0),
                tok::TEXT,
            );
            // Two header buttons, right-aligned: .5 / .8 rem padding, 9 px corners, 16 px apart.
            let head_look = kit::Look { radius: 9, ..kit::Look::SMALL };
            let mut right = o.x + w - 22.0;
            for label in ["Sign out", "✕ Close"] {
                let font = egui::FontId::proportional(17.0);
                let tw = pa_client_core::emoji::text_width(&p, label, &font, tok::TEXT);
                let line = if label.is_ascii() { 17.0 } else { 20.0 };
                let sz = Vec2::new(tw + 2.0 * 16.0 + 4.0, line + 20.0 + 4.0);
                let r = egui::Rect::from_min_size(
                    egui::pos2(right - sz.x, o.y + 14.0 + (44.0 - sz.y) / 2.0),
                    sz,
                );
                if kit::button_at_look(ui, r, label, head_look, Tone::Plain).clicked() {
                    if label == "Sign out" {
                        sign_out(st, &access);
                    } else {
                        close = true;
                    }
                }
                right = r.left() - 16.0;
            }
            // Tabs: .5 / .8 rem padding, 19 px type, 6 px apart, a 2 px rule under the one that is on.
            let mut tx = o.x + 22.0;
            for t in Tab::ALL {
                let on = st.tab == t;
                let font = egui::FontId::proportional(19.0);
                let tw = pa_client_core::emoji::text_width(&p, t.title(), &font, tok::TEXT);
                let r = egui::Rect::from_min_size(egui::pos2(tx, o.y + 87.0), Vec2::new(tw + 32.0, 41.0));
                let resp = ui.interact(r, egui::Id::new(("pa-adm-tab", t.title())), egui::Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t.title())
                });
                let color = if on {
                    tok::TEXT
                } else if resp.hovered() {
                    tok::MUTED
                } else {
                    tok::DIM
                };
                pa_client_core::emoji::paint_text(&p, r.left() + 16.0, r.top() + 10.0 + 9.5, t.title(), &font, color);
                if on {
                    p.rect_filled(
                        egui::Rect::from_min_size(egui::pos2(r.left(), r.bottom() - 2.0), Vec2::new(r.width(), 2.0)),
                        0,
                        tok::PRIMARY,
                    );
                }
                if resp.clicked() && !on {
                    st.tab = t;
                    st.detail = None;
                    st.load(&access);
                }
                tx = r.right() + 6.0;
            }
            // #pa-adm-toast: 17 px, dim, 24 px high.
            let (text, err) = st.toast.clone().unwrap_or_default();
            pa_client_core::emoji::paint_text(
                &p,
                o.x + 22.0,
                o.y + 140.0,
                &text,
                &egui::FontId::proportional(17.0),
                if err { TOAST_ERR } else { tok::DIM },
            );
            // #pa-adm-view: 1.1 rem side padding, the cards 64 rem wide at most.
            let view = egui::Rect::from_min_max(o + Vec2::new(0.0, 152.0), o + Vec2::new(w, size.y));
            let mut vui = ui.new_child(egui::UiBuilder::new().max_rect(view).layout(egui::Layout::top_down(egui::Align::Min)));
            vui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
            // The browser's classic scrollbar: 15 px, white track, arrow buttons and a grey thumb,
            // taking its width from the page (which is why the cards are 15 px narrower where the
            // page overflows). It is the kit's bar at 1.5 times, in the page's own colours.
            kit::set_scroll_palette(&vui, kit::ScrollPalette::CLASSIC);
            let avail_h = vui.available_height();
            kit::pa_scroll_k_with(
                &mut vui,
                "pa-adm-scroll",
                avail_h,
                [false, false],
                0.0,
                false,
                1.5,
                |a| a,
                |ui| {
                  egui::Frame::new().inner_margin(egui::Margin { left: 22, right: 22, top: 0, bottom: 0 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                    ui.add_space(8.0);
                    if st.forbidden {
                        card(ui, |ui| {
                            ui.label(ADMINS_ONLY);
                        });
                        return;
                    }
                    match st.tab {
                        Tab::Users => users_tab(ui, st, &access),
                        Tab::Zones => zones_tab(ui, st, &access, now),
                        Tab::Meetings => meetings_tab(ui, st, &access),
                        Tab::Arcade => arcade_tab(ui, st, &access, now),
                        Tab::Quotes => quotes_tab(ui, st, &access, now),
                        Tab::SignIn => signin_tab(ui, st, &access, now),
                    }
                    ui.add_space(40.0);
                  });
                },
            );
            kit::set_scroll_palette(&vui, kit::ScrollPalette::PANEL);
        });
    confirm(&ctx, st, &access);
    if st.confirm.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    if close {
        panels.close("admin");
        st.was_open = false;
    }
    Ok(())
}

/// `Sign out` (EDITORS-71): core's app control — the browser goes to `/logout`, the desktop
/// revokes its bearer and comes back on its sign-in screen.
fn sign_out(st: &mut AdminUi, _access: &ServerAccess) {
    st.app_control = Some(AppControl::SignOut);
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let sp = ui.spacing().item_spacing;
    egui::Frame::new()
        .fill(tok::SURFACE)
        .stroke(egui::Stroke::new(1.0, tok::BORDER))
        .corner_radius(egui::CornerRadius::same(14))
        .inner_margin(egui::Margin { left: 22, right: 22, top: 20, bottom: 20 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = sp;
            add(ui)
        });
    ui.add_space(20.0);
}

/// `.pa-adm-card h2`: 1 rem bold, 16 px above what follows.
fn h2(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), egui::Sense::hover());
    kit::paint_bold(ui.painter(), r.left(), r.center().y, text, &egui::FontId::proportional(20.0), tok::TEXT);
    ui.add_space(16.0);
}

/// A browser breaks a line after a space or after a hyphen; egui only at spaces. The text with a
/// newline wherever the browser would have wrapped it at `width`.
fn wrap_hyphen(painter: &egui::Painter, text: &str, font: &egui::FontId, width: f32) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    let mut line_w = 0.0f32;
    let mut chunk = String::new();
    let flush = |chunk: &mut String, out: &mut String, line_w: &mut f32| {
        if chunk.is_empty() {
            return;
        }
        let full = pa_client_core::emoji::text_width(painter, chunk, font, tok::DIM);
        let trimmed = pa_client_core::emoji::text_width(painter, chunk.trim_end(), font, tok::DIM);
        if *line_w > 0.0 && *line_w + trimmed > width {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push('\n');
            *line_w = 0.0;
        }
        out.push_str(chunk);
        *line_w += full;
        chunk.clear();
    };
    for ch in text.chars() {
        chunk.push(ch);
        if ch == ' ' || ch == '-' {
            flush(&mut chunk, &mut out, &mut line_w);
        }
    }
    flush(&mut chunk, &mut out, &mut line_w);
    out
}

/// `.muted` running text: the 20 px of the page, 20 px lines, dim.
fn muted(ui: &mut Ui, text: &str) {
    let text = wrap_hyphen(ui.painter(), text, &egui::FontId::proportional(20.0), ui.available_width());
    ui.add(egui::Label::new(RichText::new(text).size(20.0).line_height(Some(20.0)).color(tok::DIM)));
    ui.add_space(0.0);
}

/// `.badge`: a pill with a 1 px rule, .78 rem type, padding .15 / .5 rem. Returns its width.
fn badge(ui: &Ui, x: f32, y: f32, label: &str) -> f32 {
    let font = egui::FontId::proportional(15.6);
    let tw = pa_client_core::emoji::text_width(ui.painter(), label, &font, tok::DIM);
    let h = if label.is_ascii() { 24.0 } else { 26.0 };
    let r = egui::Rect::from_min_size(egui::pos2(x, y), Vec2::new(tw + 22.0, h));
    ui.painter().rect(r, egui::CornerRadius::same(20), tok::SURFACE, egui::Stroke::new(1.0, tok::BORDER), egui::StrokeKind::Inside);
    pa_client_core::emoji::paint_text(ui.painter(), r.left() + 11.0, r.center().y, label, &font, tok::DIM);
    r.width()
}

fn loading(ui: &mut Ui, st: &AdminUi) -> bool {
    if !st.loaded {
        muted(ui, "Loading…");
        return true;
    }
    false
}

/// The original's `input`/`select` in the admin overlay: inset surface, 2 px border, bevel, .35 rem
/// corners, 0.9 rem type, padding .4 / .55 rem. Placed in `rect`.
fn adm_input(ui: &mut Ui, rect: egui::Rect, id: &str, text: &mut String, hint: &str, password: bool) -> egui::Response {
    ui.painter()
        .rect(rect, egui::CornerRadius::same(7), tok::INSET, egui::Stroke::new(2.0, tok::BORDER), egui::StrokeKind::Inside);
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    let inner = rect.shrink2(Vec2::new(13.0, 10.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.visuals_mut().override_text_color = Some(tok::TEXT);
    let r = child.add(
        egui::TextEdit::singleline(text)
            .id(egui::Id::new(id))
            .font(egui::FontId::proportional(18.0))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .password(password)
            .desired_width(inner.width()),
    );
    if text.is_empty() {
        // `::placeholder`: darkgray, at the typed text's size.
        ui.painter().text(
            egui::pos2(inner.left(), inner.center().y),
            egui::Align2::LEFT_CENTER,
            hint,
            egui::FontId::proportional(18.0),
            Color32::from_rgb(0x75, 0x75, 0x75),
        );
    }
    r
}

/// A `<select>` painted like the original's: the label, and the browser's chevron at the right.
fn adm_select(ui: &mut Ui, rect: egui::Rect, id: impl std::hash::Hash + std::fmt::Debug, shown: &str, options: &[(&str, &str)]) -> Option<String> {
    let resp = ui.interact(rect, egui::Id::new(id), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, shown));
    ui.painter()
        .rect(rect, egui::CornerRadius::same(7), kit::fill_for(&resp, tok::INSET), egui::Stroke::new(2.0, tok::BORDER), egui::StrokeKind::Inside);
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    pa_client_core::emoji::paint_text(
        ui.painter(),
        rect.left() + 17.0,
        rect.center().y,
        shown,
        &egui::FontId::proportional(18.0),
        tok::TEXT,
    );
    let c = egui::pos2(rect.right() - 10.0, rect.center().y + 0.5);
    let st = egui::Stroke::new(2.0, tok::TEXT);
    ui.painter().line_segment([c + Vec2::new(-4.0, -2.0), c + Vec2::new(0.0, 2.0)], st);
    ui.painter().line_segment([c + Vec2::new(0.0, 2.0), c + Vec2::new(4.0, -2.0)], st);
    let mut chosen = None;
    egui::Popup::menu(&resp).show(|ui| {
        for (value, label) in options {
            if ui.selectable_label(*label == shown, *label).clicked() {
                chosen = Some((*value).to_owned());
            }
        }
    });
    chosen
}

/// `button.act`: .85 rem type, padding .4 / .7 rem, 6 px to the next one. Returns the click.
fn act(ui: &mut Ui, at: &mut egui::Pos2, label: &str, tone: Tone) -> bool {
    let sz = kit::pa_b_size(ui.painter(), label);
    let r = egui::Rect::from_min_size(*at, sz);
    let hit = act_at(ui, r, label, tone).clicked();
    at.x = r.right() + 6.0;
    hit
}

/// `button.act` in `r`, with `button.act:hover { border-color: var(--accent) }`.
fn act_at(ui: &mut Ui, r: egui::Rect, label: &str, tone: Tone) -> egui::Response {
    let resp = kit::button_at_look_dy(ui, r, label, kit::Look::PA_B_17, tone, if r.height() > 39.0 { 1.0 } else { 0.0 });
    if resp.hovered() && ui.is_enabled() {
        ui.painter().rect_stroke(
            r,
            egui::CornerRadius::same(kit::Look::PA_B_17.radius),
            egui::Stroke::new(kit::tok::BORDER_W, kit::tok::PRIMARY),
            egui::StrokeKind::Inside,
        );
    }
    resp
}

/// Chromium's `.notdef` box for a character no font has, 14 by 17 px with a cross in it, light grey
/// (measured on the original's eye button: outline 149/255 at the top and bottom, ~100 down the sides
/// where the edge falls between two columns, the diagonals about 120), centred on `r`.
fn missing_glyph_box(ui: &Ui, r: egui::Rect) {
    let p = ui.painter();
    let x0 = (r.center().x - 6.9).round();
    let y0 = (r.center().y - 10.4).round();
    let g = |v: u8| Color32::from_gray(v);
    let px = |x: f32, y: f32, w: f32, h: f32, c: Color32| {
        kit::pixel_rect(p, egui::Rect::from_min_size(egui::pos2(x0 + x, y0 + y), Vec2::new(w, h)), c);
    };
    px(1.0, 0.0, 12.0, 1.0, g(149));
    px(1.0, 16.0, 12.0, 1.0, g(149));
    px(0.0, 1.0, 1.0, 15.0, g(100));
    px(1.0, 1.0, 1.0, 15.0, g(95));
    px(12.0, 1.0, 1.0, 15.0, g(95));
    px(13.0, 1.0, 1.0, 15.0, g(100));
    let st = egui::Stroke::new(1.0, g(125));
    p.line_segment([egui::pos2(x0 + 3.0, y0 + 3.0), egui::pos2(x0 + 11.0, y0 + 14.0)], st);
    p.line_segment([egui::pos2(x0 + 11.0, y0 + 3.0), egui::pos2(x0 + 3.0, y0 + 14.0)], st);
}

/// A table cell's text: x is the cell's left edge, the cell pads 10 px.
fn cell(ui: &Ui, x: f32, cy: f32, text: &str, size: f32, color: Color32) {
    pa_client_core::emoji::paint_text(ui.painter(), x + 10.0, cy, text, &egui::FontId::proportional(size), color);
}

/// The zone list's expand mark. The original draws a `▸` (a 5 by 6 px glyph, `.chevron`) and turns
/// the open row's a quarter round, so both are the same picture, here as the coverage the browser
/// measured (0..255 of `DIM` over the row), one pixel at a time: the font's own `▸` is a pixel wider
/// and the turned one cannot be had from egui at all.
fn chevron(ui: &Ui, r: egui::Rect, open: bool) {
    const RIGHT: [[u8; 7]; 6] = [
        [35, 109, 8, 0, 0, 0, 0],
        [50, 255, 227, 106, 3, 0, 0],
        [50, 255, 255, 255, 220, 98, 3],
        [50, 255, 255, 255, 220, 98, 3],
        [50, 255, 227, 106, 3, 0, 0],
        [35, 109, 8, 0, 0, 0, 0],
    ];
    const DOWN: [[u8; 6]; 6] = [
        [124, 194, 194, 194, 194, 98],
        [53, 252, 255, 255, 242, 28],
        [0, 179, 255, 255, 149, 0],
        [0, 53, 252, 242, 28, 0],
        [0, 0, 179, 149, 0, 0],
        [0, 0, 50, 28, 0, 0],
    ];
    let painter = ui.painter();
    let px = |x: f32, y: f32, a: u8| {
        if a > 0 {
            kit::pixel_rect(painter, egui::Rect::from_min_size(egui::pos2(x, y), Vec2::splat(1.0)), Color32::from_rgba_unmultiplied(0x81, 0x85, 0x86, a));
        }
    };
    if open {
        let (x0, y0) = (r.left() + 16.0, (r.center().y - 7.0).round());
        for (j, row) in DOWN.iter().enumerate() {
            for (i, a) in row.iter().enumerate() {
                px(x0 + i as f32, y0 + j as f32, *a);
            }
        }
    } else {
        let (x0, y0) = (r.left() + 12.0, (r.center().y - 1.5).ceil() - 0.0);
        for (j, row) in RIGHT.iter().enumerate() {
            for (i, a) in row.iter().enumerate() {
                px(x0 + i as f32, y0 + j as f32, *a);
            }
        }
    }
}

/// A table row's own height and its 1 px rule underneath.
fn table_row(ui: &mut Ui, w: f32, h: f32) -> egui::Rect {
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::hover());
    ui.painter().rect_filled(
        egui::Rect::from_min_size(egui::pos2(r.left(), r.bottom() - 1.0), Vec2::new(w, 1.0)),
        0,
        tok::BORDER,
    );
    r
}

/// The head row of a table: 0.72 rem upper-case type with .6 px letter spacing, 35.5 px high.
fn table_head(ui: &mut Ui, cols: &[(f32, &str)]) {
    let w = ui.available_width();
    let r = table_row(ui, w, 35.5);
    let mut x = r.left();
    for (cw, name) in cols {
        // weight 600 of a regular face: the glyphs twice, a pixel apart.
        for dx in [11.0, 10.0] {
            kit::paint_spaced(
                ui.painter(),
                x + dx,
                r.center().y + 0.5,
                name,
                &egui::FontId::proportional(14.4),
                tok::DIM,
                0.6,
            );
        }
        x += cw;
    }
}

fn users_tab(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess) {
    card(ui, |ui| {
        h2(ui, "Create account");
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), egui::Sense::hover());
        let (x0, y0) = (row.left(), row.top());
        adm_input(ui, egui::Rect::from_min_size(egui::pos2(x0, y0 + 1.0), Vec2::new(196.0, 38.0)), "pa-adm-new-id", &mut st.new_id, "login id", false);
        adm_input(ui, egui::Rect::from_min_size(egui::pos2(x0 + 206.0, y0 + 1.0), Vec2::new(228.0, 38.0)), "pa-adm-new-pw", &mut st.new_pw, "password", true);
        let mut role = if st.new_admin { "admin" } else { "user" }.to_owned();
        if let Some(v) = adm_select(
            ui,
            egui::Rect::from_min_size(egui::pos2(x0 + 444.0, y0), Vec2::new(77.0, 40.0)),
            "pa-adm-newrole",
            if st.new_admin { "Admin" } else { "User" },
            &[("user", "User"), ("admin", "Admin")],
        ) {
            role = v;
        }
        st.new_admin = role == "admin";
        let mut at = egui::pos2(x0 + 531.0, y0 + 1.5);
        if act(ui, &mut at, "Create", Tone::Primary) {
            let id = js_trim(&st.new_id).to_owned();
            let body = json!({ "loginId": id, "password": st.new_pw, "role": role });
            st.send(access, Call::CreateUser(id), "POST", "/admin/users".into(), Some(body));
        }
    });
    if loading(ui, st) {
        return;
    }
    card(ui, |ui| {
        h2(ui, &format!("Accounts · {}", st.users.len()));
        let cols = [(114.8, "Login"), (155.7, "Role"), (109.1, "Password"), (61.0, "2FA"), (147.4, "Status")];
        let mut heads: Vec<(f32, &str)> = cols.to_vec();
        heads.push((602.0, "Actions"));
        table_head(ui, &heads);
        let w = ui.available_width();
        for u in st.users.clone() {
            let r = table_row(ui, w, 61.0);
            let cy = r.center().y - 0.5;
            let mut x = r.left();
            cell(ui, x, cy, &format!("{}{}", u.user_id, if u.is_admin() { " ★" } else { "" }), 18.4, tok::TEXT);
            x += cols[0].0;
            let shown = if u.is_admin() { "Admin" } else { "User" };
            if let Some(role) = adm_select(
                ui,
                egui::Rect::from_min_size(egui::pos2(x + 10.0, r.top() + 10.5), Vec2::new(77.0, 40.0)),
                ("pa-adm-role", &u.user_id),
                shown,
                &[("admin", "Admin"), ("user", "User")],
            ) && role != u.role
            {
                let p = format!("/admin/users/{}", enc(&u.user_id));
                st.send(access, Call::Role(u.user_id.clone(), role.clone()), "PATCH", p, Some(json!({ "role": role })));
            }
            x += cols[1].0;
            cell(ui, x, cy, if u.has_password { "set" } else { "—" }, 18.4, tok::DIM);
            x += cols[2].0;
            cell(ui, x, cy, if u.totp { "on" } else { "—" }, 18.4, tok::DIM);
            x += cols[3].0;
            if u.disabled {
                // The emoji sits 2 px lower in the original than the text run's centre puts it.
                let font = egui::FontId::proportional(18.4);
                let w = pa_client_core::emoji::paint_text(ui.painter(), x + 10.0, cy + 2.0, "⛔ ", &font, tok::DANGER);
                pa_client_core::emoji::paint_text(ui.painter(), x + 11.0 + w, cy + 1.0, "disabled", &font, tok::DANGER);
            } else {
                cell(ui, x, cy, "active", 18.4, tok::DIM);
            }
            x += cols[4].0;
            let mut at = egui::pos2(x + 10.0, r.top() + 12.0);
            if act(ui, &mut at, "Reset password", Tone::Plain) {
                st.confirm = Some(Confirm::Password { id: u.user_id.clone(), text: String::new(), shown: false });
            }
            if u.totp && act(ui, &mut at, "Reset 2FA", Tone::Danger) {
                st.confirm = Some(Confirm::ResetTotp(u.user_id.clone()));
            }
            if u.disabled {
                if act(ui, &mut at, "Enable", Tone::Plain) {
                    let p = format!("/admin/users/{}", enc(&u.user_id));
                    st.send(access, Call::Disable(u.user_id.clone(), false), "PATCH", p, Some(json!({ "disabled": false })));
                }
            } else if act(ui, &mut at, "Disable", Tone::Danger) {
                st.confirm = Some(Confirm::Disable(u.user_id.clone()));
            }
            if act(ui, &mut at, "Delete", Tone::Danger) {
                st.confirm = Some(Confirm::Delete(u.user_id.clone()));
            }
        }
    });
}

fn zones_tab(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess, now: f64) {
    card(ui, |ui| {
        h2(ui, "Zones");
        muted(
            ui,
            "Click a zone to manage its owner, password, privacy, and access list. A password locks a zone — anyone but \
             admins and its zone-admins must enter it; making it private is a stronger, identity-based lock (an access \
             list instead of a shared secret). Ownership can be taken, transferred or cleared by an admin at any time.",
        );
    });
    if loading(ui, st) {
        return;
    }
    let users = st.ac_users();
    card(ui, |ui| {
        h2(ui, &format!("Zones · {}", st.zones.len()));
        // Chromium's auto layout over what the rows hold (see `auto_cols`).
        let cols = {
            let p = ui.painter().clone();
            let f18 = egui::FontId::proportional(18.4);
            let f15 = egui::FontId::proportional(15.6);
            let (mut c2, mut c3, mut c4) = (0.0f32, 0.0f32, 0.0f32);
            for z in &st.zones {
                c2 = c2.max(pa_client_core::emoji::text_width(&p, &z.label, &f18, tok::TEXT));
                c3 = c3.max(pa_client_core::emoji::text_width(&p, &z.owner_name.clone().unwrap_or_else(|| "(none)".into()), &f18, tok::TEXT));
                let mut bw = 0.0;
                for b in [
                    z.locked.then_some("🔒 password"),
                    z.private.then_some("🔐 private"),
                    (!z.locked && !z.private).then_some("open"),
                ]
                .into_iter()
                .flatten()
                {
                    bw += pa_client_core::emoji::text_width(&p, b, &f15, tok::DIM) + 22.0 + 8.0;
                }
                c4 = c4.max(bw - 8.0);
            }
            let v = auto_cols(ui.available_width(), &[40.0, c2 + 20.0, c3 + 20.0, c4 + 20.0]);
            [v[0], v[1], v[2], v[3]]
        };
        table_head(ui, &[(cols[0], ""), (cols[1], "Zone"), (cols[2], "Owner"), (cols[3], "Status")]);
        let w = ui.available_width();
        for z in st.zones.clone() {
            let is_open = st.detail.as_ref().is_some_and(|d| d.id == z.id);
            let badges: Vec<&str> = [
                z.locked.then_some("🔒 password"),
                z.private.then_some("🔐 private"),
                (!z.locked && !z.private).then_some("open"),
            ]
            .into_iter()
            .flatten()
            .collect();
            let rh = if badges.iter().any(|b| !b.is_ascii()) { 53.0 } else { 52.0 };
            let r = table_row(ui, w, rh);
            let row = ui.interact(r, egui::Id::new(("pa-adm-zone", &z.id)), egui::Sense::click());
            row.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, z.label.clone()));
            if row.hovered() {
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(r.min, Vec2::new(w, rh - 1.0)),
                    0,
                    tok::INSET,
                );
            }
            // The open row sits on a half pixel in the browser (390.5), which rounds its text one
            // pixel lower than the other rows' whole-pixel tops do.
            let cy = r.center().y - if is_open { -0.5 } else { 0.5 };
            chevron(ui, r, is_open);
            let mut x = r.left() + cols[0];
            cell(ui, x, cy, &z.label, 18.4, tok::TEXT);
            x += cols[1];
            cell(ui, x, cy, &z.owner_name.clone().unwrap_or_else(|| "(none)".into()), 18.4, tok::DIM);
            x += cols[2];
            let mut bx = x + 10.0;
            for b in &badges {
                bx += badge(ui, bx, cy - if b.is_ascii() { 12.0 } else { 13.0 }, b) + 8.0;
            }
            if row.clicked() {
                if is_open {
                    st.detail = None;
                } else {
                    st.detail = Some(ZoneDetail {
                        id: z.id.clone(),
                        password: ZonePasswordWidget::new(z.locked),
                        ..Default::default()
                    });
                    st.get(
                        access,
                        Call::Members(z.id.clone()),
                        &format!("/admin/zone/{}/members", enc(&z.id)),
                    );
                    st.get(
                        access,
                        Call::Cabinets(z.id.clone()),
                        &format!("/admin/zone/{}/arcade-cabinets", enc(&z.id)),
                    );
                    if st.games.is_none() {
                        st.get(access, Call::Catalog, "/arcade/catalog");
                    }
                }
            }
            if is_open {
                // `tr.zone-detail-row > td`: the inset surface, 22 px aside, 20 above, 21 below
                // of which the last 2 are the rule.
                let fr = egui::Frame::new()
                    .fill(tok::INSET)
                    .inner_margin(egui::Margin { left: 22, right: 22, top: 20, bottom: 21 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        zone_detail(ui, st, access, &z, &users, now);
                    });
                let b = fr.response.rect;
                ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(b.left(), b.bottom() - 2.0), b.max), 0, tok::BORDER);
            }
        }
    });
}

/// `.section-title`: .75 rem, weight 600, .5 px spacing, upper case, dim; 22 px above, 8 below.
fn section_title(ui: &mut Ui, text: &str) {
    ui.add_space(22.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 15.0), egui::Sense::hover());
    for dx in [0.0, 1.0] {
        kit::paint_spaced(ui.painter(), r.left() + dx, r.center().y, text, &egui::FontId::proportional(15.0), tok::DIM, 0.5);
    }
    ui.add_space(8.0);
}

/// `.table-block`: a 1 px rule, .6 rem corners, `pad` inside (the original's .65 / .8 rem).
fn table_block(ui: &mut Ui, pad: bool, add: impl FnOnce(&mut Ui)) {
    let (px, py) = if pad { (16, 13) } else { (0, 0) };
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, tok::BORDER))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin { left: px, right: px, top: py, bottom: py })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
}

/// Chromium's auto table layout: each column takes its max-content width (padding included), and
/// what is left over is shared out in proportion to it.
fn auto_cols(total: f32, content: &[f32]) -> Vec<f32> {
    let sum: f32 = content.iter().sum();
    if sum <= 0.0 {
        return content.to_vec();
    }
    let f = (total / sum).max(1.0);
    content.iter().map(|c| c * f).collect()
}

/// The `⋮ Actions` dropdown of the owner row: 220 px wide, three 42 px items, opened 4 px under
/// its button with its right edges aligned. Returns the picked item.
fn actions_menu(ui: &mut Ui, btn: egui::Rect, items: &[(&str, bool, bool)]) -> (Option<usize>, bool) {
    let size = Vec2::new(220.0, 2.0 + 42.0 * items.len() as f32);
    let pos = egui::pos2(btn.right() - size.x, btn.bottom() + 4.0);
    let mut picked = None;
    let area = egui::Area::new(egui::Id::new("pa-adm-actions-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ui.ctx(), |ui| {
            let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let p = ui.painter();
            p.add(egui::epaint::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(102) }.as_shape(r, 10));
            p.rect(r, egui::CornerRadius::same(10), tok::SURFACE, egui::Stroke::new(1.0, tok::BORDER), egui::StrokeKind::Inside);
            for (i, (label, enabled, danger)) in items.iter().enumerate() {
                let it = egui::Rect::from_min_size(egui::pos2(r.left() + 1.0, r.top() + 1.0 + 42.0 * i as f32), Vec2::new(218.0, 42.0));
                let resp = ui.interact(it, egui::Id::new(("pa-adm-actions-item", i)), egui::Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, *enabled, *label));
                if *danger {
                    // `button.danger` beats `.menu-item`'s transparent background, so the row is the
                    // danger button's face and bevel (inset 2 px light, 3 px dark), clipped by the
                    // menu's rounded corners when it is the last one.
                    let r = if i + 1 == items.len() { 7 } else { 0 };
                    let round = egui::CornerRadius { nw: 0, ne: 0, sw: r, se: r };
                    p.rect_filled(it, round, tok::DANGER_BOTTOM);
                    p.rect_filled(
                        egui::Rect::from_min_max(it.min, egui::pos2(it.right(), it.bottom() - 3.0)),
                        0,
                        tok::DANGER,
                    );
                    p.rect_filled(egui::Rect::from_min_size(it.min, Vec2::new(it.width(), 2.0)), 0, tok::DANGER_TOP);
                } else if *enabled && resp.hovered() {
                    p.rect_filled(it, 0, tok::INSET);
                }
                let col = if *danger { Color32::from_rgb(0xf0, 0xa6, 0xa2) } else { tok::TEXT };
                let col = if *enabled { col } else { col.gamma_multiply(0.4) };
                pa_client_core::emoji::paint_text(p, it.left() + 16.0, it.center().y, label, &egui::FontId::proportional(17.6), col);
                if *enabled && resp.clicked() {
                    picked = Some(i);
                }
            }
        });
    let outside = ui.input(|i| i.pointer.any_pressed())
        && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| !area.response.rect.contains(p) && !btn.contains(p));
    (picked, outside)
}

fn zone_detail(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess, z: &AdminZone, users: &[AcUser], now: f64) {
    let zp = |s: &str| format!("/admin/zone/{}/{s}", enc(&z.id));
    let me = st.me.clone();
    let games = st.games.clone().unwrap_or_default();
    let flash_txt = st.flash.get("cabinet").filter(|(_, at)| now - at < FLASH_SECS).map(|(t, _)| t.to_string());
    let Some(d) = st.detail.as_mut() else { return };
    let mut sends: Vec<(Call, &'static str, String, Option<Value>)> = Vec::new();
    let mut events = Vec::new();
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let cw = ui.available_width();
    ui.add_space(0.5);
    // Owner and privacy: the Field / Value / Actions table.
    {
        let p = ui.painter().clone();
        let font = egui::FontId::proportional(18.4);
        let tw = |t: &str| pa_client_core::emoji::text_width(&p, t, &font, tok::TEXT);
        let owner_txt = z.owner_name.clone().unwrap_or_else(|| "(none)".into());
        let priv_txt = if z.private { "🔐 private" } else { "public" };
        let priv_btn = if z.private { "Make public" } else { "Make private" };
        let bw = |t: &str| kit::pa_b_size(&p, t).x + 6.0;
        let transfer = d.transfer.is_some();
        let c1 = tw("Privacy").max(tw("Owner")) + 20.0;
        let c2 = if transfer { 248.0 } else { tw(&owner_txt).max(tw(priv_txt)) + 20.0 };
        let c3 = if transfer { bw("Set owner") + bw("Cancel") } else { bw("⋮ Actions") }.max(bw(priv_btn)) + 20.0;
        let cols = auto_cols(cw, &[c1, c2, c3]);
        table_head(ui, &[(cols[0], "Field"), (cols[1], "Value"), (cols[2], "Actions")]);
        // Owner.
        let r = table_row(ui, cw, if transfer { 59.0 } else { 61.0 });
        let cy = r.center().y - 0.5;
        cell(ui, r.left(), cy, "Owner", 18.4, tok::TEXT);
        let x2 = r.left() + cols[0];
        let x3 = x2 + cols[1] + 10.0;
        let d_fresh = std::mem::take(&mut d.fresh);
        match d.transfer.as_mut() {
            Some(text) => {
                let field = egui::Rect::from_min_size(egui::pos2(x2 + 10.0, r.top() + 10.5), Vec2::new(228.0, 38.0));
                let resp = kit::adm_field(ui, field, egui::Id::new(("pa-adm-transfer", &z.id)), text, "login id", false, 32);
                // The `<input list>` arrow.
                let a = egui::pos2(field.right() - 13.0, field.center().y - 1.0);
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![a + Vec2::new(-5.5, -4.0), a + Vec2::new(5.5, -4.0), a + Vec2::new(0.0, 4.0)],
                    tok::TEXT,
                    egui::Stroke::NONE,
                ));
                // A native datalist offers nothing until something is typed.
                if !text.is_empty() {
                    pa_client_core::widgets::suggestions(ui, &resp, field, text, users, 228.0);
                }
                if d_fresh {
                    resp.request_focus();
                }
                let id = js_trim(text).to_owned();
                let mut at = egui::pos2(x3, r.top() + 11.0);
                if act(ui, &mut at, "Set owner", Tone::Primary) && !id.is_empty() {
                    sends.push((Call::Owner(z.label.clone(), "Set owner"), "PUT", zp("owner"), Some(json!({ "ownerId": id }))));
                }
                if act(ui, &mut at, "Cancel", Tone::Plain) {
                    d.transfer = None;
                }
            }
            None => {
                cell(ui, x2, cy, &owner_txt, 18.4, tok::TEXT);
                let sz = Vec2::new(kit::pa_b_size(&p, "⋮ Actions").x, 40.0);
                let b = egui::Rect::from_min_size(egui::pos2(x3, r.top() + 10.5), sz);
                if act_at(ui, b, "⋮ Actions", Tone::Primary).clicked() {
                    d.menu = !d.menu;
                }
                if d.menu && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    d.menu = false;
                }
                if d.menu {
                    let can_take = me.as_ref().is_some_and(|(id, _)| z.owner_id.as_deref() != Some(id));
                    let (pick, outside) = actions_menu(
                        ui,
                        b,
                        &[
                            ("👑 Take ownership", can_take, false),
                            ("🔁 Transfer owner…", true, false),
                            ("✕ Clear owner", z.owner_id.is_some(), true),
                        ],
                    );
                    match pick {
                        Some(0) => {
                            if let Some((id, _)) = &me {
                                sends.push((Call::Owner(z.label.clone(), "Take ownership"), "PUT", zp("owner"), Some(json!({ "ownerId": id }))));
                            }
                        }
                        Some(1) => {
                            d.transfer = Some(String::new());
                            d.fresh = true;
                        }
                        Some(_) => sends.push((Call::Owner(z.label.clone(), "Clear owner"), "PUT", zp("owner"), Some(json!({ "ownerId": Value::Null })))),
                        None => {}
                    }
                    if pick.is_some() || outside {
                        d.menu = false;
                    }
                }
            }
        }
        // Privacy.
        let r = table_row(ui, cw, 58.0);
        let cy = r.center().y + 0.5;
        cell(ui, r.left(), cy, "Privacy", 18.4, tok::TEXT);
        cell(ui, x2, cy, priv_txt, 18.4, tok::DIM);
        let mut at = egui::pos2(x3, r.top() + 10.5);
        if act(ui, &mut at, priv_btn, Tone::Primary) {
            sends.push((Call::Private(z.label.clone()), "PUT", zp("private"), Some(json!({ "private": !z.private }))));
        }
    }
    section_title(ui, "Password");
    table_block(ui, true, |ui| {
        if let Some(e) = d.password.show_admin(ui, access, &z.id) {
            events.push(e);
        }
    });
    section_title(ui, "Zone admins");
    table_block(ui, true, |ui| {
        if let Some(e) = d.admins.show_admin(ui, access, &z.id, users) {
            events.push(e);
        }
    });
    if z.private {
        section_title(ui, "Who has access");
        table_block(ui, false, |ui| {
            let w = ui.available_width();
            // The toolbar: input, 10 px, the primary button; 11 / 13 padding on the inset surface.
            let (tb, _) = ui.allocate_exact_size(Vec2::new(w, 61.0), egui::Sense::hover());
            ui.painter().rect_filled(egui::Rect::from_min_size(tb.min, Vec2::new(w, 60.0)), 0, tok::INSET);
            ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(tb.left(), tb.bottom() - 1.0), Vec2::new(w, 1.0)), 0, tok::BORDER);
            let add_w = kit::pa_b_size(ui.painter(), "+ Add to access list").x;
            let field = egui::Rect::from_min_size(egui::pos2(tb.left() + 13.0, tb.top() + 11.0), Vec2::new(w - 26.0 - add_w - 10.0, 38.0));
            let resp = kit::adm_field(ui, field, egui::Id::new(("pa-adm-acl-input", &z.id)), &mut d.acl_input, "login id to add", false, 32);
            pa_client_core::widgets::suggestions(ui, &resp, field, &mut d.acl_input, users, field.width());
            let mut at = egui::pos2(field.right() + 10.0, tb.top() + 11.5);
            if act(ui, &mut at, "+ Add to access list", Tone::Primary) {
                let id = js_trim(&d.acl_input).to_owned();
                if !id.is_empty() {
                    sends.push((Call::AclAdd(z.id.clone()), "POST", zp("acl"), Some(json!({ "userId": id }))));
                }
            }
            match &d.members {
                None => {
                    ui.add_space(10.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::hover());
                    cell(ui, r.left(), r.center().y, "Loading…", 17.0, tok::DIM);
                    ui.add_space(10.0);
                }
                Some(m) => {
                    let p = ui.painter().clone();
                    let font = egui::FontId::proportional(18.4);
                    let tw = |t: &str| pa_client_core::emoji::text_width(&p, t, &font, tok::TEXT);
                    let name_of = |n: &str, a: bool| format!("{}{}", if a { "★ " } else { "" }, n);
                    let mut c1 = tw("Name");
                    let mut c2 = tw("✓ Access list").max(tw("👑 Owner"));
                    if let Some(o) = &m.owner {
                        c1 = c1.max(tw(&name_of(&o.name, o.is_admin)));
                    }
                    for a in &m.acl {
                        c1 = c1.max(tw(&name_of(&a.name, a.is_admin)));
                    }
                    let c3 = kit::pa_b_size(&p, "Remove").x + 6.0;
                    c2 = c2.max(0.0);
                    let cols = auto_cols(w, &[c1 + 20.0, c2 + 20.0, c3 + 20.0]);
                    table_head(ui, &[(cols[0], "Name"), (cols[1], "Role"), (cols[2], "Actions")]);
                    if let Some(o) = &m.owner {
                        let r = table_row(ui, w, 42.0);
                        let cy = r.center().y - 0.5;
                        cell(ui, r.left(), cy, &name_of(&o.name, o.is_admin), 18.4, tok::TEXT);
                        cell(ui, r.left() + cols[0], cy, "👑 Owner", 18.4, tok::DIM);
                    }
                    for a in &m.acl {
                        let r = table_row(ui, w, 58.0);
                        let cy = r.center().y - 0.5;
                        cell(ui, r.left(), cy, &name_of(&a.name, a.is_admin), 18.4, tok::TEXT);
                        cell(ui, r.left() + cols[0], cy, "✓ Access list", 18.4, tok::DIM);
                        let mut at = egui::pos2(r.left() + cols[0] + cols[1] + 10.0, r.top() + 10.5);
                        if act(ui, &mut at, "Remove", Tone::Danger) {
                            sends.push((Call::AclRemove(z.id.clone()), "DELETE", format!("{}/{}", zp("acl"), enc(&a.user_id)), None));
                        }
                    }
                    if m.owner.is_none() && m.acl.is_empty() {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 41.0), egui::Sense::hover());
                        cell(ui, r.left(), r.center().y, "No one has special access yet.", 17.0, tok::DIM);
                    }
                }
            }
        });
    }
    section_title(ui, "Arcade cabinets");
    table_block(ui, true, |ui| match &d.cabinets {
        None => {
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), egui::Sense::hover());
            pa_client_core::emoji::paint_text(ui.painter(), r.left(), r.center().y, "Loading…", &egui::FontId::proportional(17.0), tok::DIM);
        }
        Some(c) if c.is_empty() => {
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), egui::Sense::hover());
            pa_client_core::emoji::paint_text(
                ui.painter(),
                r.left(),
                r.center().y,
                "No arcade cabinets in this zone's saved layout.",
                &egui::FontId::proportional(17.0),
                tok::DIM,
            );
        }
        Some(cabs) => {
            for (n, c) in cabs.clone().into_iter().enumerate() {
                if n > 0 {
                    ui.add_space(12.0);
                }
                let editing = d.cabinet_edit.contains_key(&c.key);
                let w = ui.available_width();
                // The box is sized after its content: reserve it, draw the content, then the rule.
                let top = ui.cursor().top();
                let inner_w = w - 30.0;
                let before = ui.painter().add(egui::Shape::Noop);
                ui.add_space(12.0);
                let left = ui.cursor().left() + 15.0;
                let (row, _) = ui.allocate_exact_size(Vec2::new(w, 37.0), egui::Sense::hover());
                let font = egui::FontId::proportional(17.0);
                let label = format!("🕹 {}", c.label());
                let stat = format!(
                    "{}/{} games ({})",
                    c.effective.len(),
                    games.len(),
                    if c.override_games.is_some() { "custom" } else { "default" }
                );
                let p = ui.painter().clone();
                pa_client_core::emoji::paint_text(&p, left, row.center().y, &label, &font, tok::TEXT);
                let edit_w = kit::pa_b_size(&p, "Edit").x;
                let eb = egui::Rect::from_min_size(egui::pos2(left + inner_w - edit_w, row.top()), Vec2::new(edit_w, 37.0));
                let sw = pa_client_core::emoji::text_width(&p, &stat, &font, tok::DIM);
                pa_client_core::emoji::paint_text(&p, eb.left() - 10.0 - sw, row.center().y, &stat, &font, tok::DIM);
                if kit::button_at_look(ui, eb, "Edit", kit::Look::PA_B_17, Tone::Plain).clicked() && d.cabinet_edit.remove(&c.key).is_none() {
                    d.cabinet_edit.insert(c.key.clone(), c.effective.iter().cloned().collect());
                }
                if editing && let Some(set) = d.cabinet_edit.get_mut(&c.key) {
                    ui.add_space(10.0);
                    let rows: Vec<(String, bool)> = games.iter().map(|g| (g.title.clone(), set.contains(&g.id))).collect();
                    let sub = egui::Rect::from_min_size(egui::pos2(left, ui.cursor().top()), Vec2::new(inner_w, 0.0));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(sub.with_max_y(f32::MAX)));
                    child.spacing_mut().item_spacing = Vec2::ZERO;
                    let hit = chk_list(&mut child, &format!("pa-adm-cab-{}", c.key), &rows);
                    let used = child.min_rect().height();
                    ui.allocate_space(Vec2::new(w, used));
                    if let Some(i) = hit {
                        let id = &games[i].id;
                        if !set.remove(id) {
                            set.insert(id.clone());
                        }
                    }
                    ui.add_space(10.0);
                    let ids: Vec<String> = games.iter().filter(|g| set.contains(&g.id)).map(|g| g.id.clone()).collect();
                    let mut at = egui::pos2(left, ui.cursor().top());
                    if act(ui, &mut at, "Save", Tone::Primary) {
                        sends.push((
                            Call::CabinetSave(z.id.clone(), c.key.clone(), false),
                            "PUT",
                            zp("arcade-cabinet"),
                            Some(json!({ "key": c.key, "gameIds": ids })),
                        ));
                    }
                    let use_default = kit::button_at_look(
                        ui,
                        egui::Rect::from_min_size(at, kit::pa_b_size(&p, "Use default")),
                        "Use default",
                        kit::Look::PA_B_17,
                        Tone::Plain,
                    );
                    if c.override_games.is_some() && use_default.clicked() {
                        sends.push((
                            Call::CabinetSave(z.id.clone(), c.key.clone(), true),
                            "PUT",
                            zp("arcade-cabinet"),
                            Some(json!({ "key": c.key, "gameIds": Value::Null })),
                        ));
                    }
                    ui.allocate_space(Vec2::new(w, 37.0));
                }
                ui.add_space(12.0);
                let bottom = ui.cursor().top();
                let rect = egui::Rect::from_min_max(egui::pos2(ui.min_rect().left(), top), egui::pos2(ui.min_rect().left() + w, bottom));
                ui.painter().set(
                    before,
                    egui::Shape::rect_stroke(rect, egui::CornerRadius::same(10), egui::Stroke::new(1.0, tok::BORDER), egui::StrokeKind::Inside),
                );
            }
            if let Some(t) = &flash_txt {
                ui.add_space(8.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), egui::Sense::hover());
                pa_client_core::emoji::paint_text(ui.painter(), r.left(), r.center().y, t, &egui::FontId::proportional(13.6), tok::LIVE);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
    });
    for e in events {
        match e {
            WidgetEvent::Locked(_) => st.refresh_zones(access),
            WidgetEvent::Failed(p, err) => st.fail(p, err),
        }
    }
    for (call, m, p, b) in sends {
        st.send(access, call, m, p, b);
    }
}

fn meetings_tab(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess) {
    card(ui, |ui| {
        h2(ui, "Meeting rooms");
        muted(
            ui,
            "Ad-hoc video-call rooms minted from the \"Meeting Room Kiosk\" furniture — anyone with the link (and password, \
             if set) can join at /meet/<slug>, no account needed. Expired rooms are pruned automatically; delete one here to \
             end it early.",
        );
    });
    if loading(ui, st) {
        return;
    }
    let ctx = ui.ctx().clone();
    card(ui, |ui| {
        h2(ui, &format!("Rooms · {}", st.rooms.len()));
        if st.rooms.is_empty() {
            muted(ui, "No meeting rooms have been created yet.");
            return;
        }
        let cols = [103.6, 102.8, 224.5, 224.5, 105.9, 160.9, 267.9];
        let heads = ["Owner", "Label", "Created", "Expires", "Password", "Status", "Actions"];
        table_head(ui, &cols.iter().copied().zip(heads).collect::<Vec<_>>());
        let w = ui.available_width();
        for m in st.rooms.clone() {
            let r = table_row(ui, w, 58.0);
            let cy = r.center().y + 0.5;
            let label = m.label.clone().filter(|l| !l.is_empty());
            let mut x = r.left();
            cell(ui, x, cy, &format!("{}{}", m.owner_name, if m.owner_disabled { " ⛔" } else { "" }), 18.4, tok::TEXT);
            x += cols[0];
            cell(ui, x, cy, label.as_deref().unwrap_or("—"), 18.4, tok::DIM);
            x += cols[1];
            cell(ui, x, cy, &fmt_date(m.created_at), 18.4, tok::TEXT);
            x += cols[2];
            cell(ui, x, cy, &fmt_date(m.expires_at), 18.4, tok::TEXT);
            x += cols[3];
            if m.has_password {
                cell(ui, x, cy, "🔒 set", 18.4, Color32::from_rgb(0x3e, 0x7a, 0x30));
            } else {
                cell(ui, x, cy, "—", 18.4, tok::DIM);
            }
            x += cols[4];
            let status = m.status();
            let off = status != "active";
            cell(ui, x, cy, status, 18.4, if off { tok::DANGER } else { tok::TEXT });
            x += cols[5];
            let mut at = egui::pos2(x + 10.0, r.top() + 10.5);
            if act(ui, &mut at, "Copy link", Tone::Plain) {
                let link = format!("{}/meet/{}", access.base, enc(&m.slug));
                if files::copy_text(&ctx, &link) {
                    st.ok("Link copied to clipboard.");
                } else {
                    st.ok(link);
                }
            }
            if act(ui, &mut at, "Delete", Tone::Danger) {
                let what = label.unwrap_or_else(|| m.slug.clone());
                st.confirm = Some(Confirm::EndRoom(
                    m.slug.clone(),
                    format!(
                        "End the meeting room \"{what}\" (owner: {}) now? The link stops working immediately.",
                        m.owner_name
                    ),
                ));
            }
        }
    });
}

/// `.chk-list`: a 1 px rounded frame of 38 px rows (padding .5 / .7 rem, a rule between), each a
/// native checkbox and its label, the whole row a click target. `rows` is (label, checked); the
/// index of the row toggled this frame is returned.
fn chk_list(ui: &mut Ui, id: &str, rows: &[(String, bool)]) -> Option<usize> {
    let n = rows.len();
    let w = ui.available_width();
    let h = 2.0 + 38.0 * n as f32 - 1.0;
    let (frame, _) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::hover());
    let mut toggled = None;
    let mut y = frame.top() + 1.0;
    for (i, (label, on)) in rows.iter().enumerate() {
        let rh = if i + 1 == n { 37.0 } else { 38.0 };
        let row = egui::Rect::from_min_size(egui::pos2(frame.left() + 1.0, y), Vec2::new(w - 2.0, rh));
        let resp = ui.interact(row, egui::Id::new((id, i)), egui::Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, label));
        if resp.hovered() {
            ui.painter().rect_filled(row, 0, tok::INSET);
        }
        if i + 1 < n {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(egui::pos2(row.left(), row.bottom() - 1.0), Vec2::new(row.width(), 1.0)),
                0,
                tok::BORDER,
            );
        }
        let mut v = *on;
        let bx = egui::Rect::from_min_size(egui::pos2(row.left() + 14.0, row.top() + 11.0), Vec2::splat(13.0));
        let inner = kit::chrome_checkbox(ui, bx, &mut v);
        if resp.clicked() || inner.clicked() {
            toggled = Some(i);
        }
        pa_client_core::emoji::paint_text(
            ui.painter(),
            row.left() + 14.0 + 13.0 + 11.0,
            row.top() + 17.5,
            label,
            &egui::FontId::proportional(17.6),
            tok::TEXT,
        );
        y += rh;
    }
    ui.painter().rect_stroke(frame, egui::CornerRadius::same(10), egui::Stroke::new(1.0, tok::BORDER), egui::StrokeKind::Inside);
    ui.add_space(0.0);
    toggled
}

fn arcade_tab(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess, now: f64) {
    if loading(ui, st) || st.games.is_none() {
        muted(ui, "Loading…");
        return;
    }
    let games = st.games.clone().unwrap_or_default();
    card(ui, |ui| {
        h2(ui, "Default games");
        muted(
            ui,
            "Games a newly placed arcade cabinet offers, unless it's given its own list under a zone's Arcade cabinets \
             section. Saving here immediately updates every cabinet that still follows the default.",
        );
        if games.is_empty() {
            muted(ui, "No games in the arcade catalog.");
            return;
        }
        let set = st
            .defaults
            .get_or_insert_with(|| games.iter().map(|g| g.id.clone()).collect());
        ui.add_space(12.0);
        let rows: Vec<(String, bool)> = games.iter().map(|g| (g.title.clone(), set.contains(&g.id))).collect();
        if let Some(i) = chk_list(ui, "pa-adm-default-games", &rows) {
            let id = games[i].id.clone();
            if !set.remove(&id) {
                set.insert(id);
            }
        }
        ui.add_space(12.0);
        let ids: Vec<String> = games
            .iter()
            .filter(|g| set.contains(&g.id))
            .map(|g| g.id.clone())
            .collect();
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 37.0), egui::Sense::hover());
        let mut at = row.min;
        {
            if act(ui, &mut at, "Save", Tone::Primary) {
                let n = ids.len();
                st.send(
                    access,
                    Call::SaveDefaults(n, games.len()),
                    "PUT",
                    "/admin/arcade/default-games".into(),
                    Some(json!({ "gameIds": ids })),
                );
            }
            if let Some((t, at_time)) = st.flash.get("defaults")
                && now - at_time < FLASH_SECS
            {
                pa_client_core::emoji::paint_text(ui.painter(), at.x + 10.0, row.center().y, t, &egui::FontId::proportional(17.0), tok::LIVE);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
    });
}

fn quotes_tab(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess, now: f64) {
    let Some(q) = st.quotes.clone() else {
        muted(ui, "Loading…");
        return;
    };
    card(ui, |ui| {
        h2(ui, "Talking-object quotes");
        muted(
            ui,
            &format!(
                "What every talking object in every zone says between the hours — one line at a random moment every 20 to 60 \
                 minutes, each line once before any comes again. One quote per line, at most {} characters (where the speech \
                 bubble cuts off). Blank lines are ignored and a line starting with # is a comment. Saving takes effect in \
                 every zone at once.",
                q.max_quote_length
            ),
        );
        // textarea.quotes: 22 rem high, 14 px under the text, 17.6 px type on 25.5 px lines.
        ui.add_space(14.0);
        let (box_r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 440.0), egui::Sense::hover());
        ui.painter().rect(box_r, egui::CornerRadius::same(7), tok::INSET, egui::Stroke::new(2.0, tok::BORDER), egui::StrokeKind::Inside);
        kit::paint_bevel(ui, box_r, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
        let inner = box_r.shrink2(Vec2::new(14.0, 12.0)).translate(Vec2::new(0.0, 4.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.visuals_mut().override_text_color = Some(tok::TEXT);
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
            let mut job = egui::text::LayoutJob::default();
            // line-height 1.45 of 17.6 px is 25.52: the browser puts each line on the nearest whole
            // pixel of that running total, so the pitch alternates 26 and 25 px (egui rounds a
            // single pitch, which drifts a pixel every few lines).
            let at = |k: usize| (25.52_f32 * k as f32).round();
            for (k, line) in text.as_str().split_inclusive('\n').enumerate() {
                job.append(
                    line,
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::proportional(17.6),
                        color: tok::TEXT,
                        line_height: Some(at(k + 1) - at(k)),
                        ..Default::default()
                    },
                );
            }
            job.wrap.max_width = f32::INFINITY;
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let r = egui::ScrollArea::both()
            .id_salt("pa-adm-quotes-scroll")
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.add_sized(
                    ui.available_size(),
                    egui::TextEdit::multiline(&mut st.quotes_text)
                        .id(egui::Id::new("pa-adm-quotes"))
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .layouter(&mut layouter)
                        .char_limit(q.max_text_length.max(1)),
                )
            })
            .inner;
        // The resize grip (`resize: vertical`): two diagonals of light pixels in the corner.
        {
            // Whole-pixel quads: a feathered 1 px fill covers less than a pixel and vanishes.
            let mut mesh = egui::Mesh::default();
            let mut px = |dx: f32, dy: f32, c: Color32| {
                mesh.add_colored_rect(egui::Rect::from_min_size(box_r.max + Vec2::new(-dx, -dy), Vec2::splat(1.0)), c);
            };
            let light = Color32::from_rgb(0xaa, 0xaa, 0xaa);
            let dark = Color32::from_rgb(0x0a, 0x09, 0x08);
            for i in 0..6 {
                px(10.0 - i as f32, 5.0 + i as f32, light);
            }
            px(5.0, 6.0, light);
            px(6.0, 5.0, light);
            px(5.0, 11.0, dark);
            px(5.0, 7.0, dark);
            ui.painter().add(egui::Shape::mesh(mesh));
        }
        // Probe only: a single-shot capture session has no reliable window focus, so the ring that
        // follows a typed-into textarea is drawn from the edit having happened.
        static PROBING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let probing = *PROBING.get_or_init(|| std::env::var_os("PIXEL_RS_PROBE").is_some());
        if r.has_focus() || (probing && st.quotes_text != st.quotes_saved) {
            // textarea.quotes:focus { border-color: var(--accent) }
            ui.painter().rect_stroke(box_r, egui::CornerRadius::same(7), egui::Stroke::new(2.0, tok::PRIMARY), egui::StrokeKind::Inside);
        }
        ui.add_space(10.0);
        if r.changed() {
            st.quotes_rejected = None;
        }
        let check = check_quotes(&st.quotes_text, q.max_quote_length);
        let shown = st.quotes_rejected.clone().unwrap_or_else(|| check.rejected.clone());
        for (i, p) in shown.iter().enumerate() {
            if i > 0 {
                ui.add_space(3.0); // li { margin: .15rem 0 }, collapsed between two
            }
            let (lr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 17.0), egui::Sense::hover());
            let red = Color32::from_rgb(0xe2, 0x58, 0x5a);
            ui.painter().circle_filled(egui::pos2(lr.left() + 8.0, lr.center().y + 1.0), 2.4, red); // list-style: disc
            pa_client_core::emoji::paint_text(ui.painter(), lr.left() + 22.0, lr.center().y, &p.display(), &egui::FontId::proportional(17.0), red);
        }
        if !shown.is_empty() {
            ui.add_space(12.0);
        }
        let dirty = st.quotes_text != st.quotes_saved;
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 37.0), egui::Sense::hover());
        let can_save = dirty && check.rejected.is_empty() && !st.calls.busy();
        let mut at = row.min;
        ui.add_enabled_ui(can_save, |ui| {
            if act(ui, &mut at, "Save", Tone::Primary) {
                let body = json!({ "text": st.quotes_text });
                st.send(access, Call::SaveQuotes, "PUT", "/admin/talking-quotes".into(), Some(body));
            }
        });
        at.x += 10.0;
        ui.add_enabled_ui(dirty, |ui| {
            if act(ui, &mut at, "Revert", Tone::Plain) {
                st.quotes_text = st.quotes_saved.clone();
                st.quotes_rejected = None;
            }
        });
        let w = pa_client_core::emoji::paint_text(
            ui.painter(),
            at.x + 10.0,
            row.center().y,
            &status_text(check.count, dirty),
            &egui::FontId::proportional(20.0),
            tok::DIM,
        );
        if let Some((t, at_time)) = st.flash.get("quotes")
            && now - at_time < FLASH_SECS
        {
            pa_client_core::emoji::paint_text(ui.painter(), at.x + 10.0 + w + 10.0, row.center().y, t, &egui::FontId::proportional(17.0), tok::LIVE);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
    });
}

/// A wrapped run of text in the page's own line box: `size` px type on `line` px lines. Each line is
/// painted by `emoji::paint_text` so the glyphs sit on whole pixels, as the browser's do.
fn wrapped(ui: &mut Ui, text: &str, size: f32, line: f32, color: Color32) {
    let font = egui::FontId::proportional(size);
    let w = ui.available_width();
    let galley = ui.fonts_mut(|f| {
        let mut job = egui::text::LayoutJob::default();
        job.append(text, 0.0, egui::TextFormat { font_id: font.clone(), color, line_height: Some(line), ..Default::default() });
        job.wrap.max_width = w;
        f.layout_job(job)
    });
    let n = galley.rows.len().max(1);
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, line * n as f32), egui::Sense::hover());
    for (i, row) in galley.rows.iter().enumerate() {
        let t = row.text();
        pa_client_core::emoji::paint_text(ui.painter(), r.left(), r.top() + line * (i as f32 + 0.5), t.trim_end(), &font, color);
    }
}

/// One `.src` line made of plain and bold (`<b>`, weight 600, so doubled glyphs) runs, 16 px high.
fn src_runs(ui: &mut Ui, runs: &[(&str, bool)]) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), egui::Sense::hover());
    let font = egui::FontId::proportional(16.0);
    let mut x = r.left();
    for (t, bold) in runs {
        if *bold {
            x += kit::paint_bold(ui.painter(), x, r.center().y, t, &font, tok::TEXT);
        } else {
            x += pa_client_core::emoji::paint_text(ui.painter(), x, r.center().y, t, &font, tok::DIM);
        }
    }
}

/// A `.conn-field`: 13 px padding, the 15.6 px upper-case label, the 38 px row (the input, then an
/// optional button), the hint and the line that says where the value comes from, and a 1 px rule.
/// Returns whether the button was clicked.
#[allow(clippy::too_many_arguments)]
fn conn_field(
    ui: &mut Ui,
    id: &str,
    label: &str,
    text: &mut String,
    placeholder: &str,
    hint: &str,
    button: Option<&str>,
    runs: &[(&str, bool)],
    focus: bool,
) -> bool {
    let w = ui.available_width();
    ui.add_space(13.0);
    let (lr, _) = ui.allocate_exact_size(Vec2::new(w, 16.0), egui::Sense::hover());
    kit::paint_spaced(ui.painter(), lr.left(), lr.center().y, label, &egui::FontId::proportional(15.6), tok::DIM, 0.6);
    ui.add_space(6.0);
    let (row, _) = ui.allocate_exact_size(Vec2::new(w, 38.0), egui::Sense::hover());
    let mut clicked = false;
    let mut input = row;
    if let Some(b) = button {
        let bw = kit::pa_b_size(ui.painter(), b).x;
        input.set_right(row.right() - 10.0 - 6.0 - bw);
        let mut at = egui::pos2(input.right() + 10.0, row.top() + 0.5);
        clicked = act(ui, &mut at, b, Tone::Plain);
    }
    let r = adm_input(ui, input, id, text, placeholder, false);
    if focus {
        r.request_focus();
    }
    if r.has_focus() {
        ui.painter().rect_stroke(input, egui::CornerRadius::same(7), egui::Stroke::new(2.0, tok::PRIMARY), egui::StrokeKind::Inside);
    }
    ui.add_space(5.0);
    wrapped(ui, hint, 16.0, 16.0, tok::DIM);
    ui.add_space(5.0);
    src_runs(ui, runs);
    ui.add_space(13.0);
    let (rule, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rule, 0, tok::BORDER);
    clicked
}

fn signin_tab(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess, now: f64) {
    let Some(o) = st.oidc.clone() else {
        muted(ui, "Loading…");
        return;
    };
    // Card 1: the provider connection.
    card(ui, |ui| {
        h2(ui, "Provider connection");
        muted(
            ui,
            "Which OpenID Connect provider (Zitadel, Keycloak, …) this world signs people in with. Saved here, these override \
             the server environment and take effect on the next sign-in — nothing to restart. Leave a field empty to use the \
             deployment's own value.",
        );
        if !o.configured {
            warn_box(
                ui,
                "Single sign-on is off: all three fields below need a value, from here or from the environment. Until then \
                 the sign-in screens offer login id + password only.",
            );
        }
        if o.secret.configured && !o.secret.active {
            warn_box(
                ui,
                "The deployment's client secret is NOT in use, because the issuer or the client id is overridden here. The \
                 sign-in then authenticates as a public client with PKCE — which most providers support, but the application \
                 must be configured for it. Clear both overrides to use the secret again.",
            );
        }
        let cb = o.callback_path.clone();
        let c = &o.connection;
        let fields = [&c.issuer, &c.client_id, &c.redirect_uri, &c.scopes, &c.admin_role];
        let labels = ["Issuer URL", "Client id", "Redirect URI", "Scopes", "Admin role"];
        let samples = [
            "https://your-instance.zitadel.cloud".to_owned(),
            "123456789@your_project".to_owned(),
            format!("https://this-server.example.com{cb}"),
            "openid profile email".to_owned(),
            "admin".to_owned(),
        ];
        let hints = [
            "The provider's base URL. Its /.well-known/openid-configuration is what this server reads. https, unless it is localhost.".to_owned(),
            "The application id from the provider.".to_owned(),
            format!("Must end in {cb} and be registered with the provider exactly as written here."),
            "Space-separated. \"openid\" is always included. Scopes decide which claims come back — including the one that \
             carries roles, so if an admin role is mapped below, the scope that delivers it has to be here (in Zitadel that \
             means enabling the project's role assertion, or adding its …:aud scope). Remove it and the next sign-in reports no \
             roles, which revokes admin from everyone but the last one left."
                .to_owned(),
            "A user with this role in the directory becomes an admin here on their next sign-in — and loses it when the role \
             is taken away. Leave it empty and the directory says nothing about admin: the flag stays whatever it is set to \
             here. The last usable admin is never revoked, so a wrong role name cannot lock everyone out. Zitadel has to be \
             asserting roles for the name to arrive at all (see Scopes above); the server logs the roles it saw on each sign-in."
                .to_owned(),
        ];
        let focus = st.oidc_form.focus.take();
        for i in 0..5 {
            let f = fields[i];
            let ph = if f.env.is_empty() { samples[i].clone() } else { f.env.clone() };
            let typed = js_trim(&st.oidc_form.fields[i]).to_owned();
            let overrides = if f.env.is_empty() { "" } else { " (overrides the deployment)" };
            let from_env = "From the deployment: ".to_owned();
            let button = (!f.override_value.is_empty() && !f.env.is_empty()).then_some("Use deployment's");
            let runs: Vec<(&str, bool)> = if !typed.is_empty() {
                vec![("In use: ", false), (typed.as_str(), true), (overrides, false)]
            } else if !f.env.is_empty() {
                vec![(from_env.as_str(), false), (f.env.as_str(), true)]
            } else {
                vec![("Not set anywhere yet.", false)]
            };
            let mut text = std::mem::take(&mut st.oidc_form.fields[i]);
            let reset = conn_field(ui, &format!("pa-adm-oidc-{}", OIDC_KEYS[i]), labels[i], &mut text, &ph, &hints[i], button, &runs, focus == Some(i));
            st.oidc_form.fields[i] = if reset { String::new() } else { text };
        }
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 37.0), egui::Sense::hover());
        let mut at = row.min;
        let busy = st.calls.busy();
        ui.add_enabled_ui(!busy, |ui| {
            if act(ui, &mut at, "Save connection", Tone::Primary) {
                let v: Vec<String> = st.oidc_form.fields.iter().map(|s| js_trim(s).to_owned()).collect();
                let body = json!({ "issuer": v[0], "clientId": v[1], "redirectUri": v[2], "scopes": v[3], "adminRole": v[4] });
                st.send(access, Call::SaveConnection, "PUT", "/admin/oidc".into(), Some(body));
            }
        });
        flash_at(ui, st, "connection", now, at.x, row.center().y);
    });
    // Card 2: the button.
    let env_label = o
        .environment
        .as_ref()
        .map(|e| e.env_label.clone())
        .unwrap_or_else(|| "Zitadel".into());
    card(ui, |ui| {
        h2(ui, "Sign-in button");
        muted(
            ui,
            "How the provider is offered on the sign-in screens, in the browser and in the desktop app. Takes effect on the \
             next page load.",
        );
        let mut show = st.oidc_form.show_button;
        setting_row(
            ui,
            "pa-adm-oidc-show",
            &mut show,
            "Offer the sign-in button",
            "Shows \"Sign in with …\" on the login, create-account and desktop sign-in screens. Turning it off hides the \
             button; it does not close the flow for anyone holding the link.",
        );
        st.oidc_form.show_button = show;
        // The label row: padding 12, the word, the 228 px input right behind it, the hint 3 px under.
        let w = ui.available_width();
        ui.add_space(12.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 57.0), egui::Sense::hover());
        let font = egui::FontId::proportional(18.4);
        let lw = pa_client_core::emoji::paint_text(ui.painter(), row.left(), row.top() + 19.0, "Button label", &font, tok::TEXT);
        let input = egui::Rect::from_min_size(egui::pos2(row.left() + lw.round(), row.top()), Vec2::new(228.0, 38.0));
        let mut label = std::mem::take(&mut st.oidc_form.label);
        if label.chars().count() > o.max_label_length.max(1) {
            label = label.chars().take(o.max_label_length.max(1)).collect();
        }
        adm_input(ui, input, "pa-adm-oidc-label", &mut label, &env_label, false);
        st.oidc_form.label = label;
        pa_client_core::emoji::paint_text(
            ui.painter(),
            row.left(),
            row.top() + 49.0,
            &format!(
                "What the button says: \"Sign in with <label>\". Leave empty to use the server's own setting (\"{env_label}\")."
            ),
            &egui::FontId::proportional(16.4),
            tok::DIM,
        );
        ui.add_space(12.0);
        let (rule, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), egui::Sense::hover());
        ui.painter().rect_filled(rule, 0, tok::BORDER);
        let mut redirect = st.oidc_form.auto_redirect;
        setting_row(
            ui,
            "pa-adm-oidc-redirect",
            &mut redirect,
            "Send new visitors straight to the provider",
            "An unauthenticated page visit goes to the provider instead of showing the login page. The password form stays \
             reachable at /login — keep it in mind if the provider is ever down.",
        );
        st.oidc_form.auto_redirect = redirect;
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 37.0), egui::Sense::hover());
        let mut at = row.min;
        if act(ui, &mut at, "Save", Tone::Primary) {
            let f = &st.oidc_form;
            let label = if js_trim(&f.label).is_empty() {
                Value::Null
            } else {
                Value::String(f.label.clone())
            };
            let body = json!({ "label": label, "showButton": f.show_button, "autoRedirect": f.auto_redirect });
            st.send(access, Call::SavePresentation, "PUT", "/admin/oidc".into(), Some(body));
        }
        flash_at(ui, st, "presentation", now, at.x, row.center().y);
    });
    // Card 3: what the deployment decided.
    card(ui, |ui| {
        h2(ui, "Deployment settings");
        muted(
            ui,
            "Set in the server environment and shown here to check against. Not editable from this panel: each one decides \
             who becomes an admin, or whose existing account a directory username may take over. The client secret is never \
             sent to this page at all.",
        );
        let secret = if o.secret.configured {
            if o.secret.active {
                "set and in use (confidential client)"
            } else {
                "set, but NOT in use — the connection above is overridden, so the flow is a public/PKCE client"
            }
        } else {
            "not set (public client, PKCE only)"
        };
        let mut rows = vec![("Client secret".to_owned(), secret.to_owned())];
        if let Some(env) = &o.environment {
            rows.push((
                "Roles claim".into(),
                format!("{} (Zitadel's project-scoped variants are read too)", env.roles_claim),
            ));
            rows.push((
                "Adopt matching accounts".into(),
                if env.claim_existing {
                    "yes — a first sign-in takes over the local account with the same login id"
                } else {
                    "no — a colliding login id gets a new account with a suffix"
                }
                .into(),
            ));
            rows.push((
                "Sign out at provider".into(),
                if env.end_session {
                    "yes — /logout also ends the provider session"
                } else {
                    "no — only the local session is dropped"
                }
                .into(),
            ));
        }
        // dl.kv: 12 px above, a 280 px term column, 16 px, the value; rows 7 px apart.
        ui.add_space(12.0);
        let w = ui.available_width();
        let n = rows.len();
        for (i, (k, v)) in rows.into_iter().enumerate() {
            let vw = w - 296.0;
            let galley = ui.fonts_mut(|f| {
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    &v,
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::new(17.0, egui::FontFamily::Name("mono".into())),
                        color: tok::TEXT,
                        line_height: Some(23.0),
                        ..Default::default()
                    },
                );
                // The column is 879 px and the first value is 877.2 px of it; egui breaks a hair
                // early where the browser does not, so the room it is given is a little more.
                job.wrap.max_width = vw + 20.0;
                f.layout_job(job)
            });
            let h = (23.0 * (galley.rows.len().max(1)) as f32).max(23.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::hover());
            pa_client_core::emoji::paint_text(ui.painter(), r.left(), r.top() + 7.5, &k, &egui::FontId::proportional(17.6), tok::DIM);
            ui.painter().galley(egui::pos2(r.left() + 296.0, r.top()), galley, tok::TEXT);
            if i + 1 < n {
                ui.add_space(7.0);
            }
        }
        if o.environment.is_none() {
            ui.add_space(12.0);
            muted(
                ui,
                "The environment names no provider at all, so these fall back to their defaults: the standard Zitadel roles \
                 claim, and matching local accounts adopted on a first sign-in. Set PIXEL_OIDC_* to change them — see .env.example.",
            );
        }
    });
}

/// `.warn`: a 1 px #a86a2e frame, .5 rem corners, .6 / .7 rem padding, 14 px above, 17.4 px type.
fn warn_box(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, tok::WARN))
        .fill(Color32::from_rgba_unmultiplied(168, 106, 46, 31))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin { left: 14, right: 14, top: 12, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            wrapped(ui, text, 17.4, 17.0, Color32::from_rgb(0xe6, 0xc4, 0x8f));
        });
}

/// The flash after a save, beside the button row, painted so it takes no room of its own.
fn flash_at(ui: &Ui, st: &AdminUi, key: &str, now: f64, x: f32, cy: f32) {
    if let Some((t, at)) = st.flash.get(key)
        && now - at < FLASH_SECS
    {
        pa_client_core::emoji::paint_text(ui.painter(), x + 10.0, cy, t, &egui::FontId::proportional(17.0), tok::LIVE);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

/// `.setting`: 12 px padding, a native checkbox 4 px down, the 18.4 px title and the 16.4 px hint
/// in a body 12 px to its right, a 1 px rule under it.
fn setting_row(ui: &mut Ui, id: &str, on: &mut bool, title: &str, hint: &str) {
    let w = ui.available_width();
    ui.add_space(12.0);
    let hint_w = w - 25.0;
    let galley = ui.fonts_mut(|f| {
        let mut job = egui::text::LayoutJob::default();
        job.append(hint, 0.0, egui::TextFormat { font_id: egui::FontId::proportional(16.4), color: tok::DIM, line_height: Some(16.0), ..Default::default() });
        job.wrap.max_width = hint_w;
        f.layout_job(job)
    });
    let body_h = 23.0 + galley.size().y;
    let (row, resp) = ui.allocate_exact_size(Vec2::new(w, body_h), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, title));
    let bx = egui::Rect::from_min_size(egui::pos2(row.left(), row.top() + 4.0), Vec2::splat(13.0));
    let inner = kit::chrome_checkbox(ui, bx, on);
    if resp.clicked() && !inner.clicked() {
        *on = !*on;
    }
    let _ = id;
    pa_client_core::emoji::paint_text(ui.painter(), row.left() + 25.0, row.top() + 10.0, title, &egui::FontId::proportional(18.4), tok::TEXT);
    ui.painter().galley(egui::pos2(row.left() + 25.0, row.top() + 23.0), galley, tok::DIM);
    ui.add_space(12.0);
    let (rule, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rule, 0, tok::BORDER);
}

fn confirm(ctx: &egui::Context, st: &mut AdminUi, access: &ServerAccess) {
    let Some(c) = st.confirm.take() else { return };
    let user = |id: &str| format!("/admin/users/{}", enc(id));
    match c {
        Confirm::Disable(id) => {
            let msg = format!(
                "Disable account \"{id}\"? They'll be signed out and can't log in — their meeting rooms stop working too, until re-enabled."
            );
            match kit::dialog_border_box(
                ctx,
                "pa-adm-c",
                "Disable account",
                &msg,
                &[("Disable", Tone::Danger), ("Cancel", Tone::Plain)],
            ) {
                Some(0) => st.send(
                    access,
                    Call::Disable(id.clone(), true),
                    "PATCH",
                    user(&id),
                    Some(json!({ "disabled": true })),
                ),
                Some(_) => {}
                None => st.confirm = Some(Confirm::Disable(id)),
            }
        }
        Confirm::ResetTotp(id) => {
            let msg = format!(
                "Turn off two-factor sign-in for \"{id}\"? Their password alone will sign them in until they set it up again."
            );
            match kit::dialog_border_box(
                ctx,
                "pa-adm-c",
                "Reset 2FA",
                &msg,
                &[("Reset 2FA", Tone::Danger), ("Cancel", Tone::Plain)],
            ) {
                Some(0) => st.send(
                    access,
                    Call::ResetTotp(id.clone()),
                    "PATCH",
                    user(&id),
                    Some(json!({ "resetTotp": true })),
                ),
                Some(_) => {}
                None => st.confirm = Some(Confirm::ResetTotp(id)),
            }
        }
        Confirm::Delete(id) => {
            let msg = format!("Delete account \"{id}\"? This removes its avatar, meeting rooms and room assignments.");
            match kit::dialog_border_box(
                ctx,
                "pa-adm-c",
                "Delete account",
                &msg,
                &[("Delete", Tone::Danger), ("Cancel", Tone::Plain)],
            ) {
                Some(0) => st.send(access, Call::DeleteUser(id.clone()), "DELETE", user(&id), None),
                Some(_) => {}
                None => st.confirm = Some(Confirm::Delete(id)),
            }
        }
        Confirm::EndRoom(slug, msg) => {
            match kit::dialog_border_box(
                ctx,
                "pa-adm-c",
                "End room",
                &msg,
                &[("End room", Tone::Danger), ("Cancel", Tone::Plain)],
            ) {
                Some(0) => st.send(
                    access,
                    Call::DeleteMeeting,
                    "DELETE",
                    format!("/admin/meeting-rooms/{}", enc(&slug)),
                    None,
                ),
                Some(_) => {}
                None => st.confirm = Some(Confirm::EndRoom(slug, msg)),
            }
        }
        Confirm::Password {
            id,
            mut text,
            mut shown,
        } => {
            let mut done = None;
            // `paDialog` with a `.pw-row`: the message, a 48 px row (input, eye, dice), the foot.
            let msg = format!("New password for \"{id}\" (min 6 chars):");
            let probe = egui::Painter::new(ctx.clone(), egui::LayerId::background(), egui::Rect::EVERYTHING);
            let content_w = kit::modal_content_width(&probe, &[&msg], 334.7);
            kit::modal_window(ctx, egui::Id::new("pa-adm-pw"), content_w, |ui| {
                kit::modal_msg(ui, &msg, tok::TEXT);
                let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), egui::Sense::hover());
                let input = egui::Rect::from_min_size(row.min, Vec2::new(224.0, 48.0));
                let r = kit::modal_input_look(ui, input, egui::Id::new("pa-adm-pw-input"), &mut text, !shown, "", usize::MAX, true);
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    done = Some(true);
                }
                let look = kit::Look { size: tok::REM, radius: 7, ..kit::Look::SMALL };
                let eye = egui::Rect::from_min_size(egui::pos2(row.left() + 232.0, row.top()), Vec2::new(41.8, 48.0));
                // U+1F441 has no glyph in the original's fonts: the button shows the missing-glyph box.
                if kit::button_at_look(ui, eye, if shown { "🙈" } else { "" }, look, Tone::Plain).clicked() {
                    shown = !shown;
                }
                if !shown {
                    missing_glyph_box(ui, eye);
                }
                let dice = egui::Rect::from_min_size(egui::pos2(eye.right() + 8.0, row.top()), Vec2::new(53.0, 48.0));
                if kit::button_at_look(ui, dice, "🎲", look, Tone::Plain).clicked() {
                    text = pa_client_core::widgets::generate_password();
                    shown = true;
                }
                ui.add_space(kit::MODAL_GAP);
                match kit::modal_foot(ui, &[("Cancel", Tone::Plain), ("OK", Tone::Primary)]) {
                    Some(0) => done = Some(false),
                    Some(_) => done = Some(true),
                    None => {}
                }
            });
            if done.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                done = Some(false);
            }
            match done {
                // The client does not pre-check the length: the server's `weak password` is what shows.
                Some(true) => st.send(
                    access,
                    Call::Password(id.clone()),
                    "PATCH",
                    user(&id),
                    Some(json!({ "password": text })),
                ),
                Some(false) => {}
                None => st.confirm = Some(Confirm::Password { id, text, shown }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fail_map() {
        assert_eq!(
            fail_text("Delete", Some("last admin")),
            "Delete: the last admin cannot be removed or demoted"
        );
        assert_eq!(fail_text("Create", None), "Create: failed");
        assert_eq!(fail_text("Add", Some("no such user")), "Add: no such user");
    }

    #[test]
    fn dates() {
        assert_eq!(fmt_date_at(0.0, 0), "Jan 1, 1970, 12:00 AM");
        assert_eq!(fmt_date_at(1_700_000_000_000.0, 3600), "Nov 14, 2023, 11:13 PM");
        assert_eq!(fmt_date_at(4_102_444_800_000.0, 3600), "Jan 1, 2100, 01:00 AM");
    }
}
