//! The widgets the Space panel embeds (pa-ui-menus): the zone entry-password editor (EDITORS-13),
//! the zone-admins list (EDITORS-14, UI-86) and the login-id autocomplete (EDITORS-23, UI-85).
//!
//! Both zone widgets are callable by the zone's owner as well as a global admin (the server's
//! `zoneCapabilityAuth` decides), so neither assumes the overlay. They are state structs: the host
//! keeps one per open zone, calls `show` every frame, routes replies with `owns` / `on_reply`, and
//! either lets the widget draw its own `<Action> failed: <error>.` line (the in-game panel,
//! `inline_errors = true`) or drains [`WidgetEvent::Failed`] into its own toast (the overlay).

use egui::{Align, Area, Color32, Frame, Id, Layout, Margin, Order, Rect, Stroke, Ui, vec2};
use pa_kit::tokens::{BORDER, BORDER_WIDTH, PANEL_RADIUS, SURFACE, TEXT};
use pa_kit::{ButtonKind, TextField, icon_btn, menurow};
use pa_net::routes::admin::ApiResult;

use crate::calls::{self, widget_failure_line};
use crate::chrome;
use crate::model::{Member, list_of};
use crate::ui_util::{button, server_text};
use crate::{AdminCall, Intent};

/// `AUTOCOMPLETE_MAX`: at most this many suggestions.
pub const AUTOCOMPLETE_MAX: usize = 20;

/// What a widget tells its host after a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WidgetEvent {
    /// The password lock changed (`locked` is what the server answered).
    PasswordChanged {
        /// The lock after the call.
        locked: bool,
    },
    /// A call failed; the host shows `fail(action, error)` or the widget's own line.
    Failed {
        /// `Set password`, `Clear password`, `Load zone admins`, `Grant` or `Revoke`.
        action: &'static str,
        /// The server's `error`, if any.
        error: Option<String>,
    },
}

fn admin_call(c: AdminCall) -> Intent {
    Intent::Admin(c)
}

// ---------------------------------------------------------------------------------------------
// Login-id autocomplete

/// One account in the autocomplete (`AutocompleteUser`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcUser {
    /// Login id, what a pick inserts.
    pub user_id: String,
    /// `username || userId`.
    pub label: String,
    /// Shown with a star.
    pub is_admin: bool,
}

impl AcUser {
    /// The suggestion text: `[★ ]<label> (<userId>)`.
    pub fn suggestion(&self) -> String {
        format!(
            "{}{} ({})",
            if self.is_admin { "★ " } else { "" },
            self.label,
            self.user_id
        )
    }
}

/// `filterUserDatalist`: at most 20 users; the empty query (after trimming) lists the first 20 in
/// list order; otherwise a case-insensitive substring of the login id or the label.
pub fn filter_users<'a>(users: &'a [AcUser], query: &str) -> Vec<&'a AcUser> {
    let q = pa_shared::js::trim(query).to_lowercase();
    users
        .iter()
        .filter(|u| {
            q.is_empty()
                || u.user_id.to_lowercase().contains(&q)
                || u.label.to_lowercase().contains(&q)
        })
        .take(AUTOCOMPLETE_MAX)
        .collect()
}

/// How an autocomplete input looks.
#[derive(Debug, Clone, Default)]
pub struct AutocompleteOpts {
    /// Stable id of the input (two on one screen need two).
    pub id: Option<Id>,
    /// Placeholder.
    pub placeholder: String,
    /// `maxlength` in UTF-16 units.
    pub max_utf16: Option<usize>,
    /// Outer width.
    pub width: Option<f32>,
}

/// The login-id input with its suggestions below it while it has focus (they show before typing).
/// Returns the login id the user picked this frame; the draft is set to it too.
pub fn login_autocomplete(
    ui: &mut Ui,
    users: &[AcUser],
    draft: &mut String,
    opts: &AutocompleteOpts,
) -> Option<String> {
    login_autocomplete_in(ui, users, draft, opts, false)
}

/// [`login_autocomplete`] on the admin page, whose plain `input` is not the skin's field: 0.9 rem
/// type, a border that turns red while focused (`admin_look`).
pub fn login_autocomplete_in(
    ui: &mut Ui,
    users: &[AcUser],
    draft: &mut String,
    opts: &AutocompleteOpts,
    admin_look: bool,
) -> Option<String> {
    let resp = if admin_look {
        crate::chrome::input(
            ui,
            draft,
            crate::chrome::InputSpec {
                placeholder: &opts.placeholder,
                label: &opts.placeholder,
                max_utf16: opts.max_utf16,
                id: opts.id,
                ..crate::chrome::InputSpec::default()
            },
            opts.width.unwrap_or_else(|| ui.available_width()),
        )
    } else {
        let field = TextField {
            placeholder: opts.placeholder.clone(),
            max_utf16: opts.max_utf16,
            label: opts.placeholder.clone(),
            ..TextField::default()
        };
        let layout = pa_kit::FieldLayout {
            id: opts.id,
            width: opts.width,
        };
        field.show_with(ui, draft, layout).0
    };
    let key = resp.id.with("pa-admin/ac");
    let rect_key = key.with("rect");
    let done_key = key.with("done");
    // A press outside the input has already taken its focus when the click on a suggestion lands,
    // so the list also stays while the pointer is over where it was drawn last frame.
    let last: Option<Rect> = ui.data(|d| d.get_temp(rect_key));
    let over_list =
        last.is_some_and(|r| ui.input(|i| i.pointer.hover_pos().is_some_and(|p| r.contains(p))));
    let done: Option<String> = ui.data(|d| d.get_temp(done_key));
    let dismissed = done.as_deref() == Some(draft.as_str());
    if !dismissed && done.is_some() {
        ui.data_mut(|d| d.remove::<String>(done_key));
    }
    let mut picked = None;
    if (resp.has_focus() || over_list) && !dismissed {
        let matches = filter_users(users, draft);
        if matches.is_empty() {
            ui.data_mut(|d| d.remove::<Rect>(rect_key));
        } else {
            let width = resp.rect.width().max(260.0);
            let out = Area::new(key)
                .order(Order::Tooltip)
                .fixed_pos(resp.rect.left_bottom() + vec2(0.0, 4.0))
                .show(ui.ctx(), |ui| {
                    Frame::new()
                        .fill(SURFACE)
                        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                        .corner_radius(PANEL_RADIUS)
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(width - 12.0 - 2.0 * BORDER_WIDTH);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for u in matches {
                                if menurow(ui, &u.suggestion(), None).clicked() {
                                    picked = Some(u.user_id.clone());
                                }
                            }
                        });
                });
            ui.data_mut(|d| d.insert_temp(rect_key, out.response.rect));
        }
    } else {
        ui.data_mut(|d| d.remove::<Rect>(rect_key));
    }
    if let Some(id) = &picked {
        draft.clone_from(id);
        let chosen = id.clone();
        ui.data_mut(|d| d.insert_temp(done_key, chosen));
    }
    picked
}

// ---------------------------------------------------------------------------------------------
// Zone entry password (zonePasswordWidget.ts)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PwAction {
    Set,
    Clear,
}

/// State of the zone entry-password widget.
#[derive(Debug, Clone)]
pub struct ZonePasswordState {
    zone_id: String,
    locked: bool,
    editing: bool,
    draft: String,
    reveal: bool,
    pending: Option<(u64, PwAction)>,
    failure: Option<(&'static str, Option<String>)>,
    /// Draw the widget's own failure line (the in-game panel). The overlay turns it off and toasts.
    pub inline_errors: bool,
    /// Draw as on the admin page, whose plain `input` and buttons are not the skin's.
    pub admin_look: bool,
    focus_pending: bool,
}

impl ZonePasswordState {
    /// A widget for `zone_id`, showing `locked`.
    pub fn new(zone_id: &str, locked: bool) -> ZonePasswordState {
        ZonePasswordState {
            zone_id: zone_id.to_owned(),
            locked,
            editing: false,
            draft: String::new(),
            reveal: false,
            pending: None,
            failure: None,
            inline_errors: true,
            admin_look: false,
            focus_pending: false,
        }
    }
    /// Forces the view back to the locked/unlocked status.
    pub fn refresh(&mut self, locked: bool) {
        self.locked = locked;
        self.editing = false;
    }
    /// Whether the widget shows a lock.
    pub fn locked(&self) -> bool {
        self.locked
    }
    /// Whether the edit view is open.
    pub fn editing(&self) -> bool {
        self.editing
    }
    /// Whether this reply is its own.
    pub fn owns(&self, id: u64) -> bool {
        self.pending.is_some_and(|(p, _)| p == id)
    }
    /// The in-game failure line, when there is one.
    pub fn error_line(&self) -> Option<String> {
        self.failure
            .as_ref()
            .map(|(a, e)| widget_failure_line(a, e.as_deref()))
    }
    /// Takes its reply. A success adopts `locked` and goes back to the view.
    pub fn on_reply(&mut self, id: u64, r: &ApiResult) -> Option<WidgetEvent> {
        let (p, action) = self.pending?;
        if p != id {
            return None;
        }
        self.pending = None;
        if !r.ok {
            let name = match action {
                PwAction::Set => "Set password",
                PwAction::Clear => "Clear password",
            };
            self.failure = Some((name, r.error.clone()));
            return Some(WidgetEvent::Failed {
                action: name,
                error: r.error.clone(),
            });
        }
        self.failure = None;
        self.locked = r
            .data
            .as_ref()
            .and_then(|d| d.get("locked"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        self.editing = false;
        self.draft.clear();
        self.reveal = false;
        Some(WidgetEvent::PasswordChanged {
            locked: self.locked,
        })
    }
}

/// Draws the widget (EDITORS-13). The `Set` value goes out untrimmed and unchecked: an empty one
/// clears the lock, as on the server.
pub fn zone_password(ui: &mut Ui, st: &mut ZonePasswordState) -> Vec<Intent> {
    let mut out = Vec::new();
    let busy = st.pending.is_some();
    // The widget is a status `span` and, under it, a flex row of its controls, 0.35 rem apart.
    if !st.editing {
        let (line, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 22.0), egui::Sense::hover());
        let mut c = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("pa-admin/pw-status", &st.zone_id))
                .max_rect(line)
                .layout(Layout::left_to_right(Align::Center)),
        );
        chrome::text(
            &mut c,
            if st.locked {
                "🔒 locked"
            } else {
                "— not locked"
            },
            18.4,
            TEXT,
        );
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        if !st.editing {
            if button(ui, "🔑 Set new password…", ButtonKind::Normal, !busy).clicked() {
                st.editing = true;
                st.focus_pending = true;
            }
            if button(ui, "✕ Clear lock", ButtonKind::Danger, st.locked && !busy).clicked() {
                let c = calls::set_zone_password(&st.zone_id, "");
                st.pending = Some((c.id, PwAction::Clear));
                out.push(admin_call(c));
            }
        } else {
            let id = Id::unique(("pa-admin/zone-pw", &st.zone_id));
            let resp = if st.admin_look {
                chrome::input(
                    ui,
                    &mut st.draft,
                    chrome::InputSpec {
                        placeholder: "new password",
                        password: !st.reveal,
                        id: Some(id),
                        ..chrome::InputSpec::default()
                    },
                    228.0,
                )
            } else {
                let field = TextField {
                    placeholder: "new password".into(),
                    password: !st.reveal,
                    ..TextField::default()
                };
                field
                    .show_with(
                        ui,
                        &mut st.draft,
                        pa_kit::FieldLayout {
                            id: Some(id),
                            width: Some(260.0),
                        },
                    )
                    .0
            };
            if st.focus_pending {
                resp.request_focus();
                if resp.has_focus() {
                    st.focus_pending = false;
                }
            }
            let (tip, glyph) = if st.reveal {
                (pa_kit::dialogs::HIDE_PASSWORD, "🙈")
            } else {
                (pa_kit::dialogs::SHOW_PASSWORD, "👁")
            };
            if icon_btn(ui, glyph, tip, false).clicked() {
                st.reveal = !st.reveal;
            }
            if button(ui, "🎲 Generate", ButtonKind::Normal, true).clicked() {
                st.draft = crate::gen_password();
                st.reveal = true;
            }
            if button(ui, "Set", ButtonKind::Primary, !busy).clicked() {
                let c = calls::set_zone_password(&st.zone_id, &st.draft);
                st.pending = Some((c.id, PwAction::Set));
                out.push(admin_call(c));
            }
            if button(ui, "Cancel", ButtonKind::Normal, true).clicked() {
                st.editing = false;
                st.draft.clear();
                st.reveal = false;
            }
        }
    });
    if st.inline_errors
        && let Some(line) = st.error_line()
    {
        ui.add_space(4.0);
        crate::ui_util::server_text(ui, &line, Color32::from_rgb(0xf0, 0xa6, 0xa2));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Zone admins (zoneAdminsWidget.ts)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AdminsAction {
    Load,
    Grant,
    Revoke,
}

/// State of the zone-admins widget.
#[derive(Debug, Clone)]
pub struct ZoneAdminsState {
    zone_id: String,
    /// The list, once loaded.
    pub admins: Vec<Member>,
    draft: String,
    pending: Vec<(u64, AdminsAction)>,
    needs_load: bool,
    failure: Option<(&'static str, Option<String>)>,
    /// Draw the widget's own failure line (the in-game panel). The overlay turns it off and toasts.
    pub inline_errors: bool,
    /// Draw as on the admin page, whose plain `input` and buttons are not the skin's.
    pub admin_look: bool,
}

impl ZoneAdminsState {
    /// A widget for `zone_id`; the first `show` fetches the list.
    pub fn new(zone_id: &str) -> ZoneAdminsState {
        ZoneAdminsState {
            zone_id: zone_id.to_owned(),
            admins: Vec::new(),
            draft: String::new(),
            pending: Vec::new(),
            needs_load: true,
            failure: None,
            inline_errors: true,
            admin_look: false,
        }
    }
    /// Asks for a re-fetch on the next `show`.
    pub fn refresh(&mut self) {
        self.needs_load = true;
    }
    /// Whether this reply is its own.
    pub fn owns(&self, id: u64) -> bool {
        self.pending.iter().any(|(p, _)| *p == id)
    }
    /// The in-game failure line, when there is one.
    pub fn error_line(&self) -> Option<String> {
        self.failure
            .as_ref()
            .map(|(a, e)| widget_failure_line(a, e.as_deref()))
    }
    /// The text of the input (tests and hosts that prefill it).
    pub fn draft_mut(&mut self) -> &mut String {
        &mut self.draft
    }
    /// Takes its reply. A grant or revoke that worked re-fetches on the next frame.
    pub fn on_reply(&mut self, id: u64, r: &ApiResult) -> Option<WidgetEvent> {
        let at = self.pending.iter().position(|(p, _)| *p == id)?;
        let (_, action) = self.pending.remove(at);
        let name = match action {
            AdminsAction::Load => "Load zone admins",
            AdminsAction::Grant => "Grant",
            AdminsAction::Revoke => "Revoke",
        };
        if !r.ok {
            self.failure = Some((name, r.error.clone()));
            return Some(WidgetEvent::Failed {
                action: name,
                error: r.error.clone(),
            });
        }
        self.failure = None;
        match action {
            AdminsAction::Load => {
                self.admins = r
                    .data
                    .as_ref()
                    .map(|d| list_of::<Member>(d, "admins"))
                    .unwrap_or_default();
            }
            AdminsAction::Grant => {
                self.draft.clear();
                self.needs_load = true;
            }
            AdminsAction::Revoke => self.needs_load = true,
        }
        None
    }
}

/// Draws the widget (EDITORS-14, UI-86): rows `[★ ]<name>` + `Revoke`, `No zone-admins yet.`, and
/// the `login id` input (maxlength 32, autocomplete) with `Grant`.
pub fn zone_admins(ui: &mut Ui, st: &mut ZoneAdminsState, users: &[AcUser]) -> Vec<Intent> {
    let mut out = Vec::new();
    if st.needs_load {
        st.needs_load = false;
        let c = calls::list_zone_admins(&st.zone_id);
        st.pending.push((c.id, AdminsAction::Load));
        out.push(admin_call(c));
    }
    // The list is a flex column 0.35 rem apart: a row is the name (17 px, taking the width) and
    // `Revoke`; the toolbar is 0.5 rem under it.
    if st.admins.is_empty() {
        chrome::text(ui, "No zone-admins yet.", 17.0, TEXT.gamma_multiply(0.7));
    }
    let rows = st.admins.clone();
    for (i, a) in rows.iter().enumerate() {
        if i > 0 {
            ui.add_space(7.0);
        }
        let (strip, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 37.0), egui::Sense::hover());
        let mut c = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("pa-admin/zone-admin-row", &a.user_id))
                .max_rect(strip)
                .layout(Layout::right_to_left(Align::Center)),
        );
        if button(&mut c, "Revoke", ButtonKind::Danger, true).clicked() {
            let call = calls::revoke_zone_admin(&st.zone_id, &a.user_id);
            st.pending.push((call.id, AdminsAction::Revoke));
            out.push(admin_call(call));
        }
        c.with_layout(Layout::left_to_right(Align::Center), |ui| {
            chrome::text(
                ui,
                &format!("{}{}", if a.is_admin { "★ " } else { "" }, a.name),
                17.0,
                TEXT,
            );
        });
    }
    ui.add_space(10.0);
    let (strip, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), chrome::INPUT_H),
        egui::Sense::hover(),
    );
    let mut c = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("pa-admin/zone-admins-toolbar", &st.zone_id))
            .max_rect(strip)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c.spacing_mut().item_spacing.x = 7.0;
    let id = Id::unique(("pa-admin/zone-admins-input", &st.zone_id));
    let grant_w = chrome::act_width(&c, "Grant");
    let width = if st.admin_look {
        (strip.width() - 7.0 - grant_w).max(120.0)
    } else {
        (strip.width() - 100.0).max(160.0)
    };
    login_autocomplete_in(
        &mut c,
        users,
        &mut st.draft,
        &AutocompleteOpts {
            id: Some(id),
            placeholder: "login id".into(),
            max_utf16: Some(32),
            width: Some(width),
        },
        st.admin_look,
    );
    if button(&mut c, "Grant", ButtonKind::Primary, true).clicked() {
        let uid = pa_shared::js::trim(&st.draft).to_owned();
        if !uid.is_empty() {
            let call = calls::grant_zone_admin(&st.zone_id, &uid);
            st.pending.push((call.id, AdminsAction::Grant));
            out.push(admin_call(call));
        }
    }
    if st.inline_errors
        && let Some(line) = st.error_line()
    {
        ui.add_space(4.0);
        server_text(ui, &line, Color32::from_rgb(0xf0, 0xa6, 0xa2));
    }
    out
}
