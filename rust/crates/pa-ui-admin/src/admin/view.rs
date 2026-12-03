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
use super::widgets::{AcUser, Calls, WidgetEvent, ZoneAdminsWidget, ZonePasswordWidget, login_field, password_field};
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

/// `fmtDate` in UTC (`Mon D, YYYY HH:MM UTC`).
pub fn fmt_date(ms: f64) -> String {
    if !ms.is_finite() {
        return "Invalid Date".into();
    }
    let secs = (ms / 1000.0).floor() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{} {}, {} {:02}:{:02} UTC",
        M[(month - 1) as usize],
        day,
        year,
        rem / 3600,
        (rem % 3600) / 60
    )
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
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(140));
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
        .frame(kit::panel_frame().fill(tok::DEEP_INSET))
        .show(&ctx, |ui| {
            ui.set_min_size(size);
            egui::Frame::new()
                .fill(tok::SURFACE)
                .inner_margin(egui::Margin::symmetric(16, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Administration").size(17.0).color(tok::TEXT_BRIGHT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if kit::button(ui, "Sign out", Tone::Plain).clicked() {
                                sign_out(st, &access);
                            }
                            if kit::button(ui, "✕ Close", Tone::Plain).clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        for t in Tab::ALL {
                            let on = st.tab == t;
                            let r = ui.add(
                                egui::Button::new(RichText::new(t.title()).color(if on {
                                    tok::TEXT
                                } else {
                                    tok::MUTED
                                }))
                                .fill(Color32::TRANSPARENT)
                                .stroke(egui::Stroke::NONE),
                            );
                            if on {
                                let rr = r.rect;
                                ui.painter().line_segment(
                                    [rr.left_bottom(), rr.right_bottom()],
                                    egui::Stroke::new(2.0, tok::PRIMARY),
                                );
                            }
                            if r.clicked() && !on {
                                st.tab = t;
                                st.detail = None;
                                st.load(&access);
                            }
                        }
                    });
                });
            let (text, err) = st.toast.clone().unwrap_or_default();
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(16, 4))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(text)
                            .size(13.6)
                            .color(if err { TOAST_ERR } else { tok::DIM }),
                    );
                });
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(16, 4))
                    .show(ui, |ui| {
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
                    });
            });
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
    egui::Frame::new()
        .fill(tok::SURFACE)
        .stroke(egui::Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(egui::CornerRadius::same(11))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    ui.add_space(12.0);
}

fn h2(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(16.0).strong().color(tok::TEXT_BRIGHT));
}

fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.6).color(tok::DIM));
}

fn th(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).size(11.5).color(tok::DIM));
}

fn flash_mark(ui: &mut Ui, st: &AdminUi, key: &str, now: f64) {
    if let Some((t, at)) = st.flash.get(key)
        && now - at < FLASH_SECS
    {
        ui.label(RichText::new(t).size(13.6).color(tok::LIVE));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

fn loading(ui: &mut Ui, st: &AdminUi) -> bool {
    if !st.loaded {
        muted(ui, "Loading…");
        return true;
    }
    false
}

fn users_tab(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess) {
    card(ui, |ui| {
        h2(ui, "Create account");
        ui.horizontal_wrapped(|ui| {
            kit::text_field(ui, &mut st.new_id, "login id", 130.0);
            ui.add(
                egui::TextEdit::singleline(&mut st.new_pw)
                    .password(true)
                    .hint_text(RichText::new("password").color(tok::DIM))
                    .desired_width(130.0)
                    .background_color(tok::DEEP_INSET),
            );
            let mut role = if st.new_admin { "admin" } else { "user" };
            egui::ComboBox::from_id_salt("pa-adm-newrole")
                .selected_text(if st.new_admin { "Admin" } else { "User" })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut role, "user", "User");
                    ui.selectable_value(&mut role, "admin", "Admin");
                });
            st.new_admin = role == "admin";
            if kit::button(ui, "Create", Tone::Primary).clicked() {
                let id = js_trim(&st.new_id).to_owned();
                let body = json!({ "loginId": id, "password": st.new_pw, "role": role });
                st.send(access, Call::CreateUser(id), "POST", "/admin/users".into(), Some(body));
            }
        });
    });
    if loading(ui, st) {
        return;
    }
    card(ui, |ui| {
        h2(ui, &format!("Accounts · {}", st.users.len()));
        egui::Grid::new("pa-adm-users")
            .striped(true)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for h in ["Login", "Role", "Password", "2FA", "Status", "Actions"] {
                    th(ui, h);
                }
                ui.end_row();
                for u in st.users.clone() {
                    ui.label(format!("{}{}", u.user_id, if u.is_admin() { " ★" } else { "" }));
                    let mut role = u.role.clone();
                    egui::ComboBox::from_id_salt(("pa-adm-role", &u.user_id))
                        .selected_text(if u.is_admin() { "Admin" } else { "User" })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut role, "admin".to_owned(), "Admin");
                            ui.selectable_value(&mut role, "user".to_owned(), "User");
                        });
                    if role != u.role {
                        let p = format!("/admin/users/{}", enc(&u.user_id));
                        st.send(
                            access,
                            Call::Role(u.user_id.clone(), role.clone()),
                            "PATCH",
                            p,
                            Some(json!({ "role": role })),
                        );
                    }
                    if u.has_password {
                        ui.label("set")
                    } else {
                        ui.label(RichText::new("—").color(tok::DIM))
                    };
                    if u.totp {
                        ui.label("on")
                    } else {
                        ui.label(RichText::new("—").color(tok::DIM))
                    };
                    if u.disabled {
                        ui.label(RichText::new("⛔ disabled").color(tok::DANGER_TOP));
                    } else {
                        ui.label("active");
                    }
                    ui.horizontal(|ui| {
                        if kit::button(ui, "Reset password", Tone::Plain).clicked() {
                            st.confirm = Some(Confirm::Password {
                                id: u.user_id.clone(),
                                text: String::new(),
                                shown: false,
                            });
                        }
                        if u.totp && kit::button(ui, "Reset 2FA", Tone::Plain).clicked() {
                            st.confirm = Some(Confirm::ResetTotp(u.user_id.clone()));
                        }
                        if u.disabled {
                            if kit::button(ui, "Enable", Tone::Plain).clicked() {
                                let p = format!("/admin/users/{}", enc(&u.user_id));
                                st.send(
                                    access,
                                    Call::Disable(u.user_id.clone(), false),
                                    "PATCH",
                                    p,
                                    Some(json!({ "disabled": false })),
                                );
                            }
                        } else if kit::button(ui, "Disable", Tone::Plain).clicked() {
                            st.confirm = Some(Confirm::Disable(u.user_id.clone()));
                        }
                        if kit::button(ui, "Delete", Tone::Danger).clicked() {
                            st.confirm = Some(Confirm::Delete(u.user_id.clone()));
                        }
                    });
                    ui.end_row();
                }
            });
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
        for z in st.zones.clone() {
            let is_open = st.detail.as_ref().is_some_and(|d| d.id == z.id);
            let row = kit::list_row(ui, is_open, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if is_open { "▾" } else { "▸" }).color(tok::MUTED));
                    ui.label(&z.label);
                    ui.label(RichText::new(z.owner_name.clone().unwrap_or_else(|| "(none)".into())).color(tok::DIM));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !z.locked && !z.private {
                            kit::chip(ui, "open", false);
                        }
                        if z.private {
                            kit::chip(ui, "🔐 private", false);
                        }
                        if z.locked {
                            kit::chip(ui, "🔒 password", false);
                        }
                    });
                });
            });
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
                kit::inset_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    zone_detail(ui, st, access, &z, &users, now);
                });
            }
            ui.add_space(4.0);
        }
    });
}

fn zone_detail(ui: &mut Ui, st: &mut AdminUi, access: &ServerAccess, z: &AdminZone, users: &[AcUser], now: f64) {
    let zp = |s: &str| format!("/admin/zone/{}/{s}", enc(&z.id));
    let me = st.me.clone();
    let Some(d) = st.detail.as_mut() else { return };
    let mut sends: Vec<(Call, &'static str, String, Option<Value>)> = Vec::new();
    // Owner and privacy.
    egui::Grid::new(("pa-adm-zone", &z.id))
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            th(ui, "Field");
            th(ui, "Value");
            th(ui, "Actions");
            ui.end_row();
            ui.label("Owner");
            match d.transfer.as_mut() {
                Some(text) => {
                    login_field(ui, text, users, "login id", 160.0);
                    let id = js_trim(text).to_owned();
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        if kit::button(ui, "Set owner", Tone::Primary).clicked() && !id.is_empty() {
                            sends.push((
                                Call::Owner(z.label.clone(), "Set owner"),
                                "PUT",
                                zp("owner"),
                                Some(json!({ "ownerId": id })),
                            ));
                        }
                        if kit::button(ui, "Cancel", Tone::Plain).clicked() {
                            cancel = true;
                        }
                    });
                    if cancel {
                        d.transfer = None;
                    }
                }
                None => {
                    ui.label(z.owner_name.clone().unwrap_or_else(|| "(none)".into()));
                    ui.menu_button("⁝ Actions", |ui| {
                        let can_take = me.as_ref().is_some_and(|(id, _)| z.owner_id.as_deref() != Some(id));
                        if ui
                            .add_enabled(can_take, egui::Button::new("👑 Take ownership"))
                            .clicked()
                            && let Some((id, _)) = &me
                        {
                            sends.push((
                                Call::Owner(z.label.clone(), "Take ownership"),
                                "PUT",
                                zp("owner"),
                                Some(json!({ "ownerId": id })),
                            ));
                            ui.close();
                        }
                        if ui.button("🔁 Transfer owner…").clicked() {
                            d.transfer = Some(String::new());
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                z.owner_id.is_some(),
                                egui::Button::new(RichText::new("✕ Clear owner").color(TOAST_ERR)),
                            )
                            .clicked()
                        {
                            sends.push((
                                Call::Owner(z.label.clone(), "Clear owner"),
                                "PUT",
                                zp("owner"),
                                Some(json!({ "ownerId": Value::Null })),
                            ));
                            ui.close();
                        }
                    });
                }
            }
            ui.end_row();
            ui.label("Privacy");
            ui.label(if z.private { "🔐 private" } else { "public" });
            if kit::button(
                ui,
                if z.private { "Make public" } else { "Make private" },
                Tone::Primary,
            )
            .clicked()
            {
                sends.push((
                    Call::Private(z.label.clone()),
                    "PUT",
                    zp("private"),
                    Some(json!({ "private": !z.private })),
                ));
            }
            ui.end_row();
        });
    ui.add_space(6.0);
    th(ui, "Password");
    let mut events = Vec::new();
    if let Some(e) = d.password.show(ui, access, &z.id) {
        events.push(e);
    }
    ui.add_space(6.0);
    th(ui, "Zone admins");
    if let Some(e) = d.admins.show(ui, access, &z.id, users) {
        events.push(e);
    }
    if z.private {
        ui.add_space(6.0);
        th(ui, "Who has access");
        kit::inset_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                login_field(ui, &mut d.acl_input, users, "login id", 180.0);
                if kit::button(ui, "+ Add to access list", Tone::Primary).clicked() {
                    let id = js_trim(&d.acl_input).to_owned();
                    if !id.is_empty() {
                        sends.push((
                            Call::AclAdd(z.id.clone()),
                            "POST",
                            zp("acl"),
                            Some(json!({ "userId": id })),
                        ));
                    }
                }
            });
            match &d.members {
                None => muted(ui, "Loading…"),
                Some(m) => {
                    egui::Grid::new(("pa-adm-acl", &z.id))
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            th(ui, "Name");
                            th(ui, "Role");
                            th(ui, "Actions");
                            ui.end_row();
                            if let Some(o) = &m.owner {
                                ui.label(format!("{}{}", if o.is_admin { "★ " } else { "" }, o.name));
                                ui.label("👑 Owner");
                                ui.label("");
                                ui.end_row();
                            }
                            for a in &m.acl {
                                ui.label(format!("{}{}", if a.is_admin { "★ " } else { "" }, a.name));
                                ui.label("✓ Access list");
                                if kit::button(ui, "Remove", Tone::Danger).clicked() {
                                    sends.push((
                                        Call::AclRemove(z.id.clone()),
                                        "DELETE",
                                        format!("{}/{}", zp("acl"), enc(&a.user_id)),
                                        None,
                                    ));
                                }
                                ui.end_row();
                            }
                        });
                    if m.owner.is_none() && m.acl.is_empty() {
                        muted(ui, "No one has special access yet.");
                    }
                }
            }
        });
    }
    ui.add_space(6.0);
    th(ui, "Arcade cabinets");
    let games = st.games.clone().unwrap_or_default();
    match &d.cabinets {
        None => muted(ui, "Loading…"),
        Some(c) if c.is_empty() => muted(ui, "No arcade cabinets in this zone's saved layout."),
        Some(cabs) => {
            for c in cabs.clone() {
                kit::inset_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(format!("🕹 {}", c.label()));
                        muted(
                            ui,
                            &format!(
                                "{}/{} games ({})",
                                c.effective.len(),
                                games.len(),
                                if c.override_games.is_some() {
                                    "custom"
                                } else {
                                    "default"
                                }
                            ),
                        );
                        if kit::button(ui, "Edit", Tone::Plain).clicked() && d.cabinet_edit.remove(&c.key).is_none() {
                            {
                                d.cabinet_edit
                                    .insert(c.key.clone(), c.effective.iter().cloned().collect());
                            }
                        }
                    });
                    if let Some(set) = d.cabinet_edit.get_mut(&c.key) {
                        for g in &games {
                            let mut on = set.contains(&g.id);
                            if ui.checkbox(&mut on, &g.title).changed() {
                                if on {
                                    set.insert(g.id.clone());
                                } else {
                                    set.remove(&g.id);
                                }
                            }
                        }
                        let ids: Vec<String> = games
                            .iter()
                            .filter(|g| set.contains(&g.id))
                            .map(|g| g.id.clone())
                            .collect();
                        ui.horizontal(|ui| {
                            if kit::button(ui, "Save", Tone::Primary).clicked() {
                                sends.push((
                                    Call::CabinetSave(z.id.clone(), c.key.clone(), false),
                                    "PUT",
                                    zp("arcade-cabinet"),
                                    Some(json!({ "key": c.key, "gameIds": ids })),
                                ));
                            }
                            if ui
                                .add_enabled_ui(c.override_games.is_some(), |ui| {
                                    kit::button(ui, "Use default", Tone::Plain)
                                })
                                .inner
                                .clicked()
                            {
                                sends.push((
                                    Call::CabinetSave(z.id.clone(), c.key.clone(), true),
                                    "PUT",
                                    zp("arcade-cabinet"),
                                    Some(json!({ "key": c.key, "gameIds": Value::Null })),
                                ));
                            }
                        });
                    }
                });
            }
            ui.horizontal(|ui| flash_mark(ui, st, "cabinet", now));
        }
    }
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
        egui::Grid::new("pa-adm-rooms")
            .striped(true)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for h in ["Owner", "Label", "Created", "Expires", "Password", "Status", "Actions"] {
                    th(ui, h);
                }
                ui.end_row();
                for m in st.rooms.clone() {
                    ui.label(format!("{}{}", m.owner_name, if m.owner_disabled { " ⛔" } else { "" }));
                    let label = m.label.clone().filter(|l| !l.is_empty());
                    ui.label(label.clone().unwrap_or_else(|| "—".into()));
                    ui.label(fmt_date(m.created_at));
                    ui.label(fmt_date(m.expires_at));
                    ui.label(if m.has_password { "🔒 set" } else { "—" });
                    ui.label(m.status());
                    ui.horizontal(|ui| {
                    if kit::button(ui, "Copy link", Tone::Plain).clicked() {
                        let link = format!("{}/meet/{}", access.base, enc(&m.slug));
                        if files::copy_text(&ctx, &link) {
                            st.ok("Link copied to clipboard.");
                        } else {
                            st.ok(link);
                        }
                    }
                    if kit::button(ui, "Delete", Tone::Danger).clicked() {
                        let what = label.unwrap_or_else(|| m.slug.clone());
                        st.confirm = Some(Confirm::EndRoom(m.slug.clone(), format!(
                            "End the meeting room \"{what}\" (owner: {}) now? The link stops working immediately.",
                            m.owner_name
                        )));
                    }
                });
                    ui.end_row();
                }
            });
    });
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
        kit::inset_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            for g in &games {
                let mut on = set.contains(&g.id);
                if ui.checkbox(&mut on, &g.title).changed() {
                    if on {
                        set.insert(g.id.clone());
                    } else {
                        set.remove(&g.id);
                    }
                }
            }
        });
        let ids: Vec<String> = games
            .iter()
            .filter(|g| set.contains(&g.id))
            .map(|g| g.id.clone())
            .collect();
        ui.horizontal(|ui| {
            if kit::button(ui, "Save", Tone::Primary).clicked() {
                let n = ids.len();
                st.send(
                    access,
                    Call::SaveDefaults(n, games.len()),
                    "PUT",
                    "/admin/arcade/default-games".into(),
                    Some(json!({ "gameIds": ids })),
                );
            }
            flash_mark(ui, st, "defaults", now);
        });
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
        let r = ui.add(
            egui::TextEdit::multiline(&mut st.quotes_text)
                .code_editor()
                .desired_rows(18)
                .desired_width(f32::INFINITY)
                .char_limit(q.max_text_length.max(1))
                .hint_text("# a comment\nThe first quote.\nThe second one.")
                .background_color(tok::INSET),
        );
        if r.changed() {
            st.quotes_rejected = None;
        }
        let check = check_quotes(&st.quotes_text, q.max_quote_length);
        let shown = st.quotes_rejected.clone().unwrap_or_else(|| check.rejected.clone());
        for p in &shown {
            ui.label(RichText::new(p.display()).size(13.6).color(tok::PRIMARY_TOP));
        }
        let dirty = st.quotes_text != st.quotes_saved;
        ui.horizontal(|ui| {
            let can_save = dirty && check.rejected.is_empty() && !st.calls.busy();
            if ui
                .add_enabled_ui(can_save, |ui| kit::button(ui, "Save", Tone::Primary))
                .inner
                .clicked()
            {
                let body = json!({ "text": st.quotes_text });
                st.send(
                    access,
                    Call::SaveQuotes,
                    "PUT",
                    "/admin/talking-quotes".into(),
                    Some(body),
                );
            }
            if ui
                .add_enabled_ui(dirty, |ui| kit::button(ui, "Revert", Tone::Plain))
                .inner
                .clicked()
            {
                st.quotes_text = st.quotes_saved.clone();
                st.quotes_rejected = None;
            }
            muted(ui, &status_text(check.count, dirty));
            flash_mark(ui, st, "quotes", now);
        });
    });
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
            ui.add_space(6.0);
            th(ui, labels[i]);
            ui.horizontal(|ui| {
                let ph = if f.env.is_empty() {
                    samples[i].clone()
                } else {
                    f.env.clone()
                };
                let r = kit::text_field(ui, &mut st.oidc_form.fields[i], &ph, 420.0);
                if focus == Some(i) {
                    r.request_focus();
                }
                if !f.override_value.is_empty()
                    && !f.env.is_empty()
                    && kit::button(ui, "Use deployment's", Tone::Plain)
                        .on_hover_text(&f.env)
                        .clicked()
                {
                    st.oidc_form.fields[i].clear();
                }
            });
            ui.label(RichText::new(&hints[i]).size(12.8).color(tok::DIM));
            let typed = js_trim(&st.oidc_form.fields[i]);
            let src = if !typed.is_empty() {
                format!(
                    "In use: {typed}{}",
                    if f.env.is_empty() {
                        ""
                    } else {
                        " (overrides the deployment)"
                    }
                )
            } else if !f.env.is_empty() {
                format!("From the deployment: {}", f.env)
            } else {
                "Not set anywhere yet.".into()
            };
            ui.label(RichText::new(src).size(12.8).color(tok::DIM));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let busy = st.calls.busy();
            if ui
                .add_enabled_ui(!busy, |ui| kit::button(ui, "Save connection", Tone::Primary))
                .inner
                .clicked()
            {
                let v: Vec<String> = st.oidc_form.fields.iter().map(|s| js_trim(s).to_owned()).collect();
                let body =
                    json!({ "issuer": v[0], "clientId": v[1], "redirectUri": v[2], "scopes": v[3], "adminRole": v[4] });
                st.send(access, Call::SaveConnection, "PUT", "/admin/oidc".into(), Some(body));
            }
            flash_mark(ui, st, "connection", now);
        });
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
        setting(
            ui,
            &mut st.oidc_form.show_button,
            "Offer the sign-in button",
            "Shows \"Sign in with …\" on the login, create-account and desktop sign-in screens. Turning it off hides the \
             button; it does not close the flow for anyone holding the link.",
        );
        th(ui, "Button label");
        ui.add(
            egui::TextEdit::singleline(&mut st.oidc_form.label)
                .char_limit(o.max_label_length.max(1))
                .hint_text(RichText::new(&env_label).color(tok::DIM))
                .desired_width(260.0)
                .background_color(tok::DEEP_INSET),
        );
        muted(
            ui,
            &format!(
                "What the button says: \"Sign in with <label>\". Leave empty to use the server's own setting (\"{env_label}\")."
            ),
        );
        setting(
            ui,
            &mut st.oidc_form.auto_redirect,
            "Send new visitors straight to the provider",
            "An unauthenticated page visit goes to the provider instead of showing the login page. The password form stays \
             reachable at /login — keep it in mind if the provider is ever down.",
        );
        ui.horizontal(|ui| {
            if kit::button(ui, "Save", Tone::Primary).clicked() {
                let f = &st.oidc_form;
                let label = if js_trim(&f.label).is_empty() {
                    Value::Null
                } else {
                    Value::String(f.label.clone())
                };
                let body = json!({ "label": label, "showButton": f.show_button, "autoRedirect": f.auto_redirect });
                st.send(access, Call::SavePresentation, "PUT", "/admin/oidc".into(), Some(body));
            }
            flash_mark(ui, st, "presentation", now);
        });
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
        egui::Grid::new("pa-adm-env").spacing([16.0, 4.0]).show(ui, |ui| {
            for (k, v) in rows {
                ui.label(RichText::new(k).color(tok::DIM));
                ui.label(RichText::new(v).monospace());
                ui.end_row();
            }
        });
        if o.environment.is_none() {
            muted(
                ui,
                "The environment names no provider at all, so these fall back to their defaults: the standard Zitadel roles \
                 claim, and matching local accounts adopted on a first sign-in. Set PIXEL_OIDC_* to change them — see .env.example.",
            );
        }
    });
}

fn warn_box(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, tok::WARN))
        .fill(Color32::from_rgba_unmultiplied(168, 106, 46, 30))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(text)
                    .size(13.6)
                    .color(Color32::from_rgb(0xe6, 0xc4, 0x8f)),
            );
        });
}

fn setting(ui: &mut Ui, on: &mut bool, title: &str, hint: &str) {
    ui.horizontal_top(|ui| {
        ui.checkbox(on, "");
        ui.vertical(|ui| {
            if ui.add(egui::Label::new(title).sense(egui::Sense::click())).clicked() {
                *on = !*on;
            }
            ui.label(RichText::new(hint).size(13.0).color(tok::DIM));
        });
    });
}

fn confirm(ctx: &egui::Context, st: &mut AdminUi, access: &ServerAccess) {
    let Some(c) = st.confirm.take() else { return };
    let user = |id: &str| format!("/admin/users/{}", enc(id));
    match c {
        Confirm::Disable(id) => {
            let msg = format!(
                "Disable account \"{id}\"? They'll be signed out and can't log in — their meeting rooms stop working too, until re-enabled."
            );
            match kit::dialog(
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
            match kit::dialog(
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
            match kit::dialog(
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
            match kit::dialog(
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
            let screen = ctx.content_rect();
            egui::Area::new(egui::Id::new("pa-adm-pw-back"))
                .order(egui::Order::Foreground)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(140));
                    ui.allocate_rect(screen, egui::Sense::click());
                });
            egui::Window::new("Reset password")
                .id(egui::Id::new("pa-adm-pw"))
                .order(egui::Order::Foreground)
                .title_bar(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .frame(kit::panel_frame().inner_margin(egui::Margin::same(16)))
                .show(ctx, |ui| {
                    ui.label(format!("New password for \"{id}\" (min 6 chars):"));
                    ui.horizontal(|ui| {
                        let r = password_field(ui, &mut text, &mut shown);
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            done = Some(true);
                        }
                    });
                    ui.horizontal(|ui| {
                        if kit::button(ui, "OK", Tone::Primary).clicked() {
                            done = Some(true);
                        }
                        if kit::button(ui, "Cancel", Tone::Plain).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            done = Some(false);
                        }
                    });
                });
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
        assert_eq!(fmt_date(0.0), "Jan 1, 1970 00:00 UTC");
        assert_eq!(fmt_date(1_700_000_000_000.0), "Nov 14, 2023 22:13 UTC");
    }
}
