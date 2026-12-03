//! The pieces the admin overlay and the zone panels share — ONE implementation, used by both
//! (`pa-ui-admin`'s overlay and `pa-ui-social`'s zone dialogs): the zone entry-password widget
//! (`zonePasswordWidget.ts`, EDITORS-13), the zone-admins widget (`zoneAdminsWidget.ts`,
//! EDITORS-14), the login-id autocomplete (EDITORS-23), the password generator (EDITORS-24) and a
//! small in-flight call list. Both widgets call routes a zone OWNER may use too, so they work for
//! anyone the server lets through.

use bevy::tasks::Task;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::egui::{self, RichText, Ui};
use crate::http::{self, Reply, Request, enc};
use crate::kit::{self, Tone, tok};
use crate::server_io::ServerAccess;

/// `{userId, name, isAdmin}` — a zone member, admin or access-list entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Member {
    /// Login id.
    pub user_id: String,
    /// Display name.
    pub name: String,
    /// Global admin.
    pub is_admin: bool,
}

/// The array under `key`, decoded leniently (absent or malformed = empty).
pub fn list_of<T: for<'de> Deserialize<'de>>(v: &Value, key: &str) -> Vec<T> {
    v.get(key)
        .and_then(|a| serde_json::from_value(a.clone()).ok())
        .unwrap_or_default()
}

/// `s.trim()` with JavaScript's whitespace set (U+FEFF included, U+0085 not).
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{FEFF}' || (c.is_whitespace() && c != '\u{85}'))
}

/// Requests in flight, each tagged with what its answer is for.
pub struct Calls<K> {
    list: Vec<(K, Task<Reply>)>,
}

impl<K> Default for Calls<K> {
    fn default() -> Self {
        Calls { list: Vec::new() }
    }
}

impl<K> Calls<K> {
    pub fn start(&mut self, access: &ServerAccess, key: K, req: Request) {
        self.list.push((key, http::spawn(access, req)));
    }

    /// The answers that arrived since the last call.
    pub fn drain(&mut self) -> Vec<(K, Reply)> {
        let mut done = Vec::new();
        let mut keep = Vec::new();
        for (k, mut t) in std::mem::take(&mut self.list) {
            match http::poll(&mut t) {
                Some(r) => done.push((k, r)),
                None => keep.push((k, t)),
            }
        }
        self.list = keep;
        done
    }

    pub fn busy(&self) -> bool {
        !self.list.is_empty()
    }
}

/// The unambiguous alphabet (no `0 O 1 l I`).
pub const PASSWORD_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789";

/// `generatePassword(12)`, from the OS's CSPRNG and unbiased (rejection sampling; the TS takes
/// `byte % n`, which nobody can observe).
pub fn generate_password() -> String {
    let n = PASSWORD_ALPHABET.len();
    let limit = 256 - 256 % n;
    let mut out = String::with_capacity(12);
    while out.len() < 12 {
        let mut buf = [0u8; 32];
        if getrandom::getrandom(&mut buf).is_err() {
            return String::new();
        }
        for b in buf {
            if (b as usize) < limit && out.len() < 12 {
                out.push(PASSWORD_ALPHABET[b as usize % n] as char);
            }
        }
    }
    out
}

/// One account the autocomplete offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcUser {
    pub user_id: String,
    pub label: String,
    pub is_admin: bool,
}

/// `AUTOCOMPLETE_MAX`.
pub const AUTOCOMPLETE_MAX: usize = 20;

/// `filterUserDatalist`: at most 20; empty query = the first 20; substring on id or label.
pub fn filter_users<'a>(users: &'a [AcUser], query: &str) -> Vec<&'a AcUser> {
    let q = js_trim(query).to_lowercase();
    users
        .iter()
        .filter(|u| q.is_empty() || u.user_id.to_lowercase().contains(&q) || u.label.to_lowercase().contains(&q))
        .take(AUTOCOMPLETE_MAX)
        .collect()
}

/// A login-id field with the account list below it while it has focus. Returns the field's
/// response; picking a suggestion writes its id into `text`.
pub fn login_field(ui: &mut Ui, text: &mut String, users: &[AcUser], hint: &str, width: f32) -> egui::Response {
    login_field_id(ui, None, text, users, hint, width)
}

/// [`login_field`] with an explicit id (several fields for one zone in one dialog).
pub fn login_field_id(
    ui: &mut Ui,
    id: Option<egui::Id>,
    text: &mut String,
    users: &[AcUser],
    hint: &str,
    width: f32,
) -> egui::Response {
    let mut edit = egui::TextEdit::singleline(text);
    if let Some(id) = id {
        edit = edit.id(id);
    }
    let r = ui.add(
        edit.hint_text(RichText::new(hint).color(tok::DIM))
            .char_limit(32)
            .desired_width(width)
            .background_color(tok::DEEP_INSET)
            .margin(egui::Margin::symmetric(8, 6)),
    );
    let popup_id = r.id.with("ac");
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(popup_id, true));
    }
    let shown = ui.data(|d| d.get_temp::<bool>(popup_id)).unwrap_or(false);
    if shown && !users.is_empty() {
        let matches = filter_users(users, text);
        let mut picked = None;
        let area = egui::Area::new(popup_id)
            .order(egui::Order::Foreground)
            .fixed_pos(r.rect.left_bottom() + egui::vec2(0.0, 2.0))
            .show(ui.ctx(), |ui| {
                kit::inset_frame().show(ui, |ui| {
                    ui.set_min_width(width);
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for u in matches {
                            let star = if u.is_admin { "★ " } else { "" };
                            if ui
                                .selectable_label(false, format!("{star}{} ({})", u.label, u.user_id))
                                .clicked()
                            {
                                picked = Some(u.user_id.clone());
                            }
                        }
                    });
                });
            });
        if let Some(id) = picked {
            *text = id;
            ui.data_mut(|d| d.insert_temp(popup_id, false));
        } else if !r.has_focus() && !area.response.contains_pointer() {
            ui.data_mut(|d| d.insert_temp(popup_id, false));
        }
    }
    r
}

/// A masked password input with the `👁`/`🙈` toggle and `🎲 Generate`.
/// One row whatever the caller's layout: in a vertical panel the three parts used to stack.
pub fn password_field(ui: &mut Ui, text: &mut String, shown: &mut bool) -> egui::Response {
    ui.horizontal(|ui| {
        let r = ui.add(
            egui::TextEdit::singleline(text)
                .password(!*shown)
                .hint_text(RichText::new("new password").color(tok::DIM))
                .desired_width(160.0)
                .background_color(tok::DEEP_INSET),
        );
        let (eye, tip) = if *shown {
            ("🙈", "Hide password")
        } else {
            ("👁", "Show password")
        };
        if kit::button(ui, eye, Tone::Plain).on_hover_text(tip).clicked() {
            *shown = !*shown;
        }
        if kit::button(ui, "🎲 Generate", Tone::Plain).clicked() {
            *text = generate_password();
            *shown = true;
        }
        r
    })
    .inner
}

/// What a widget reports to its host.
#[derive(Debug, Clone, PartialEq)]
pub enum WidgetEvent {
    /// The lock changed (the host refreshes the zone row).
    Locked(bool),
    /// A failure: `(action prefix, server error)`.
    Failed(&'static str, Option<String>),
}

/// The zone entry-password widget.
#[derive(Default)]
pub struct ZonePasswordWidget {
    pub locked: bool,
    editing: bool,
    text: String,
    shown: bool,
    calls: Calls<bool>,
}

impl ZonePasswordWidget {
    pub fn new(locked: bool) -> Self {
        ZonePasswordWidget {
            locked,
            ..Default::default()
        }
    }

    pub fn show(&mut self, ui: &mut Ui, access: &ServerAccess, zone: &str) -> Option<WidgetEvent> {
        let mut ev = None;
        for (clear, r) in self.calls.drain() {
            if r.ok() {
                self.locked = r.json().get("locked").and_then(|v| v.as_bool()).unwrap_or(false);
                self.editing = false;
                ev = Some(WidgetEvent::Locked(self.locked));
            } else {
                ev = Some(WidgetEvent::Failed(
                    if clear { "Clear password" } else { "Set password" },
                    r.error(),
                ));
            }
        }
        let path = format!("/admin/zone/{}/password", enc(zone));
        ui.horizontal_wrapped(|ui| {
            if self.editing {
                let r = password_field(ui, &mut self.text, &mut self.shown);
                if ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                if kit::button(ui, "Set", Tone::Primary).clicked() {
                    // Untrimmed and unchecked, as the TS: an empty Set clears the lock.
                    self.calls.start(
                        access,
                        false,
                        Request::new("PUT", path.clone()).json(&json!({ "password": self.text })),
                    );
                }
                if kit::button(ui, "Cancel", Tone::Plain).clicked() {
                    self.editing = false;
                }
            } else {
                ui.label(if self.locked { "🔒 locked" } else { "— not locked" });
                if kit::button(ui, "🔑 Set new password…", Tone::Plain).clicked() {
                    self.editing = true;
                    self.text.clear();
                    self.shown = false;
                }
                if ui
                    .add_enabled_ui(self.locked, |ui| kit::button(ui, "✕ Clear lock", Tone::Plain))
                    .inner
                    .clicked()
                {
                    self.calls.start(
                        access,
                        true,
                        Request::new("PUT", path.clone()).json(&json!({ "password": "" })),
                    );
                }
            }
        });
        ev
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AdminsCall {
    List,
    Grant,
    Revoke,
}

/// The zone-admins widget: list, grant by login id, revoke.
#[derive(Default)]
pub struct ZoneAdminsWidget {
    admins: Option<Vec<Member>>,
    input: String,
    calls: Calls<AdminsCall>,
    started: bool,
}

impl ZoneAdminsWidget {
    pub fn show(&mut self, ui: &mut Ui, access: &ServerAccess, zone: &str, users: &[AcUser]) -> Option<WidgetEvent> {
        let base = format!("/admin/zone/{}/admins", enc(zone));
        if !self.started {
            self.started = true;
            self.calls
                .start(access, AdminsCall::List, Request::new("GET", base.clone()));
        }
        let mut ev = None;
        for (k, r) in self.calls.drain() {
            match (k, r.ok()) {
                (AdminsCall::List, true) => self.admins = Some(list_of(&r.json(), "admins")),
                (AdminsCall::List, false) => ev = Some(WidgetEvent::Failed("Load zone admins", r.error())),
                (AdminsCall::Grant, true) => {
                    self.input.clear();
                    self.calls
                        .start(access, AdminsCall::List, Request::new("GET", base.clone()));
                }
                (AdminsCall::Revoke, true) => {
                    self.calls
                        .start(access, AdminsCall::List, Request::new("GET", base.clone()))
                }
                (AdminsCall::Grant, false) => ev = Some(WidgetEvent::Failed("Grant", r.error())),
                (AdminsCall::Revoke, false) => ev = Some(WidgetEvent::Failed("Revoke", r.error())),
            }
        }
        kit::inset_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                login_field(ui, &mut self.input, users, "login id", 180.0);
                if kit::button(ui, "Grant", Tone::Primary).clicked() {
                    let id = js_trim(&self.input).to_owned();
                    if !id.is_empty() {
                        self.calls.start(
                            access,
                            AdminsCall::Grant,
                            Request::new("POST", base.clone()).json(&json!({ "userId": id })),
                        );
                    }
                }
            });
            match &self.admins {
                None => kit::caption(ui, "Loading…"),
                Some(list) if list.is_empty() => kit::caption(ui, "No zone-admins yet."),
                Some(list) => {
                    for m in list.clone() {
                        ui.horizontal(|ui| {
                            ui.label(format!("{}{}", if m.is_admin { "★ " } else { "" }, m.name));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if kit::button(ui, "Revoke", Tone::Danger).clicked() {
                                    self.calls.start(
                                        access,
                                        AdminsCall::Revoke,
                                        Request::new("DELETE", format!("{base}/{}", enc(&m.user_id))),
                                    );
                                }
                            });
                        });
                    }
                }
            }
        });
        ev
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_shape() {
        let p = generate_password();
        assert_eq!(p.len(), 12);
        assert!(p.bytes().all(|b| PASSWORD_ALPHABET.contains(&b)));
        assert_ne!(p, generate_password());
    }

    #[test]
    fn autocomplete() {
        let users: Vec<AcUser> = (0..30)
            .map(|i| AcUser {
                user_id: format!("u{i}"),
                label: if i == 7 { "Seven".into() } else { format!("u{i}") },
                is_admin: false,
            })
            .collect();
        assert_eq!(filter_users(&users, "").len(), 20);
        assert_eq!(filter_users(&users, " SEV ")[0].user_id, "u7");
        assert_eq!(filter_users(&users, "u2").len(), 11);
    }
}
