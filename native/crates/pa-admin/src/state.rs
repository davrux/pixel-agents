//! The overlay's state and its logic. Everything that is a decision lives here as a method
//! returning [`Intent`]s, so the flows are testable without drawing a pixel; `view.rs` only draws
//! this state and calls these methods.
//!
//! Replies are matched by call id against `pending`. A list answer that belongs to a tab the user
//! has since left is dropped (the one allowed deviation of editors.md 4.1: the web client rendered
//! a slow answer into whatever tab was open).

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use pa_kit::dialogs::{self, DialogResult, Outcome};
use pa_kit::{KitIntent, ModalStack};
use pa_net::routes::admin::ApiResult;
use serde_json::{Value, json};

use crate::calls::{self, fail_text};
use crate::lint::{QuoteCheck, Rejected, check_quotes};
use crate::model::{
    AdminUser, AdminZone, ArcadeGame, Cabinet, MeetingRoom, OidcSettings, TalkingQuotes,
    ZoneMembers, decode, list_of,
};
use crate::widgets::{AcUser, WidgetEvent, ZoneAdminsState, ZonePasswordState};
use crate::{AdminCall, Intent, Tab};

/// How long a `✓ Saved` mark shows (`flashSaved`, `main.ts:237-249`).
pub const FLASH: Duration = Duration::from_millis(1600);
/// The text every 403 list answer shows in a card.
pub const ADMINS_ONLY: &str = "This page is for administrators only.";

static LAST_TAB: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn tab_index(t: Tab) -> u8 {
    Tab::ALL.iter().position(|x| *x == t).unwrap_or(0) as u8
}

/// What the tab body shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// The first answer has not arrived; the view is empty.
    Loading,
    /// A 403: the "administrators only" card replaces the tab.
    Forbidden,
    /// Shown.
    Ready,
}

/// The toast line (one at a time, replaced, never auto-cleared).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    /// Text.
    pub text: String,
    /// Error style (`#f0a6a2`).
    pub err: bool,
}

/// The five connection inputs, in card order.
pub const OIDC_KEYS: [&str; 5] = ["issuer", "clientId", "redirectUri", "scopes", "adminRole"];

/// Sign-in tab state.
#[derive(Debug, Clone)]
pub struct OidcUi {
    /// The last answer.
    pub data: OidcSettings,
    /// The five inputs, in [`OIDC_KEYS`] order.
    pub inputs: [String; 5],
    /// Button label input.
    pub label: String,
    /// Offer the button.
    pub show_button: bool,
    /// Auto-redirect.
    pub auto_redirect: bool,
    /// `Save connection` is in flight.
    pub saving_conn: bool,
    /// `Save` of the button card is in flight.
    pub saving_pres: bool,
    /// The input the server named, to be focused on the next frame.
    pub focus: Option<usize>,
}

/// Quotes tab state.
#[derive(Debug, Clone)]
pub struct QuotesUi {
    /// Last saved text.
    pub saved: String,
    /// The text area.
    pub text: String,
    /// Longest quote (UTF-16 units).
    pub max_quote: usize,
    /// Longest text (UTF-16 units).
    pub max_text: usize,
    /// The live lint of `text`.
    pub check: QuoteCheck,
    /// The server's own list after a refused save; replaces the local one until the next input.
    pub server_rejected: Option<Vec<Rejected>>,
    /// Save is in flight.
    pub saving: bool,
}

impl QuotesUi {
    /// Re-runs the lint over the current text (on every input, and once at load).
    pub fn relint(&mut self) {
        self.check = check_quotes(&self.text, self.max_quote);
        self.server_rejected = None;
    }
    /// The text differs from the saved one.
    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }
    /// The problem list as shown.
    pub fn problems(&self) -> &[Rejected] {
        self.server_rejected
            .as_deref()
            .unwrap_or(&self.check.rejected)
    }
    /// `Save` is enabled: dirty, no rejected line, not in flight.
    pub fn can_save(&self) -> bool {
        self.dirty() && self.check.rejected.is_empty() && !self.saving
    }
}

/// One cabinet in a zone's detail.
#[derive(Debug, Clone)]
pub struct CabinetRow {
    /// The cabinet as the server last said.
    pub cab: Cabinet,
    /// The editor is open.
    pub open: bool,
    /// Ticked game ids.
    pub checked: BTreeSet<String>,
}

/// Cabinets of one zone.
#[derive(Debug, Clone)]
pub enum Cabinets {
    /// Requested.
    Loading,
    /// A failed load (a toast said so); nothing is listed.
    Failed,
    /// The rows.
    Loaded(Vec<CabinetRow>),
}

/// One open zone's detail panel (built when its row opens, rebuilt after a refresh).
pub struct ZoneDetail {
    /// Zone id.
    pub zone_id: String,
    /// `Transfer owner…` input, while that view is open.
    pub transfer: Option<String>,
    /// The owner `Actions` menu is open.
    pub menu_open: bool,
    /// Entry-password widget.
    pub password: ZonePasswordState,
    /// Zone-admins widget.
    pub admins: ZoneAdminsState,
    /// `GET .../members`; `None` while loading (and for a public zone, where it is not asked).
    pub members: Option<ZoneMembers>,
    /// `login id to add` input.
    pub acl_draft: String,
    /// Arcade cabinets.
    pub cabinets: Cabinets,
}

/// A confirm or prompt in flight and what to do with its answer.
enum Follow {
    ResetPassword(String),
    Disable(String),
    ResetTotp(String),
    DeleteUser(String),
    EndRoom(String),
}

enum Pending {
    Whoami,
    Users {
        epoch: u64,
        full: bool,
    },
    Zones {
        epoch: u64,
    },
    ZoneRefresh {
        zone_id: String,
    },
    Meetings {
        epoch: u64,
    },
    Catalog,
    ArcadeDefaults {
        epoch: u64,
    },
    Quotes {
        epoch: u64,
    },
    Oidc {
        epoch: u64,
    },
    CreateUser,
    Role {
        user: String,
    },
    ResetPassword {
        user: String,
    },
    SetDisabled {
        user: String,
        disabling: bool,
    },
    ResetTotp {
        user: String,
    },
    DeleteUser {
        user: String,
    },
    TakeOwnership {
        zone: String,
        label: String,
    },
    SetOwner {
        zone: String,
        label: String,
    },
    ClearOwner {
        zone: String,
        label: String,
    },
    SetPrivate {
        zone: String,
        label: String,
    },
    Members {
        zone: String,
    },
    AclAdd {
        zone: String,
    },
    AclRemove {
        zone: String,
    },
    Cabinets {
        zone: String,
    },
    CabinetSave {
        zone: String,
        key: String,
        label: String,
        ids: Vec<String>,
    },
    CabinetReset {
        zone: String,
        key: String,
        label: String,
    },
    SaveDefaults {
        n: usize,
        m: usize,
    },
    DeleteRoom,
    SaveQuotes,
    SaveConn,
    SavePres,
}

/// Overlay state.
pub struct AdminState {
    /// Current tab (also remembered for the next time the overlay opens, for the process).
    pub tab: Tab,
    /// What the body shows.
    pub body: Body,
    /// The toast line.
    pub toast: Option<Toast>,
    /// The configured SERVER origin (`Copy link` uses it, never the page's).
    pub origin: String,
    /// Who is signed in (`whoami`); `None` disables `Take ownership`.
    pub me: Option<(String, String)>,
    /// Accounts.
    pub users: Vec<AdminUser>,
    /// Zones.
    pub zones: Vec<AdminZone>,
    /// Meeting rooms.
    pub rooms: Vec<MeetingRoom>,
    /// The arcade catalog.
    pub games: Vec<ArcadeGame>,
    /// Whether the catalog request has been answered at least once.
    pub catalog_answered: bool,
    /// The global default games, once loaded.
    pub default_games: Option<BTreeSet<String>>,
    /// The answer named no list ("absent means every game"), so the set follows the catalog.
    defaults_absent: bool,
    /// Create-account inputs: login id, password, role index (0 = User, 1 = Admin).
    pub create: (String, String, usize),
    /// The open zone (accordion: at most one).
    pub open_zone: Option<ZoneDetail>,
    /// Quotes tab.
    pub quotes: Option<QuotesUi>,
    /// Sign-in tab.
    pub oidc: Option<OidcUi>,
    /// `✓ Saved` marks: area key, text, until.
    pub flash: Vec<(String, String, Instant)>,
    pub(crate) modals: ModalStack,
    dialogs: Vec<(Outcome, Follow)>,
    pending: HashMap<u64, Pending>,
    epoch: u64,
    started: bool,
}

impl Default for AdminState {
    fn default() -> Self {
        Self::new("")
    }
}

impl AdminState {
    /// A closed-over-nothing fresh overlay state. `origin` is the configured server origin.
    pub fn new(origin: &str) -> AdminState {
        let last = LAST_TAB.load(std::sync::atomic::Ordering::Relaxed) as usize;
        AdminState {
            tab: Tab::ALL.get(last).copied().unwrap_or_default(),
            body: Body::Loading,
            toast: None,
            origin: origin.to_owned(),
            me: None,
            users: Vec::new(),
            zones: Vec::new(),
            rooms: Vec::new(),
            games: Vec::new(),
            catalog_answered: false,
            default_games: None,
            defaults_absent: false,
            create: (String::new(), String::new(), 0),
            open_zone: None,
            quotes: None,
            oidc: None,
            flash: Vec::new(),
            modals: ModalStack::default(),
            dialogs: Vec::new(),
            pending: HashMap::new(),
            epoch: 0,
            started: false,
        }
    }

    // ---- plumbing --------------------------------------------------------------------------

    fn send(&mut self, c: AdminCall, p: Pending) -> Intent {
        self.pending.insert(c.id, p);
        Intent::Admin(c)
    }

    fn toast(&mut self, text: impl Into<String>, err: bool) {
        self.toast = Some(Toast {
            text: text.into(),
            err,
        });
    }

    fn fail(&mut self, prefix: &str, error: Option<&str>) {
        let t = fail_text(prefix, error);
        self.toast(t, true);
    }

    fn flash(&mut self, area: &str, text: &str) {
        self.flash.retain(|(a, _, _)| a != area);
        self.flash
            .push((area.to_owned(), text.to_owned(), Instant::now() + FLASH));
    }

    /// The `✓ Saved` mark of an area, while it shows.
    pub fn flash_of(&self, area: &str) -> Option<&str> {
        let now = Instant::now();
        self.flash
            .iter()
            .find(|(a, _, until)| a == area && *until > now)
            .map(|(_, t, _)| t.as_str())
    }

    /// The soonest moment a flash mark disappears (for `request_repaint_after`).
    pub fn next_flash_end(&self) -> Option<Duration> {
        let now = Instant::now();
        self.flash
            .iter()
            .filter_map(|(_, _, u)| u.checked_duration_since(now))
            .min()
    }

    /// The current epoch (a tab load carries it; an older answer is dropped).
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The first frame: `whoami` once, in parallel with the tab's own load.
    pub fn start(&mut self) -> Vec<Intent> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        let mut out = vec![self.send(calls::whoami(), Pending::Whoami)];
        out.extend(self.load_tab());
        out
    }

    /// Selecting a tab: the whole body re-renders and refetches (no cache but the arcade catalog).
    pub fn select_tab(&mut self, tab: Tab) -> Vec<Intent> {
        self.tab = tab;
        LAST_TAB.store(tab_index(tab), std::sync::atomic::Ordering::Relaxed);
        self.body = Body::Loading;
        self.open_zone = None;
        self.load_tab()
    }

    /// Re-fetches the current tab's data, keeping what it shows until the answer arrives.
    pub fn reload(&mut self) -> Vec<Intent> {
        self.load_tab()
    }

    fn load_tab(&mut self) -> Vec<Intent> {
        self.epoch += 1;
        let epoch = self.epoch;
        match self.tab {
            Tab::Users => {
                vec![self.send(calls::list_users(), Pending::Users { epoch, full: true })]
            }
            Tab::Zones => vec![
                self.send(calls::list_zones(), Pending::Zones { epoch }),
                self.send(calls::list_users(), Pending::Users { epoch, full: false }),
            ],
            Tab::Meetings => {
                vec![self.send(calls::list_meeting_rooms(), Pending::Meetings { epoch })]
            }
            Tab::Arcade => {
                let mut v = self.ensure_catalog();
                v.push(self.send(
                    calls::get_arcade_default_games(),
                    Pending::ArcadeDefaults { epoch },
                ));
                v
            }
            Tab::Quotes => vec![self.send(calls::get_talking_quotes(), Pending::Quotes { epoch })],
            Tab::SignIn => vec![self.send(calls::get_oidc(), Pending::Oidc { epoch })],
        }
    }

    /// `ensureArcadeGames`: fetched once per process (a failed fetch is retried next time).
    fn ensure_catalog(&mut self) -> Vec<Intent> {
        if !self.games.is_empty() {
            self.catalog_answered = true;
            return Vec::new();
        }
        if self.pending.values().any(|p| matches!(p, Pending::Catalog)) {
            return Vec::new();
        }
        self.catalog_answered = false;
        vec![self.send(calls::arcade_catalog(), Pending::Catalog)]
    }

    /// Whether the arcade tab has everything it needs to draw.
    pub fn arcade_ready(&self) -> bool {
        self.default_games.is_some() && self.catalog_answered
    }

    /// The login-id autocomplete's users (`label = username || userId`).
    pub fn ac_users(&self) -> Vec<AcUser> {
        self.users
            .iter()
            .map(|u| AcUser {
                user_id: u.user_id.clone(),
                label: u.label().to_owned(),
                is_admin: u.is_admin(),
            })
            .collect()
    }

    /// The zone by id.
    pub fn zone(&self, id: &str) -> Option<&AdminZone> {
        self.zones.iter().find(|z| z.id == id)
    }

    fn uniform_list_failure(&mut self, epoch: u64, r: &ApiResult) -> Option<Vec<Intent>> {
        if epoch != self.epoch {
            return Some(Vec::new());
        }
        match r.status {
            401 => Some(vec![Intent::Reauth]),
            403 => {
                self.body = Body::Forbidden;
                Some(Vec::new())
            }
            _ => None,
        }
    }

    // ---- replies ---------------------------------------------------------------------------

    /// Feeds a route answer; returns the follow-up intents (a refetch after a mutation).
    pub fn on_reply(&mut self, id: u64, r: ApiResult) -> Vec<Intent> {
        // The embedded widgets own their calls.
        if let Some(d) = &mut self.open_zone {
            if d.password.owns(id) {
                let ev = d.password.on_reply(id, &r);
                let zone = d.zone_id.clone();
                return self.widget_event(&zone, ev);
            }
            if d.admins.owns(id) {
                let ev = d.admins.on_reply(id, &r);
                let zone = d.zone_id.clone();
                return self.widget_event(&zone, ev);
            }
        }
        let Some(p) = self.pending.remove(&id) else {
            return Vec::new();
        };
        let data = r.data.clone().unwrap_or_else(|| json!({}));
        let err = r.error.as_deref();
        match p {
            Pending::Whoami => {
                if r.ok {
                    let uid = data.get("userId").and_then(Value::as_str);
                    let name = data.get("name").and_then(Value::as_str);
                    if let (Some(u), Some(n)) = (uid, name) {
                        self.me = Some((u.to_owned(), n.to_owned()));
                    }
                }
                Vec::new()
            }
            Pending::Users { epoch, full } => {
                if epoch != self.epoch {
                    return Vec::new();
                }
                if full {
                    if let Some(v) = self.uniform_list_failure(epoch, &r) {
                        return v;
                    }
                    self.users = list_of(&data, "users");
                    self.body = Body::Ready;
                } else if r.ok {
                    self.users = list_of(&data, "users");
                }
                Vec::new()
            }
            Pending::Zones { epoch } => {
                if let Some(v) = self.uniform_list_failure(epoch, &r) {
                    return v;
                }
                self.zones = list_of(&data, "zones");
                self.body = Body::Ready;
                Vec::new()
            }
            Pending::ZoneRefresh { zone_id } => {
                if !r.ok {
                    return Vec::new();
                }
                self.zones = list_of(&data, "zones");
                if self.zone(&zone_id).is_none() {
                    return Vec::new();
                }
                if self
                    .open_zone
                    .as_ref()
                    .is_some_and(|d| d.zone_id == zone_id)
                {
                    return self.open_detail(&zone_id);
                }
                Vec::new()
            }
            Pending::Meetings { epoch } => {
                if let Some(v) = self.uniform_list_failure(epoch, &r) {
                    return v;
                }
                self.rooms = list_of(&data, "rooms");
                self.body = Body::Ready;
                Vec::new()
            }
            Pending::Catalog => {
                if r.ok {
                    self.games = list_of::<ArcadeGame>(&data, "games");
                    if self.defaults_absent {
                        self.default_games =
                            Some(self.games.iter().map(|g| g.id.clone()).collect());
                    }
                }
                self.catalog_answered = true;
                Vec::new()
            }
            Pending::ArcadeDefaults { epoch } => {
                if let Some(v) = self.uniform_list_failure(epoch, &r) {
                    return v;
                }
                // `def.data?.gameIds ?? games.map(id)`: absent means every game.
                let ids = data.get("gameIds").and_then(Value::as_array).map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect::<BTreeSet<String>>()
                });
                self.defaults_absent = ids.is_none();
                self.default_games =
                    Some(ids.unwrap_or_else(|| self.games.iter().map(|g| g.id.clone()).collect()));
                self.body = Body::Ready;
                Vec::new()
            }
            Pending::Quotes { epoch } => {
                if let Some(v) = self.uniform_list_failure(epoch, &r) {
                    return v;
                }
                if !r.ok {
                    self.fail("Load quotes", err);
                    self.quotes = None;
                    self.body = Body::Ready;
                    return Vec::new();
                }
                let q: TalkingQuotes = decode(&data);
                let mut ui = QuotesUi {
                    saved: q.text.clone(),
                    text: q.text,
                    max_quote: q.max_quote_length,
                    max_text: q.max_text_length,
                    check: QuoteCheck::default(),
                    server_rejected: None,
                    saving: false,
                };
                ui.relint();
                self.quotes = Some(ui);
                self.body = Body::Ready;
                Vec::new()
            }
            Pending::Oidc { epoch } => {
                if let Some(v) = self.uniform_list_failure(epoch, &r) {
                    return v;
                }
                if !r.ok {
                    self.fail("Load sign-in settings", err);
                    self.oidc = None;
                    self.body = Body::Ready;
                    return Vec::new();
                }
                let d: OidcSettings = decode(&data);
                let c = &d.connection;
                self.oidc = Some(OidcUi {
                    inputs: [
                        c.issuer.override_value.clone(),
                        c.client_id.override_value.clone(),
                        c.redirect_uri.override_value.clone(),
                        c.scopes.override_value.clone(),
                        c.admin_role.override_value.clone(),
                    ],
                    label: d.presentation.label.clone().unwrap_or_default(),
                    show_button: d.presentation.show_button,
                    auto_redirect: d.presentation.auto_redirect,
                    saving_conn: false,
                    saving_pres: false,
                    focus: None,
                    data: d,
                });
                self.body = Body::Ready;
                Vec::new()
            }
            Pending::CreateUser => {
                if r.ok {
                    let uid = data
                        .pointer("/user/userId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    self.toast(format!("Created \"{uid}\"."), false);
                    self.create.0.clear();
                    self.create.1.clear();
                    self.reload()
                } else {
                    self.fail("Create", err);
                    Vec::new()
                }
            }
            Pending::Role { user } => {
                if r.ok {
                    let role = data
                        .pointer("/user/role")
                        .and_then(Value::as_str)
                        .unwrap_or("user");
                    self.toast(format!("\"{user}\" is now {}.", role_label(role)), false);
                    self.reload()
                } else {
                    // The select is drawn from `users`, which did not change: it reverts by itself.
                    self.fail("Change role", err);
                    Vec::new()
                }
            }
            Pending::ResetPassword { user } => {
                if r.ok {
                    self.toast(format!("Password reset for \"{user}\"."), false);
                } else {
                    self.fail("Reset password", err);
                }
                Vec::new()
            }
            Pending::SetDisabled { user, disabling } => {
                if r.ok {
                    self.toast(
                        format!(
                            "\"{user}\" {}.",
                            if disabling { "disabled" } else { "re-enabled" }
                        ),
                        false,
                    );
                    self.reload()
                } else {
                    self.fail(if disabling { "Disable" } else { "Enable" }, err);
                    Vec::new()
                }
            }
            Pending::ResetTotp { user } => {
                if r.ok {
                    self.toast(format!("Two-factor sign-in reset for \"{user}\"."), false);
                    self.reload()
                } else {
                    self.fail("Reset 2FA", err);
                    Vec::new()
                }
            }
            Pending::DeleteUser { user } => {
                if r.ok {
                    self.toast(format!("Deleted \"{user}\"."), false);
                    self.reload()
                } else {
                    self.fail("Delete", err);
                    Vec::new()
                }
            }
            Pending::TakeOwnership { zone, label } => {
                self.owner_result(&r, "Take ownership", zone, format!("You now own {label}."))
            }
            Pending::SetOwner { zone, label } => {
                let name = data
                    .get("ownerName")
                    .and_then(Value::as_str)
                    .unwrap_or("undefined");
                let msg = format!("{label} is now owned by {name}.");
                self.owner_result(&r, "Set owner", zone, msg)
            }
            Pending::ClearOwner { zone, label } => self.owner_result(
                &r,
                "Clear owner",
                zone,
                format!("{label} is now ownerless."),
            ),
            Pending::SetPrivate { zone, label } => {
                if r.ok {
                    let now = data
                        .get("private")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    self.toast(
                        format!("{label} is now {}.", if now { "private" } else { "public" }),
                        false,
                    );
                    vec![self.send(calls::list_zones(), Pending::ZoneRefresh { zone_id: zone })]
                } else {
                    self.fail("Set private", err);
                    Vec::new()
                }
            }
            Pending::Members { zone } => {
                if let Some(d) = self.open_zone.as_mut().filter(|d| d.zone_id == zone) {
                    d.members = Some(if r.ok {
                        decode(&data)
                    } else {
                        ZoneMembers::default()
                    });
                }
                Vec::new()
            }
            Pending::AclAdd { zone } => {
                if r.ok {
                    if let Some(d) = self.open_zone.as_mut().filter(|d| d.zone_id == zone) {
                        d.acl_draft.clear();
                    }
                    self.members_request(&zone)
                } else {
                    self.fail("Add", err);
                    Vec::new()
                }
            }
            Pending::AclRemove { zone } => {
                if r.ok {
                    self.members_request(&zone)
                } else {
                    self.fail("Remove", err);
                    Vec::new()
                }
            }
            Pending::Cabinets { zone } => {
                if !r.ok {
                    self.fail("Load arcade cabinets", err);
                    if let Some(d) = self.open_zone.as_mut().filter(|d| d.zone_id == zone) {
                        d.cabinets = Cabinets::Failed;
                    }
                    return Vec::new();
                }
                let rows = list_of::<Cabinet>(&data, "cabinets")
                    .into_iter()
                    .map(|cab| CabinetRow {
                        checked: cab.effective.iter().cloned().collect(),
                        cab,
                        open: false,
                    })
                    .collect();
                if let Some(d) = self.open_zone.as_mut().filter(|d| d.zone_id == zone) {
                    d.cabinets = Cabinets::Loaded(rows);
                }
                Vec::new()
            }
            Pending::CabinetSave {
                zone,
                key,
                label,
                ids,
            } => {
                if !r.ok {
                    self.fail("Save cabinet games", err);
                    return Vec::new();
                }
                let eff = effective_of(&data).unwrap_or_else(|| ids.clone());
                if let Some(row) = self.cabinet_mut(&zone, &key) {
                    row.cab.override_games = Some(ids);
                    row.cab.effective = eff;
                }
                self.flash(&format!("cab:{zone}:{key}"), "✓ Saved");
                self.toast(format!("Saved \"{label}\"."), false);
                Vec::new()
            }
            Pending::CabinetReset { zone, key, label } => {
                if !r.ok {
                    self.fail("Reset cabinet games", err);
                    return Vec::new();
                }
                let eff = effective_of(&data);
                if let Some(row) = self.cabinet_mut(&zone, &key) {
                    row.cab.override_games = None;
                    if let Some(e) = eff {
                        row.cab.effective = e;
                    }
                    row.checked = row.cab.effective.iter().cloned().collect();
                }
                self.flash(&format!("cab:{zone}:{key}"), "✓ Reset");
                self.toast(format!("\"{label}\" reset to the default list."), false);
                Vec::new()
            }
            Pending::SaveDefaults { n, m } => {
                if r.ok {
                    self.flash("defaults", "✓ Saved");
                    self.toast(format!("Default games saved ({n}/{m})."), false);
                } else {
                    self.fail("Save default games", err);
                }
                Vec::new()
            }
            Pending::DeleteRoom => {
                if r.ok {
                    self.toast("Meeting room deleted.", false);
                    self.reload()
                } else {
                    self.fail("Delete", err);
                    Vec::new()
                }
            }
            Pending::SaveQuotes => {
                let ok_data = r.ok && r.data.is_some();
                if ok_data {
                    let text = data
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let count = data.get("count").and_then(Value::as_u64).unwrap_or(0);
                    if let Some(q) = &mut self.quotes {
                        q.saved.clone_from(&text);
                        q.text = text;
                        q.saving = false;
                        q.relint();
                    }
                    self.flash("quotes", "✓ Saved");
                    self.toast(format!("Quotes saved ({count})."), false);
                } else {
                    let rejected = parse_rejected(&data);
                    if let Some(q) = &mut self.quotes {
                        q.saving = false;
                        if let Some(list) = rejected.filter(|l| !l.is_empty()) {
                            q.server_rejected = Some(list);
                        }
                    }
                    self.fail("Save quotes", err);
                }
                Vec::new()
            }
            Pending::SaveConn => {
                if let Some(o) = &mut self.oidc {
                    o.saving_conn = false;
                }
                if !r.ok {
                    let field = data.get("field").and_then(Value::as_str);
                    if let (Some(f), Some(o)) = (field, &mut self.oidc)
                        && let Some(i) = OIDC_KEYS.iter().position(|k| *k == f)
                    {
                        o.focus = Some(i);
                    }
                    let text = r
                        .error
                        .clone()
                        .unwrap_or_else(|| "Could not save the provider connection.".to_owned());
                    self.toast(text, true);
                    return Vec::new();
                }
                self.flash("conn", "✓ Saved");
                let configured = data
                    .get("configured")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.toast(
                    if configured {
                        "Provider connection saved."
                    } else {
                        "Saved — single sign-on is still incomplete."
                    },
                    false,
                );
                // Re-read: the sources, the secret line and the warnings all change.
                self.reload()
            }
            Pending::SavePres => {
                if let Some(o) = &mut self.oidc {
                    o.saving_pres = false;
                }
                if !(r.ok && r.data.is_some()) {
                    self.fail("Save sign-in settings", err);
                    return Vec::new();
                }
                let label = data
                    .pointer("/presentation/label")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if let Some(o) = &mut self.oidc {
                    o.label = label;
                }
                self.flash("pres", "✓ Saved");
                self.toast("Sign-in settings saved.", false);
                Vec::new()
            }
        }
    }

    fn owner_result(
        &mut self,
        r: &ApiResult,
        prefix: &str,
        zone: String,
        ok_text: String,
    ) -> Vec<Intent> {
        if r.ok {
            self.toast(ok_text, false);
            vec![self.send(calls::list_zones(), Pending::ZoneRefresh { zone_id: zone })]
        } else {
            self.fail(prefix, r.error.as_deref());
            Vec::new()
        }
    }

    fn widget_event(&mut self, zone: &str, ev: Option<WidgetEvent>) -> Vec<Intent> {
        match ev {
            Some(WidgetEvent::PasswordChanged { .. }) => {
                vec![self.send(
                    calls::list_zones(),
                    Pending::ZoneRefresh {
                        zone_id: zone.to_owned(),
                    },
                )]
            }
            Some(WidgetEvent::Failed { action, error }) => {
                self.fail(action, error.as_deref());
                Vec::new()
            }
            None => Vec::new(),
        }
    }

    fn cabinet_mut(&mut self, zone: &str, key: &str) -> Option<&mut CabinetRow> {
        match &mut self
            .open_zone
            .as_mut()
            .filter(|d| d.zone_id == zone)?
            .cabinets
        {
            Cabinets::Loaded(rows) => rows.iter_mut().find(|r| r.cab.key == key),
            _ => None,
        }
    }

    fn members_request(&mut self, zone: &str) -> Vec<Intent> {
        vec![self.send(
            calls::zone_members(zone),
            Pending::Members {
                zone: zone.to_owned(),
            },
        )]
    }

    // ---- users -----------------------------------------------------------------------------

    /// `Create`: login id trimmed, password as typed, role from the select.
    pub fn create_user(&mut self) -> Vec<Intent> {
        let role = if self.create.2 == 1 { "admin" } else { "user" };
        let c = calls::create_user(pa_shared::js::trim(&self.create.0), &self.create.1, role);
        vec![self.send(c, Pending::CreateUser)]
    }

    /// The role select changed to `role` (`admin` or `user`).
    pub fn set_role(&mut self, user: &str, role: &str) -> Vec<Intent> {
        let c = calls::update_user(user, json!({"role": role}));
        vec![self.send(
            c,
            Pending::Role {
                user: user.to_owned(),
            },
        )]
    }

    fn push_dialog(&mut self, modal: Box<dyn pa_kit::Modal>, out: Outcome, follow: Follow) {
        self.modals.push(modal);
        self.dialogs.push((out, follow));
    }

    /// `Reset password`: the masked prompt with reveal and dice.
    pub fn prompt_reset_password(&mut self, user: &str) {
        let out = dialogs::outcome();
        let title = format!("New password for \"{user}\" (min 6 chars):");
        let modal = dialogs::password_prompt(&title, true, None, out.clone());
        self.push_dialog(modal, out, Follow::ResetPassword(user.to_owned()));
    }

    /// `Disable` (confirmed) or `Enable` (asks nothing).
    pub fn toggle_disabled(&mut self, user: &AdminUser) -> Vec<Intent> {
        if user.disabled {
            return self.send_disabled(&user.user_id, false);
        }
        let out = dialogs::outcome();
        let msg = format!(
            "Disable account \"{}\"? They'll be signed out and can't log in — their meeting rooms stop working too, until re-enabled.",
            user.user_id
        );
        let modal = dialogs::confirm("Disable account", &msg, "Disable", true, out.clone());
        self.push_dialog(modal, out, Follow::Disable(user.user_id.clone()));
        Vec::new()
    }

    fn send_disabled(&mut self, user: &str, disabling: bool) -> Vec<Intent> {
        let c = calls::update_user(user, json!({"disabled": disabling}));
        vec![self.send(
            c,
            Pending::SetDisabled {
                user: user.to_owned(),
                disabling,
            },
        )]
    }

    /// `Reset 2FA` (confirmed).
    pub fn prompt_reset_totp(&mut self, user: &str) {
        let out = dialogs::outcome();
        let msg = format!(
            "Turn off two-factor sign-in for \"{user}\"? Their password alone will sign them in until they set it up again."
        );
        let modal = dialogs::confirm("Reset 2FA", &msg, "Reset 2FA", true, out.clone());
        self.push_dialog(modal, out, Follow::ResetTotp(user.to_owned()));
    }

    /// `Delete` (confirmed).
    pub fn prompt_delete_user(&mut self, user: &str) {
        let out = dialogs::outcome();
        let msg = format!(
            "Delete account \"{user}\"? This removes its avatar, meeting rooms and room assignments."
        );
        let modal = dialogs::confirm("Delete account", &msg, "Delete", true, out.clone());
        self.push_dialog(modal, out, Follow::DeleteUser(user.to_owned()));
    }

    /// `Delete` of a meeting room (`End room`, confirmed).
    pub fn prompt_end_room(&mut self, room: &MeetingRoom) {
        let out = dialogs::outcome();
        let name = match room.label.as_deref() {
            Some(l) if !l.is_empty() => l,
            _ => &room.slug,
        };
        let msg = format!(
            "End the meeting room \"{name}\" (owner: {}) now? The link stops working immediately.",
            room.owner_name
        );
        let modal = dialogs::confirm("End meeting room", &msg, "End room", true, out.clone());
        self.push_dialog(modal, out, Follow::EndRoom(room.slug.clone()));
    }

    /// Collects the answers of closed dialogs and acts on them. Called every frame after the
    /// modal stack ran.
    pub fn poll_dialogs(&mut self) -> Vec<Intent> {
        let mut done = Vec::new();
        let mut i = 0;
        while i < self.dialogs.len() {
            let r = self.dialogs[i]
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            match r {
                Some(r) => {
                    let (_, f) = self.dialogs.remove(i);
                    done.push((f, r));
                }
                None => i += 1,
            }
        }
        let mut out = Vec::new();
        for (f, r) in done {
            let DialogResult::Ok(vals) = r else { continue };
            match f {
                Follow::ResetPassword(u) => {
                    // No length pre-check: the server's 400 `weak password` is what shows.
                    let pw = vals.into_iter().next().unwrap_or_default();
                    let c = calls::update_user(&u, json!({"password": pw}));
                    out.push(self.send(c, Pending::ResetPassword { user: u }));
                }
                Follow::Disable(u) => out.extend(self.send_disabled(&u, true)),
                Follow::ResetTotp(u) => {
                    let c = calls::update_user(&u, json!({"resetTotp": true}));
                    out.push(self.send(c, Pending::ResetTotp { user: u }));
                }
                Follow::DeleteUser(u) => {
                    let c = calls::delete_user(&u);
                    out.push(self.send(c, Pending::DeleteUser { user: u }));
                }
                Follow::EndRoom(slug) => {
                    let c = calls::delete_meeting_room(&slug);
                    out.push(self.send(c, Pending::DeleteRoom));
                }
            }
        }
        out
    }

    /// Whether a dialog is open above the overlay.
    pub fn dialog_open(&self) -> bool {
        self.modals.is_open()
    }

    // ---- zones -----------------------------------------------------------------------------

    /// Click on a zone row: the accordion opens it and closes any other, or closes it.
    pub fn toggle_zone(&mut self, id: &str) -> Vec<Intent> {
        if self.open_zone.as_ref().is_some_and(|d| d.zone_id == id) {
            self.open_zone = None;
            return Vec::new();
        }
        self.open_detail(id)
    }

    /// Builds (or rebuilds) the detail panel of `id` and starts what it loads on its own.
    fn open_detail(&mut self, id: &str) -> Vec<Intent> {
        let Some(z) = self.zone(id).cloned() else {
            return Vec::new();
        };
        let mut password = ZonePasswordState::new(id, z.locked);
        password.inline_errors = false;
        password.admin_look = true;
        let mut admins = ZoneAdminsState::new(id);
        admins.inline_errors = false;
        admins.admin_look = true;
        self.open_zone = Some(ZoneDetail {
            zone_id: id.to_owned(),
            transfer: None,
            menu_open: false,
            password,
            admins,
            members: None,
            acl_draft: String::new(),
            cabinets: Cabinets::Loading,
        });
        let mut out = Vec::new();
        if z.private {
            out.extend(self.members_request(id));
        }
        out.extend(self.ensure_catalog());
        out.push(self.send(
            calls::list_arcade_cabinets(id),
            Pending::Cabinets {
                zone: id.to_owned(),
            },
        ));
        out
    }

    /// `Take ownership` (needs `whoami`).
    pub fn take_ownership(&mut self, zone: &AdminZone) -> Vec<Intent> {
        let Some((me, _)) = self.me.clone() else {
            return Vec::new();
        };
        let c = calls::set_zone_owner(&zone.id, Some(&me));
        vec![self.send(
            c,
            Pending::TakeOwnership {
                zone: zone.id.clone(),
                label: zone.label.clone(),
            },
        )]
    }

    /// `Set owner` of the transfer view: an input that is empty after trimming does nothing.
    pub fn set_owner(&mut self, zone: &AdminZone, input: &str) -> Vec<Intent> {
        let who = pa_shared::js::trim(input);
        if who.is_empty() {
            return Vec::new();
        }
        let c = calls::set_zone_owner(&zone.id, Some(who));
        vec![self.send(
            c,
            Pending::SetOwner {
                zone: zone.id.clone(),
                label: zone.label.clone(),
            },
        )]
    }

    /// `Clear owner`.
    pub fn clear_owner(&mut self, zone: &AdminZone) -> Vec<Intent> {
        let c = calls::set_zone_owner(&zone.id, None);
        vec![self.send(
            c,
            Pending::ClearOwner {
                zone: zone.id.clone(),
                label: zone.label.clone(),
            },
        )]
    }

    /// `Make private` / `Make public`.
    pub fn toggle_private(&mut self, zone: &AdminZone) -> Vec<Intent> {
        let c = calls::set_zone_private(&zone.id, !zone.private);
        vec![self.send(
            c,
            Pending::SetPrivate {
                zone: zone.id.clone(),
                label: zone.label.clone(),
            },
        )]
    }

    /// `+ Add to access list`: an empty input is ignored.
    pub fn acl_add(&mut self, zone: &str, input: &str) -> Vec<Intent> {
        let who = pa_shared::js::trim(input);
        if who.is_empty() {
            return Vec::new();
        }
        let c = calls::add_zone_acl(zone, who);
        vec![self.send(
            c,
            Pending::AclAdd {
                zone: zone.to_owned(),
            },
        )]
    }

    /// `Remove` from the access list.
    pub fn acl_remove(&mut self, zone: &str, user: &str) -> Vec<Intent> {
        let c = calls::remove_zone_acl(zone, user);
        vec![self.send(
            c,
            Pending::AclRemove {
                zone: zone.to_owned(),
            },
        )]
    }

    /// `Save` of one cabinet: the ticked ids in catalog order.
    pub fn save_cabinet(&mut self, zone: &str, key: &str) -> Vec<Intent> {
        let games: Vec<String> = self.games.iter().map(|g| g.id.clone()).collect();
        let Some(row) = self.cabinet_mut(zone, key) else {
            return Vec::new();
        };
        let ids: Vec<String> = games
            .into_iter()
            .filter(|g| row.checked.contains(g))
            .collect();
        let label = row.cab.label();
        let c = calls::set_arcade_cabinet_games(zone, key, Some(&ids));
        vec![self.send(
            c,
            Pending::CabinetSave {
                zone: zone.to_owned(),
                key: key.to_owned(),
                label,
                ids,
            },
        )]
    }

    /// `Use default` of one cabinet.
    pub fn reset_cabinet(&mut self, zone: &str, key: &str) -> Vec<Intent> {
        let Some(row) = self.cabinet_mut(zone, key) else {
            return Vec::new();
        };
        let label = row.cab.label();
        let c = calls::set_arcade_cabinet_games(zone, key, None);
        vec![self.send(
            c,
            Pending::CabinetReset {
                zone: zone.to_owned(),
                key: key.to_owned(),
                label,
            },
        )]
    }

    // ---- meetings, arcade, quotes, sign-in -----------------------------------------------

    /// `Copy link` against the SERVER origin; the clipboard write is pa-app's.
    pub fn copy_link(&mut self, slug: &str) -> Vec<Intent> {
        self.toast("Link copied to clipboard.", false);
        vec![Intent::Kit(KitIntent::Copy(calls::meeting_link(
            &self.origin,
            slug,
        )))]
    }

    /// The clipboard refused: the link itself is shown instead.
    pub fn copy_failed(&mut self, link: &str) {
        self.toast(link, false);
    }

    /// `Save` of the global default games (the ticked ids in catalog order).
    pub fn save_default_games(&mut self) -> Vec<Intent> {
        let checked = self.default_games.clone().unwrap_or_default();
        let ids: Vec<String> = self
            .games
            .iter()
            .filter(|g| checked.contains(&g.id))
            .map(|g| g.id.clone())
            .collect();
        let n = ids.len();
        let m = self.games.len();
        let c = calls::set_arcade_default_games(&ids);
        vec![self.send(c, Pending::SaveDefaults { n, m })]
    }

    /// `Save` of the quotes (the area's text, as typed).
    pub fn save_quotes(&mut self) -> Vec<Intent> {
        let Some(q) = &mut self.quotes else {
            return Vec::new();
        };
        q.saving = true;
        let c = calls::set_talking_quotes(&q.text);
        vec![self.send(c, Pending::SaveQuotes)]
    }

    /// `Revert`.
    pub fn revert_quotes(&mut self) {
        if let Some(q) = &mut self.quotes {
            q.text.clone_from(&q.saved);
            q.relint();
        }
    }

    /// `Save connection`: all five inputs, trimmed.
    pub fn save_connection(&mut self) -> Vec<Intent> {
        let Some(o) = &mut self.oidc else {
            return Vec::new();
        };
        o.saving_conn = true;
        let t = |i: usize| pa_shared::js::trim(&o.inputs[i]).to_owned();
        let patch = json!({
            "issuer": t(0), "clientId": t(1), "redirectUri": t(2), "scopes": t(3), "adminRole": t(4),
        });
        let c = calls::set_oidc(patch);
        vec![self.send(c, Pending::SaveConn)]
    }

    /// `Save` of the button card: `label` is null when empty after trimming, otherwise untrimmed.
    pub fn save_presentation(&mut self) -> Vec<Intent> {
        let Some(o) = &mut self.oidc else {
            return Vec::new();
        };
        o.saving_pres = true;
        let label = if pa_shared::js::trim(&o.label).is_empty() {
            Value::Null
        } else {
            Value::String(o.label.clone())
        };
        let patch =
            json!({"label": label, "showButton": o.show_button, "autoRedirect": o.auto_redirect});
        let c = calls::set_oidc(patch);
        vec![self.send(c, Pending::SavePres)]
    }
}

/// `ROLE_LABEL`.
pub fn role_label(role: &str) -> &'static str {
    if role == "admin" { "Admin" } else { "User" }
}

fn effective_of(data: &Value) -> Option<Vec<String>> {
    data.get("effective").and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect()
    })
}

fn parse_rejected(data: &Value) -> Option<Vec<Rejected>> {
    let arr = data.get("rejected")?.as_array()?;
    Some(
        arr.iter()
            .map(|r| Rejected {
                line: r.get("line").and_then(Value::as_u64).unwrap_or(0) as usize,
                text: r
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                why: r
                    .get("why")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
            .collect(),
    )
}

/// `In use: <typed>` / `From the deployment: <env>` / `Not set anywhere yet.` of a connection
/// field's source line.
pub fn source_line(typed: &str, env: &str) -> String {
    let typed = pa_shared::js::trim(typed);
    if !typed.is_empty() {
        format!(
            "In use: {typed}{}",
            if env.is_empty() {
                ""
            } else {
                " (overrides the deployment)"
            }
        )
    } else if !env.is_empty() {
        format!("From the deployment: {env}")
    } else {
        "Not set anywhere yet.".to_owned()
    }
}
