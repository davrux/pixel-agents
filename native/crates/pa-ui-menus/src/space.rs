//! The Space panel and everything behind its row buttons (UI-32..35, UI-82, UI-85, UI-86):
//! the zone table by role, rename / delete / take ownership, the zone settings dialog (privacy,
//! access list, invite, entry password), the zone-admins dialog, the zone pets editor and the
//! invitee's prompt.
//!
//! Every gate here is UX: the server decides (`zoneCapabilityAuth`, the owner and admin checks of
//! each message), and a refused action simply does nothing.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use egui::{Align, Color32, Id, Layout, Ui, vec2};
use pa_admin::{
    AcUser, AutocompleteOpts, Member, ZoneAdminsState, ZonePasswordState, login_autocomplete,
    zone_admins, zone_password,
};
use pa_kit::tokens::*;
use pa_kit::{PaDialog, house_label, open_pa_dialog};
use pa_scene::SceneView;
use pa_shared::consts::DEFAULT_ZONE;
use pa_shared::names::clean_name;
use pa_shared::zones::ZoneConfig;
use pa_wire::ClientMsg;
use serde_json::Value;

use crate::Intent;
use crate::dialogs::{Dialogs, Outbox, Then};
use crate::look::ERR;

/// The status line text of the "set arrival point" button.
pub const ARRIVE_STATUS: &str = "Click a floor tile to set where players arrive in this zone.";
/// Status text of a blank rename.
pub const EMPTY_NAME: &str = "A zone name can\u{2019}t be empty.";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Who is looking: the three facts every gate reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    /// The login id; empty for an anonymous viewer.
    pub user_id: String,
    /// Display name, for the `You:` line.
    pub username: String,
    /// Global admin.
    pub is_admin: bool,
    /// Zone admin of the CURRENT zone.
    pub zone_admin: bool,
}

impl Who {
    /// Reads it from the scene.
    pub fn of(view: &SceneView) -> Who {
        view.identity.as_ref().map_or_else(Who::default, |i| Who {
            user_id: i.user_id.clone(),
            username: i.username.clone(),
            is_admin: i.is_admin,
            zone_admin: i.zone_admin,
        })
    }
    /// `assetsAdmin = !myUserId || isAdmin`.
    pub fn assets_admin(&self) -> bool {
        self.user_id.is_empty() || self.is_admin
    }
    /// `zoneEditAdmin = assetsAdmin || myZoneAdmin`.
    pub fn zone_edit_admin(&self) -> bool {
        self.assets_admin() || self.zone_admin
    }
}

/// What a row of the table offers (UI-32, UI-33).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowControls {
    /// `🐾` and `✎`.
    pub edit: bool,
    /// `✕`.
    pub delete: bool,
    /// `👤`.
    pub admins: bool,
    /// `⚙`.
    pub settings: bool,
    /// `👑`.
    pub take: bool,
}

/// The controls of one row, from the table in ui.md 3.9.
pub fn row_controls(z: &ZoneConfig, current: &str, who: &Who) -> RowControls {
    let here = z.id == current;
    let assets = who.assets_admin();
    let owner = !who.user_id.is_empty() && z.owner_id.as_deref() == Some(who.user_id.as_str());
    RowControls {
        edit: assets || (here && who.zone_admin),
        delete: (assets || (here && who.zone_admin)) && z.id != DEFAULT_ZONE,
        admins: assets || owner,
        settings: owner,
        take: assets && z.owner_id.is_none(),
    }
}

/// `🐾<n|all>` of a row.
pub fn pet_count(z: &ZoneConfig) -> String {
    z.pets
        .as_ref()
        .map_or_else(|| "all".to_owned(), |p| p.len().to_string())
}

// ------------------------------------------------------------------------------ zone settings

/// State of the open zone settings dialog.
#[derive(Debug, Clone)]
pub struct ZoneDlg {
    /// Zone id.
    pub id: String,
    /// Zone label (title).
    pub label: String,
    /// Private, optimistic: the toggle does not wait for the server.
    pub private: bool,
    /// Owner row.
    pub owner: Option<Member>,
    /// Zone-admin rows.
    pub admins: Vec<Member>,
    /// Access-list rows.
    pub acl: Vec<Member>,
    /// The add-to-list input.
    pub add: String,
    /// The invite input.
    pub invite: String,
    /// The line under the invite input, with its colour.
    pub invite_msg: Option<(String, Color32)>,
    /// The entry-password widget.
    pub pw: ZonePasswordState,
}

fn member_of(v: Option<&Value>) -> Option<Member> {
    serde_json::from_value(v?.clone()).ok()
}

fn members_of(v: Option<&Value>) -> Vec<Member> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|m| member_of(Some(m))).collect())
        .unwrap_or_default()
}

impl ZoneDlg {
    fn new(z: &ZoneConfig) -> ZoneDlg {
        ZoneDlg {
            id: z.id.clone(),
            label: z.label.clone(),
            private: z.private,
            owner: None,
            admins: Vec::new(),
            acl: Vec::new(),
            add: String::new(),
            invite: String::new(),
            invite_msg: None,
            pw: ZonePasswordState::new(&z.id, z.locked),
        }
    }

    fn set_members(&mut self, m: &Value) {
        self.owner = member_of(m.get("owner"));
        self.admins = members_of(m.get("admins"));
        self.acl = members_of(m.get("acl"));
    }
}

/// `Privacy` button text.
pub fn privacy_label(private: bool) -> &'static str {
    if private {
        "\u{1f510} Private"
    } else {
        "\u{1f513} Public"
    }
}

/// The hint beside it.
pub fn privacy_hint(private: bool) -> &'static str {
    if private {
        "Only the access list above (plus the owner, zone-admins and global admins) may enter."
    } else {
        "Anyone can enter."
    }
}

/// `onZoneInviteSent`'s line for an answer.
pub fn invite_sent_line(m: &Value) -> (String, Color32) {
    match m.get("error").and_then(Value::as_str) {
        Some("not online") => ("That user is not online right now.".to_owned(), ERR),
        Some(e) => (format!("Could not invite: {e}."), ERR),
        None => (
            format!(
                "Invite sent to {}.",
                m.get("targetUserId").and_then(Value::as_str).unwrap_or("")
            ),
            LIVE,
        ),
    }
}

/// Draws the zone settings body and pushes what it asks for into `out`.
///
/// The body is the original's `onZoneMembers` markup: four `.fld`s 0.85 rem apart, each a label
/// (0.78 rem capitals, `letter-spacing:.5px`, the dim colour, 0.3 rem under it) over its controls.
/// A `.pa-b` that shares a line with a 39 px input stretches to 39 px.
pub fn draw_zone_dlg(ui: &mut Ui, z: &mut ZoneDlg, users: &[AcUser], out: &mut Vec<Intent>) {
    use crate::form::{self, BtnSpec, flex_row_gap};
    const FLD_GAP: f32 = 0.85 * REM;
    const LINE_GAP: f32 = 0.35 * REM;
    let input_h = form::FIELD_ROW_SKIN;
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

    form::fld_label(ui, "Privacy");
    flex_row_gap(ui, BtnSpec::PA_B.height, 0.6 * REM, |ui, _| {
        let spec = if z.private {
            BtnSpec::PA_B_PRIMARY
        } else {
            BtnSpec::PA_B
        };
        let w = form::pa_b_width(ui, privacy_label(z.private));
        if form::button(ui, privacy_label(z.private), spec, Some(w), true).clicked() {
            z.private = !z.private;
            out.push(Intent::Send(ClientMsg::ZoneSetPrivate {
                id: z.id.clone(),
                private: z.private,
            }));
        }
        form::wrapped(ui, privacy_hint(z.private), 0.82 * REM, DIM);
    });
    ui.add_space(FLD_GAP);

    form::fld_label(ui, "Who has access");
    if z.owner.is_none() && z.admins.is_empty() && z.acl.is_empty() {
        form::line(ui, "No one has special access yet.", 0.85 * REM, DIM);
    }
    let rows: Vec<(Member, &'static str, bool)> = z
        .owner
        .iter()
        .map(|m| (m.clone(), "\u{1f451} owner", false))
        .chain(
            z.admins
                .iter()
                .map(|m| (m.clone(), "\u{1f6e0} zone-admin (edits the layout)", false)),
        )
        .chain(
            z.acl
                .iter()
                .map(|m| (m.clone(), "\u{2713} access list", true)),
        )
        .collect();
    egui::ScrollArea::vertical()
        .id_salt(("pa-ui-menus/members", &z.id))
        .max_height(11.0 * REM)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (i, (m, sub, removable)) in rows.iter().enumerate() {
                if i > 0 {
                    ui.add_space(LINE_GAP);
                }
                let height = if *removable {
                    BtnSpec::PA_B.height
                } else {
                    20.0
                };
                let remove = flex_row_gap(ui, height, 0.5 * REM, |ui, rect| {
                    member_line(ui, rect, m, sub);
                    *removable
                        && ui
                            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let w = form::pa_b_width(ui, "Remove");
                                form::button(ui, "Remove", BtnSpec::PA_B, Some(w), true).clicked()
                            })
                            .inner
                });
                if remove {
                    out.push(Intent::Send(ClientMsg::ZoneAclRemove {
                        id: z.id.clone(),
                        user_id: m.user_id.clone(),
                    }));
                }
            }
        });
    ui.add_space(0.5 * REM);
    flex_row_gap(ui, input_h, LINE_GAP, |ui, _| {
        let spec = BtnSpec {
            height: input_h,
            ..BtnSpec::PA_B
        };
        let bw = form::pa_b_width(ui, "Add to access list");
        login_autocomplete(
            ui,
            users,
            &mut z.add,
            &AutocompleteOpts {
                id: Some(Id::unique(("pa-ui-menus/acl-add", &z.id))),
                placeholder: "login id".into(),
                max_utf16: Some(32),
                width: Some((ui.available_width() - LINE_GAP - bw).max(40.0)),
            },
        );
        if form::button(ui, "Add to access list", spec, Some(bw), true).clicked() {
            let uid = clean_name(&z.add, 32);
            if !uid.is_empty() {
                out.push(Intent::Send(ClientMsg::ZoneAclAdd {
                    id: z.id.clone(),
                    user_id: uid,
                }));
            }
        }
    });
    ui.add_space(FLD_GAP);

    form::fld_label(ui, "Invite someone now");
    flex_row_gap(ui, input_h, LINE_GAP, |ui, _| {
        let spec = BtnSpec {
            height: input_h,
            ..BtnSpec::PA_B_PRIMARY
        };
        let bw = form::pa_b_width(ui, "Invite");
        login_autocomplete(
            ui,
            users,
            &mut z.invite,
            &AutocompleteOpts {
                id: Some(Id::unique(("pa-ui-menus/invite", &z.id))),
                placeholder: "login id".into(),
                max_utf16: Some(32),
                width: Some((ui.available_width() - LINE_GAP - bw).max(40.0)),
            },
        );
        if form::button(ui, "Invite", spec, Some(bw), true).clicked() {
            let uid = clean_name(&z.invite, 32);
            if !uid.is_empty() {
                out.push(Intent::Send(ClientMsg::ZoneInvite {
                    id: z.id.clone(),
                    user_id: uid.clone(),
                }));
                z.invite_msg = Some((format!("Inviting {uid}\u{2026}"), TEXT));
            }
        }
    });
    // `min-height:1.1rem;margin-top:.35rem;font-size:.85rem`: the line is there even when empty.
    ui.add_space(LINE_GAP);
    form::flex_row(ui, 1.1 * REM, |ui, _| {
        if let Some((text, color)) = &z.invite_msg {
            let mut sink = Vec::new();
            pa_kit::user_text_ext(
                ui,
                &pa_kit::RichText::plain(text.as_str()),
                &pa_kit::UserTextOpts {
                    size: 0.85 * REM,
                    line_height: 0.85 * REM,
                    color: *color,
                    wrap: true,
                    selectable: false,
                    ..pa_kit::UserTextOpts::default()
                },
                &mut sink,
            );
        }
    });
    ui.add_space(FLD_GAP);

    form::fld_label(ui, "Entry password");
    for i in zone_password(ui, &mut z.pw) {
        out.push(Intent::Admin(i));
    }
    // The widget's own error line is the same `min-height:1.1rem;margin-top:.35rem` block.
    ui.add_space(LINE_GAP + 1.1 * REM + FLD_GAP);
}

/// One `.fld` member line: the name (0.85 rem, a star for a global admin) and, 4 px lower on the
/// same baseline, what it is there for (0.76 rem, dim).
fn member_line(ui: &mut Ui, rect: egui::Rect, m: &Member, sub: &str) {
    let host = pa_kit::TextHost::of(ui.ctx());
    let size = 0.85 * REM;
    let name = format!("{}{}", if m.is_admin { "\u{2605} " } else { "" }, m.name);
    let n = host.layout(
        ui.ctx(),
        &pa_kit::RichText::plain(name),
        size,
        size,
        TEXT,
        None,
        pa_text::Align::Start,
    );
    let s = host.layout(
        ui.ctx(),
        &pa_kit::RichText::plain(sub),
        0.76 * REM,
        (0.76 * REM).round(),
        DIM,
        None,
        pa_text::Align::Start,
    );
    let y = rect.top() + (20.0 - n.size().1) / 2.0;
    host.paint(ui.painter(), egui::pos2(rect.left(), y), &n, None);
    let shown = format!("{}{}", if m.is_admin { "\u{2605} " } else { "" }, m.name);
    crate::form::name_node(
        ui,
        egui::Rect::from_min_size(egui::pos2(rect.left(), y), n.size().into()),
        &shown,
    );
    // The space between the two spans, then the smaller one sitting on the same baseline.
    let x = rect.left() + n.size().0 + 0.3 * size;
    let sy = y + (n.size().1 - s.size().1) - 0.5;
    host.paint(ui.painter(), egui::pos2(x, sy), &s, None);
    crate::form::name_node(
        ui,
        egui::Rect::from_min_size(egui::pos2(x, sy), s.size().into()),
        sub,
    );
}

// ------------------------------------------------------------------------------- pets editor

/// The zone pets editor card (UI-82): not a modal, so it is drawn by the panel owner.
#[derive(Debug, Clone, PartialEq)]
pub struct PetsCard {
    /// Zone.
    pub id: String,
    /// Zone label.
    pub label: String,
    /// Enabled slots.
    pub enabled: BTreeSet<String>,
}

/// One roster slot: `<kind>_<variant>` and its label (`name || "<kind> <variant>"`).
pub fn pet_roster(view: &SceneView) -> Vec<(String, String)> {
    view.templates
        .pet_roster()
        .into_iter()
        .map(|r| {
            let key = format!("{}_{}", r.kind.as_str(), r.variant);
            let label = r
                .data
                .name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("{} {}", r.kind.as_str(), r.variant));
            (key, label)
        })
        .collect()
}

/// The message of a change: the enabled slots in roster order, or `None` when every slot is.
pub fn pets_message(
    id: &str,
    roster: &[(String, String)],
    enabled: &BTreeSet<String>,
) -> ClientMsg {
    let keys: Vec<String> = roster
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| enabled.contains(k))
        .collect();
    let pets = if keys.len() == roster.len() {
        None
    } else {
        Some(keys)
    };
    ClientMsg::SetZonePets {
        id: id.to_owned(),
        pets,
    }
}

// ----------------------------------------------------------------------------------- the panel

/// The Space panel and its dialogs' state.
#[derive(Debug, Clone, Default)]
pub struct SpacePanel {
    /// The pets card, when open.
    pub pets: Option<PetsCard>,
    /// A `zoneMembers` request is out for this zone: its answer opens the settings dialog.
    pub pending_settings: Option<String>,
    /// The login-id directory (`userList`), cached for the session.
    pub users: Arc<Mutex<Vec<AcUser>>>,
    /// The open zone settings dialog's state.
    pub zone_dlg: Option<Arc<Mutex<ZoneDlg>>>,
    /// The open zone-admins dialog's state.
    pub admins_dlg: Option<Arc<Mutex<ZoneAdminsState>>>,
    /// An action asked for every popover to close (the arrival-point button); the owner clears it.
    pub close_requested: bool,
}

impl SpacePanel {
    /// Draws the table (inside the popover's body) and returns what the row buttons ask for.
    pub fn show(&mut self, ui: &mut Ui, view: &SceneView, dlg: &mut Dialogs) -> Vec<Intent> {
        let mut out = Vec::new();
        let who = Who::of(view);
        let current = view.zone.as_str();
        let me = if who.user_id.is_empty() {
            "You: anonymous viewer".to_owned()
        } else {
            let name = if who.username.is_empty() {
                &who.user_id
            } else {
                &who.username
            };
            format!(
                "You: {}{}{}",
                if who.is_admin { "\u{2605} " } else { "" },
                name,
                if who.is_admin { " (admin)" } else { "" }
            )
        };
        // `#pa-zones` (paSkin.ts): the who-am-I line (0.82 rem, a rule under it), then one row per
        // zone: 0.4 rem of padding, the label (1 rem) over its id (0.78 rem), the row's own small
        // buttons (0.85 rem, padding 0.32 by 0.6 rem) 0.5 rem apart, and a rule.
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let line = |ui: &mut egui::Ui, text: &str, size: f32, color: egui::Color32| {
            let mut sink = Vec::new();
            pa_kit::user_text_ext(
                ui,
                &pa_kit::RichText::plain(text),
                &pa_kit::UserTextOpts {
                    size,
                    line_height: size.round(),
                    color,
                    wrap: false,
                    selectable: false,
                    ..pa_kit::UserTextOpts::default()
                },
                &mut sink,
            )
        };
        let zone_btn = |ui: &mut egui::Ui, glyph: &str, tip: &str| {
            let name = if tip.is_empty() { glyph } else { tip };
            let r = pa_kit::compact_btn(
                ui,
                glyph,
                name,
                0.85 * REM,
                egui::vec2(0.6 * REM, 7.9),
                false,
            );
            if tip.is_empty() {
                r
            } else {
                r.on_hover_text(tip)
            }
        };
        line(ui, &me, 0.82 * REM, DIM);
        ui.add_space(0.5 * REM + 4.0);
        crate::look::rule(ui);
        ui.add_space(0.6 * REM);
        for z in &view.zones {
            let here = z.id == current;
            let c = row_controls(z, current, &who);
            ui.add_space(0.4 * REM);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.5 * REM;
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    line(
                        ui,
                        &format!("{}{}", z.label, if z.private { " \u{1f510}" } else { "" }),
                        REM,
                        if here { HIGHLIGHT } else { TEXT },
                    );
                    ui.add_space(3.0);
                    line(
                        ui,
                        &format!("{} \u{b7} \u{1f43e}{}", z.id, pet_count(z)),
                        0.78 * REM,
                        DIM,
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.5 * REM;
                    ui.add_space(2.0);
                    // Right to left: the last control first.
                    if c.take
                        && zone_btn(ui, "\u{1f451}", "Take ownership").clicked()
                        && !who.user_id.is_empty()
                    {
                        out.push(Intent::Send(ClientMsg::ZoneSetOwner {
                            id: z.id.clone(),
                            owner_id: Some(who.user_id.clone()),
                        }));
                    }
                    if c.settings && zone_btn(ui, "\u{2699}", "Privacy & access").clicked() {
                        self.pending_settings = Some(z.id.clone());
                        out.push(Intent::Send(ClientMsg::ZoneMembers(z.id.clone())));
                        out.push(Intent::Send(ClientMsg::RequestUserList));
                    }
                    if c.admins && zone_btn(ui, "\u{1f464}", "Zone admins").clicked() {
                        out.push(Intent::Send(ClientMsg::RequestUserList));
                        self.open_admins(dlg, z);
                    }
                    if c.delete && zone_btn(ui, "\u{2715}", "").clicked() {
                        dlg.confirm(
                            "Delete zone",
                            &format!("Delete zone \"{}\" and its layouts?", z.label),
                            "Delete",
                            true,
                            Then::DeleteZone(z.id.clone()),
                        );
                    }
                    if c.edit && zone_btn(ui, "\u{270e}", "").clicked() {
                        dlg.prompt(
                            "Rename zone",
                            &format!("Rename zone \"{}\":", z.label),
                            &z.label,
                            32,
                            None,
                            Then::RenameZone(z.id.clone()),
                        );
                    }
                    if c.edit && zone_btn(ui, "\u{1f43e}", "Pets in this zone").clicked() {
                        self.open_pets(view, z);
                    }
                    if here {
                        // `.here{color:#e7da00}`: the same yellow as the row's name.
                        house_label(ui, "\u{25cf} here", REM, HIGHLIGHT);
                    } else if pa_kit::compact_btn(
                        ui,
                        "Go",
                        "Go",
                        0.85 * REM,
                        egui::vec2(0.6 * REM, 6.4),
                        false,
                    )
                    .clicked()
                    {
                        out.push(Intent::GoToZone(z.id.clone()));
                    }
                });
            });
            ui.add_space(0.4 * REM);
            crate::look::rule(ui);
        }
        if who.zone_edit_admin() {
            // `.foot{margin-top:0.8rem;border-top:1px solid #2c2a28;padding-top:0.7rem}`.
            ui.add_space(0.8 * REM);
            crate::look::rule(ui);
            ui.add_space(0.7 * REM);
            if pa_kit::stretch_btn(
                ui,
                "\u{1f4cd} Set arrival point (this zone)",
                0.85 * REM,
                36.8,
            )
            .clicked()
            {
                out.push(Intent::ArmArrivePick);
                out.push(Intent::Status(ARRIVE_STATUS.to_owned()));
                self.close_requested = true;
            }
        }
        out
    }

    /// Opens the pets card for `z` (the paw button of its row).
    pub fn open_pets(&mut self, view: &SceneView, z: &ZoneConfig) {
        let roster = pet_roster(view);
        let enabled = match &z.pets {
            None => roster.iter().map(|(k, _)| k.clone()).collect(),
            Some(p) => p.iter().cloned().collect(),
        };
        self.pets = Some(PetsCard {
            id: z.id.clone(),
            label: z.label.clone(),
            enabled,
        });
    }

    /// Opens the zone-admins dialog for `z` (the person button of its row).
    pub fn open_admins(&mut self, dlg: &mut Dialogs, z: &ZoneConfig) {
        let st = Arc::new(Mutex::new(ZoneAdminsState::new(&z.id)));
        self.admins_dlg = Some(st.clone());
        let users = self.users.clone();
        let outbox: Outbox = dlg.outbox.clone();
        let zid = z.id.clone();
        let body = move |ui: &mut Ui, _k: &mut Vec<pa_kit::KitIntent>| {
            ui.spacing_mut().item_spacing.y = 6.0;
            crate::form::fld_label(ui, "Zone admins may edit this zone's layout");
            let u = lock(&users).clone();
            let mut s = lock(&st);
            let intents = zone_admins(ui, &mut s, &u);
            drop(s);
            lock(&outbox).extend(intents.into_iter().map(Intent::Admin));
            let _ = &zid;
        };
        let mut d = PaDialog::new(format!("Zone admins \u{2014} {}", z.label), body);
        let me = self.admins_dlg.clone();
        d.on_close = Some(Box::new(move || drop(me)));
        open_pa_dialog(&mut dlg.stack, d);
    }

    /// Opens (or refreshes in place) the zone settings dialog from a `zoneMembers` answer.
    pub fn on_zone_members(&mut self, m: &Value, view: &SceneView, dlg: &mut Dialogs) {
        let id = m.get("id").and_then(Value::as_str).unwrap_or("");
        let pending = self.pending_settings.take();
        let zone = view.zones.iter().find(|z| z.id == id);
        let Some(zone) = zone else { return };
        // The same zone's dialog already open: refresh in place (the answer to add/remove).
        if let Some(open) = &self.zone_dlg
            && dlg.stack.is_open()
            && lock(open).id == id
            && pending.as_deref() != Some(id)
        {
            lock(open).set_members(m);
            return;
        }
        let mut z = ZoneDlg::new(zone);
        z.set_members(m);
        let st = Arc::new(Mutex::new(z));
        self.zone_dlg = Some(st.clone());
        let users = self.users.clone();
        let outbox = dlg.outbox.clone();
        let body = {
            let st = st.clone();
            move |ui: &mut Ui, _k: &mut Vec<pa_kit::KitIntent>| {
                let u = lock(&users).clone();
                let mut intents = Vec::new();
                draw_zone_dlg(ui, &mut lock(&st), &u, &mut intents);
                lock(&outbox).extend(intents);
            }
        };
        let mut d = PaDialog::new(format!("Zone settings \u{2014} {}", zone.label), body);
        let keep = st;
        d.on_close = Some(Box::new(move || drop(keep)));
        open_pa_dialog(&mut dlg.stack, d);
    }

    /// `userList {users}`: caches the directory.
    pub fn on_user_list(&mut self, m: &Value) {
        let Some(list) = m.get("users").and_then(Value::as_array) else {
            return;
        };
        let users = list
            .iter()
            .filter_map(|u| {
                let user_id = u.get("userId").and_then(Value::as_str)?.to_owned();
                let name = u
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                Some(AcUser {
                    label: if name.is_empty() {
                        user_id.clone()
                    } else {
                        name
                    },
                    user_id,
                    is_admin: u.get("isAdmin").is_some_and(pa_shared::js::truthy),
                })
            })
            .collect();
        *lock(&self.users) = users;
    }

    /// `zoneInviteSent`: the line in the still-open settings dialog.
    pub fn on_invite_sent(&mut self, m: &Value, dlg: &Dialogs) {
        if !dlg.stack.is_open() {
            return;
        }
        if let Some(z) = &self.zone_dlg {
            lock(z).invite_msg = Some(invite_sent_line(m));
        }
    }

    /// Routes an admin reply to the widget that asked.
    pub fn on_admin_reply(&mut self, id: u64, r: &pa_net::routes::admin::ApiResult) {
        if let Some(z) = &self.zone_dlg {
            let mut z = lock(z);
            if z.pw.owns(id) {
                z.pw.on_reply(id, r);
                return;
            }
        }
        if let Some(a) = &self.admins_dlg {
            let mut a = lock(a);
            if a.owns(id) {
                a.on_reply(id, r);
            }
        }
    }

    /// Whether an admin call id belongs to one of this panel's widgets.
    pub fn owns_call(&self, id: u64) -> bool {
        self.zone_dlg.as_ref().is_some_and(|z| lock(z).pw.owns(id))
            || self.admins_dlg.as_ref().is_some_and(|a| lock(a).owns(id))
    }

    /// Draws the pets card (centred, not modal) and returns the messages its checkboxes send.
    pub fn show_pets(
        &mut self,
        ctx: &egui::Context,
        view: &SceneView,
    ) -> (Vec<Intent>, Option<egui::Rect>) {
        let mut out = Vec::new();
        let Some(card) = self.pets.as_mut() else {
            return (out, None);
        };
        let roster = pet_roster(view);
        let mut close = false;
        let mut reopen: Option<bool> = None;
        // `#pa-zpets` (OfficeScene.ts `showZonePetEditor`): a card in the middle of the window,
        // 1 rem of padding, a 1.15 rem head, one 30 px row per pet (a checkbox and its name), and
        // three buttons that share the width.
        let area = egui::Area::new(Id::unique("pa-zpets"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                let frame = egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(egui::Stroke::new(BORDER_WIDTH, BORDER))
                    .corner_radius(PANEL_RADIUS)
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(140),
                    })
                    .inner_margin(egui::Margin::same(20));
                let shown = frame.show(ui, |ui| {
                    ui.set_width(14.0 * REM);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    pets_head(ui, &card.label);
                    ui.add_space(0.6 * REM);
                    if roster.is_empty() {
                        crate::form::line(ui, "No pet variants loaded.", REM, MUTED);
                        ui.add_space(0.6 * REM);
                    }
                    egui::ScrollArea::vertical()
                        .max_height(ctx.content_rect().height() * 0.7 - 120.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (key, label) in &roster {
                                let mut on = card.enabled.contains(key);
                                // `padding:0.25rem 0` around a 20 px line.
                                if crate::form::check_line(ui, label, &mut on, 30.0) {
                                    if on {
                                        card.enabled.insert(key.clone());
                                    } else {
                                        card.enabled.remove(key);
                                    }
                                    out.push(Intent::Send(pets_message(
                                        &card.id,
                                        &roster,
                                        &card.enabled,
                                    )));
                                }
                            }
                        });
                    ui.add_space(0.7 * REM);
                    let third = (ui.available_width() - 2.0 * crate::form::COL_GAP) / 3.0;
                    let spec = crate::form::BtnSpec::PETS;
                    crate::form::flex_row(ui, spec.height, |ui, _| {
                        if crate::form::button(ui, "All", spec, Some(third), true).clicked() {
                            card.enabled = roster.iter().map(|(k, _)| k.clone()).collect();
                            out.push(Intent::Send(pets_message(&card.id, &roster, &card.enabled)));
                            reopen = Some(true);
                        }
                        if crate::form::button(ui, "None", spec, Some(third), true).clicked() {
                            card.enabled.clear();
                            out.push(Intent::Send(pets_message(&card.id, &roster, &card.enabled)));
                            reopen = Some(false);
                        }
                        if crate::form::button(ui, "Close", spec, Some(third), true).clicked() {
                            close = true;
                        }
                    });
                });
                // `inset 0 2px 0 #292725, inset 0 -3px 0 #030303`, inside the border and clear of
                // the corners.
                let inner = shown.response.rect.shrink(BORDER_WIDTH);
                let inset = PANEL_RADIUS * 0.55;
                let p = ui.painter();
                p.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(inner.left() + inset, inner.top()),
                        egui::pos2(inner.right() - inset, inner.top() + 2.0),
                    ),
                    0.0,
                    PANEL_BEVEL_TOP,
                );
                p.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(inner.left() + inset, inner.bottom() - 3.0),
                        egui::pos2(inner.right() - inset, inner.bottom()),
                    ),
                    0.0,
                    PANEL_BEVEL_BOTTOM,
                );
            });
        let rect = area.response.rect;
        let _ = reopen;
        if close {
            self.pets = None;
        }
        (out, Some(rect))
    }
}

/// The card's head: the paw, `pets`, a dash and the zone, at 1.15 rem in the bright colour. The
/// paw makes its line box 27 px; the zone's name is the server's.
fn pets_head(ui: &mut Ui, label: &str) {
    let mut sink = Vec::new();
    pa_kit::user_text_ext(
        ui,
        &pa_kit::RichText::plain(format!("\u{1f43e} pets \u{2014} {label}")),
        &pa_kit::UserTextOpts {
            size: 1.15 * REM,
            line_height: 27.0,
            color: TEXT_BRIGHT,
            wrap: false,
            selectable: false,
            ..pa_kit::UserTextOpts::default()
        },
        &mut sink,
    );
}
