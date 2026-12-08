//! Zones: the zone list (🚪), the Space panel (🌐) with its per-zone controls, rename/delete,
//! the pets editor, the zone settings dialog (privacy, access list, invite, entry password), the
//! zone-admins dialog, invites, the portal picker and "set arrival point".
//!
//! Ports: OfficeScene.ts (`updateZoneList`, `renderZoneSwitcher`, `renderZonesPanel`,
//! `onZoneMembers`, `showZonePetEditor`, the invite handlers),
//! client/src/shared/zoneAdminsWidget.ts, userAutocomplete.ts; ui.md §2.3, §3.5, §3.9, §3.10,
//! §3.21 (UI-24, UI-25, UI-31..35, UI-82, UI-85, UI-86).
//!
//! Panel ids [`ids::ZONE`], [`ids::SPACE`]. Handles `zoneList`, `zoneMembers`, `userList`,
//! `zoneInviteSent`, `zoneInvitePrompt`, `zoneInviteResult`, `petSpritesLoaded`
//! (travel answers are [`crate::nav`]'s). Sends `requestZones`, `editZone`,
//! `deleteZone`, `zoneSetOwner`, `zoneSetPrivate`, `zoneMembers`, `zoneAclAdd`, `zoneAclRemove`,
//! `zoneInvite`, `zoneInviteRespond`, `requestUserList`, `setZonePets` (the portal picker is
//! pa-ui-panels'). REST:
//! `/admin/zone/:id/admins` (GET/POST/DELETE), `PUT /admin/zone/:id/password`.

use std::collections::BTreeSet;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::egui::{self, Align2, Color32, FontId, Frame, Id, Margin, Order, RichText, Sense, Ui, Vec2};
use pa_client_core::emoji;
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::{Outbox, ServerMsg, Viewer, ZoneData};
use pa_client_core::server_io::ServerAccess;
use pa_client_core::widgets::{self, WidgetEvent, ZoneAdminsWidget, ZonePasswordWidget};
use pa_client_core::{ClaimedClick, Panels, WorldClickClaim};
use serde_json::{Value, json};

use crate::chat::{ChatState, stamp};
use crate::common::{
    self, DEFAULT_ZONE, DialogSlot, DialogTag, ERR, Primitives, Side, StatusLine, clean_name, ids, is_zone_id, js_arr,
    js_str,
};
use crate::nav::{GoToZone, remember_zone};

/// `ZoneConfig`: the fields the chrome reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZoneConfig {
    pub id: String,
    pub label: String,
    pub private: bool,
    pub locked: bool,
    pub owner_id: Option<String>,
    /// `None` = every pet variant.
    pub pets: Option<Vec<String>>,
}

pub fn parse_zone(v: &Value) -> Option<ZoneConfig> {
    let id = v.get("id")?.as_str()?.to_owned();
    Some(ZoneConfig {
        label: v.get("label").and_then(Value::as_str).unwrap_or(&id).to_owned(),
        private: v.get("private").and_then(Value::as_bool).unwrap_or(false),
        locked: v.get("locked").and_then(Value::as_bool).unwrap_or(false),
        owner_id: v
            .get("ownerId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        pets: v
            .get("pets")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()),
        id,
    })
}

/// The zone list and where we are.
#[derive(Resource, Debug, Clone, Default)]
pub struct Zones {
    pub list: Vec<ZoneConfig>,
    /// The zone we are in (`zoneList.current`, else the map's zone).
    pub current: String,
}

impl Zones {
    pub fn get(&self, id: &str) -> Option<&ZoneConfig> {
        self.list.iter().find(|z| z.id == id)
    }
    /// The menu-bar label: `Zone` before the first list, else the current zone's label or its id.
    pub fn current_label(&self) -> String {
        if self.list.is_empty() {
            return "Zone".into();
        }
        self.get(&self.current)
            .map_or_else(|| self.current.clone(), |z| z.label.clone())
    }
}

/// What the viewer may do (UX gates only; the server decides).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    pub user_id: String,
    pub username: String,
    pub is_admin: bool,
    pub zone_admin: bool,
}

impl Who {
    pub fn of(v: &Viewer) -> Who {
        Who {
            user_id: v.user_id.clone(),
            username: v.username.clone(),
            is_admin: v.is_admin,
            zone_admin: v.zone_admin,
        }
    }
    /// `assetsAdmin`: a global admin (or open dev mode without accounts).
    pub fn assets_admin(&self) -> bool {
        self.user_id.is_empty() || self.is_admin
    }
    /// `zoneEditAdmin`.
    pub fn zone_edit_admin(&self) -> bool {
        self.assets_admin() || self.zone_admin
    }
}

/// Which controls a Space-panel row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowControls {
    /// 🐾 and ✎.
    pub edit: bool,
    /// ✕.
    pub delete: bool,
    /// 👤.
    pub admins: bool,
    /// ⚙.
    pub settings: bool,
    /// 👑.
    pub take: bool,
}

pub fn row_controls(z: &ZoneConfig, current: &str, who: &Who) -> RowControls {
    let assets = who.assets_admin();
    let edit = assets || (z.id == current && who.zone_admin);
    let owner = !who.user_id.is_empty() && z.owner_id.as_deref() == Some(who.user_id.as_str());
    RowControls {
        edit,
        delete: edit && z.id != DEFAULT_ZONE,
        admins: assets || owner,
        settings: owner,
        take: assets && z.owner_id.is_none(),
    }
}

/// `🐾<n|all>`.
pub fn pet_count(z: &ZoneConfig) -> String {
    z.pets.as_ref().map_or_else(|| "all".into(), |p| p.len().to_string())
}

/// A login-id suggestion (`userList`) and the autocomplete: one implementation, in core.
pub use pa_client_core::widgets::{AcUser, filter_users as suggest};

/// `zoneInviteSent` → the line under the invite field.
pub fn invite_sent_line(m: &Value) -> (String, Color32) {
    match m.get("error").and_then(Value::as_str) {
        Some("not online") => ("That user is not online right now.".into(), ERR),
        Some(e) => (format!("Could not invite: {e}."), ERR),
        None => (format!("Invite sent to {}.", js_str(m, "targetUserId")), tok::LIVE),
    }
}

/// `zoneInviteResult` → the inviter's system line.
pub fn invite_result_line(m: &Value) -> String {
    let by = m.get("byName").and_then(Value::as_str).unwrap_or("They");
    let label = m.get("zoneLabel").and_then(Value::as_str).unwrap_or("your zone");
    if m.get("accepted").and_then(Value::as_bool).unwrap_or(false) {
        format!("{by} joined \u{201c}{label}\u{201d}.")
    } else {
        format!("{by} declined your invite to \u{201c}{label}\u{201d}.")
    }
}

/// `setZonePets.pets`: the enabled slots in roster order, or `null` when every slot is on.
pub fn pets_payload(roster: &[(String, String)], enabled: &BTreeSet<String>) -> Value {
    let keys: Vec<&String> = roster.iter().map(|(k, _)| k).filter(|k| enabled.contains(*k)).collect();
    if keys.len() == roster.len() {
        Value::Null
    } else {
        json!(keys)
    }
}

/// Status line while "set arrival point" is armed.
pub const ARRIVE_STATUS: &str = "Click a floor tile to set where players arrive in this zone.";
/// Status line for a blank rename.
pub const EMPTY_NAME: &str = "A zone name can\u{2019}t be empty.";

/// `{userId, name, isAdmin}` (the definition the admin overlay uses too).
pub use pa_client_core::widgets::Member;

fn member(v: &Value) -> Option<Member> {
    v.is_object().then(|| Member {
        user_id: js_str(v, "userId"),
        name: js_str(v, "name"),
        is_admin: v.get("isAdmin").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// The zone settings dialog (opened by `zoneMembers`).
#[derive(Default)]
struct SettingsDlg {
    id: String,
    label: String,
    private: bool,
    owner: Option<Member>,
    admins: Vec<Member>,
    acl: Vec<Member>,
    add: String,
    invite: String,
    invite_msg: Option<(String, Color32)>,
    pw: ZonePasswordWidget,
    pw_error: Option<String>,
}

/// The zone-admins dialog: the shared widget in a dialog.
#[derive(Default)]
struct AdminsDlg {
    id: String,
    label: String,
    widget: ZoneAdminsWidget,
    error: Option<String>,
}

/// The pets card.
struct PetsCard {
    id: String,
    label: String,
    enabled: BTreeSet<String>,
}

/// Everything open in this module.
#[derive(Resource, Default)]
pub struct ZoneUi {
    settings: Option<SettingsDlg>,
    admins: Option<AdminsDlg>,
    pets: Option<PetsCard>,
    /// The next floor click sets this zone's arrival point.
    pub arrival_armed: bool,
    users: Option<Vec<AcUser>>,
    /// Pet slots in roster order: (`<kind>_<variant>`, label).
    pub roster: Vec<(String, String)>,
}

pub struct ZonesPlugin;

impl Plugin for ZonesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Zones>()
            .init_resource::<ZoneUi>()
            .add_systems(Update, (track_zone, receive, answers).chain())
            .add_systems(
                EguiPrimaryContextPass,
                (draw_zone_list, draw_space, draw_settings, draw_admins, draw_pets),
            )
            .add_systems(Update, arrival_click);
    }
}

/// The zone we are in follows the map (a `joinZone` moves us without a reconnect); anything open
/// about the previous zone closes.
fn track_zone(data: Res<ZoneData>, mut zones: ResMut<Zones>, mut ui: ResMut<ZoneUi>, mut slot: ResMut<DialogSlot>) {
    if data.is_changed()
        && let Some(z) = &data.zone
        && zones.current != *z
    {
        zones.current.clone_from(z);
        ui.pets = None;
        ui.arrival_armed = false;
        slot.0 = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn receive(
    mut rx: MessageReader<ServerMsg>,
    mut zones: ResMut<Zones>,
    mut ui: ResMut<ZoneUi>,
    mut prims: ResMut<Primitives>,
    mut chat: ResMut<ChatState>,
    mut slot: ResMut<DialogSlot>,
    time: Res<Time<Real>>,
) {
    for m in rx.read() {
        let b = &m.body;
        match m.ty.as_str() {
            "zoneList" => {
                let list: Vec<ZoneConfig> = js_arr(b, "zones").iter().filter_map(parse_zone).collect();
                if !list.is_empty() {
                    zones.list = list;
                }
                let cur = js_str(b, "current");
                if is_zone_id(&cur) {
                    remember_zone(&cur);
                    zones.current = cur;
                }
            }
            "zoneMembers" => {
                let id = js_str(b, "id");
                let Some(z) = zones.get(&id).cloned() else { continue };
                let keep = ui.settings.take().filter(|d| d.id == id);
                let mut d = keep.unwrap_or_else(|| SettingsDlg {
                    id: z.id.clone(),
                    label: z.label.clone(),
                    private: z.private,
                    pw: ZonePasswordWidget::new(z.locked),
                    ..default()
                });
                d.owner = b.get("owner").and_then(member);
                d.admins = js_arr(b, "admins").iter().filter_map(member).collect();
                d.acl = js_arr(b, "acl").iter().filter_map(member).collect();
                ui.settings = Some(d);
                slot.0 = Some("zone-settings");
            }
            "userList" => {
                ui.users = Some(
                    js_arr(b, "users")
                        .iter()
                        .filter(|u| u.is_object())
                        .map(|u| AcUser {
                            user_id: js_str(u, "userId"),
                            label: js_str(u, "name"),
                            is_admin: u.get("isAdmin").and_then(Value::as_bool).unwrap_or(false),
                        })
                        .collect(),
                );
            }
            "zoneInviteSent" => {
                if let Some(d) = &mut ui.settings {
                    d.invite_msg = Some(invite_sent_line(b));
                }
            }
            "zoneInvitePrompt" => {
                let zone_id = js_str(b, "zoneId");
                if !is_zone_id(&zone_id) {
                    continue;
                }
                let label = b
                    .get("zoneLabel")
                    .and_then(Value::as_str)
                    .unwrap_or(&zone_id)
                    .to_owned();
                let from = b.get("fromName").and_then(Value::as_str).unwrap_or("Someone");
                prims.confirm(
                    DialogTag::InviteRespond(zone_id.clone()),
                    format!("{from} invites you into their zone \u{201c}{label}\u{201d}. Join now?"),
                    "Join",
                    false,
                );
            }
            "zoneInviteResult" => {
                let now = time.elapsed_secs_f64() * 1000.0;
                chat.add_system_line(&invite_result_line(b), stamp(None), now);
            }
            "petSpritesLoaded" => {
                let mut roster = Vec::new();
                for (key, kind) in [("dogs", "dog"), ("cats", "cat"), ("birds", "bird")] {
                    for (i, e) in js_arr(b, key).iter().enumerate() {
                        let name = js_str(e, "name");
                        let label = if name.is_empty() { format!("{kind} {i}") } else { name };
                        roster.push((format!("{kind}_{i}"), label));
                    }
                }
                ui.roster = roster;
            }
            _ => {}
        }
    }
}

/// The answers to this module's confirm/prompt primitives.
fn answers(mut prims: ResMut<Primitives>, mut out: ResMut<Outbox>, mut status: ResMut<StatusLine>) {
    let mine = prims.take(|t| {
        matches!(
            t,
            DialogTag::DeleteZone(_) | DialogTag::RenameZone(_) | DialogTag::InviteRespond(_)
        )
    });
    for a in mine {
        match a.tag {
            DialogTag::DeleteZone(id) if a.confirmed => out.send("deleteZone", json!({ "id": id })),
            DialogTag::RenameZone(id) if a.confirmed => {
                let label = a.value.unwrap_or_default();
                let label = label.trim();
                if label.is_empty() {
                    status.0 = EMPTY_NAME.into();
                } else {
                    out.send("editZone", json!({ "id": id, "label": label }));
                }
            }
            DialogTag::InviteRespond(zone_id) => {
                out.send("zoneInviteRespond", json!({ "zoneId": zone_id, "accept": a.confirmed }))
            }
            _ => {}
        }
    }
}

// --- the 🚪 zone list ----------------------------------------------------------------------------

fn draw_zone_list(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    zones: Res<Zones>,
    mut go: MessageWriter<GoToZone>,
) -> Result {
    let mut open = panels.is_open(ids::ZONE);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let mut travel = None;
    common::popover(ctx, ids::ZONE, "Travel", Side::Left, &mut open, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if zones.list.is_empty() {
            ui.label(RichText::new("No zones yet.").color(tok::DIM));
        }
        for z in &zones.list {
            let here = z.id == zones.current;
            let label = format!("\u{1F6AA} {}", z.label);
            let r = kit::pa_menurow(ui, &label, Some(if here { "\u{25cf} here" } else { "Go" }), here, false);
            if !here && r.clicked() {
                travel = Some(z.id.clone());
            }
        }
    });
    panels.set(ids::ZONE, open);
    if let Some(zone) = travel {
        panels.close(ids::ZONE);
        go.write(GoToZone { zone });
    }
    Ok(())
}

// --- the 🌐 Space panel --------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_space(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    zones: Res<Zones>,
    viewer: Res<Viewer>,
    mut ui_state: ResMut<ZoneUi>,
    mut out: ResMut<Outbox>,
    mut prims: ResMut<Primitives>,
    mut go: MessageWriter<GoToZone>,
    mut status: ResMut<StatusLine>,
    mut slot: ResMut<DialogSlot>,
    mut was_open: Local<bool>,
) -> Result {
    let mut open = panels.is_open(ids::SPACE);
    if open && !*was_open {
        out.send("requestZones", Value::Null);
    }
    *was_open = open;
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let who = Who::of(&viewer);
    let mut close_menus = false;
    common::popover(ctx, ids::SPACE, "Space", Side::Left, &mut open, |ui| {
        let you = if who.user_id.is_empty() {
            "anonymous viewer".to_owned()
        } else {
            let name = if who.username.is_empty() {
                &who.user_id
            } else {
                &who.username
            };
            if who.is_admin {
                format!("\u{2605} {name} (admin)")
            } else {
                name.clone()
            }
        };
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // `.who-am-i.muted`: 0.82 rem, a 1 px rule .5 rem below it and .6 rem under that.
        let wf = egui::FontId::proportional(0.82 * tok::REM);
        let (wr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 19.0), egui::Sense::hover());
        pa_client_core::emoji::paint_text(ui.painter(), wr.left(), wr.center().y, &format!("You: {you}"), &wf, tok::DIM);
        ui.add_space(0.5 * tok::REM);
        let (rr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().rect_filled(rr, 0, common::SEPARATOR);
        ui.add_space(0.6 * tok::REM);
        for z in &zones.list {
            let c = row_controls(z, &zones.current, &who);
            let here = z.id == zones.current;
            // `#pa-zones .item`: padding .4 / .1 rem, gap .5 rem, a 1 px rule under it.
            let (item, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 57.0), egui::Sense::hover());
            ui.painter().rect_filled(
                egui::Rect::from_min_size(egui::pos2(item.left(), item.bottom() - 1.0), Vec2::new(item.width(), 1.0)),
                0,
                common::SEPARATOR,
            );
            let name_color = if here { tok::HIGHLIGHT } else { tok::TEXT };
            let lock = if z.private { " \u{1F510}" } else { "" };
            let nx = item.left() + 0.1 * tok::REM;
            pa_client_core::emoji::paint_text(
                ui.painter(),
                nx,
                item.top() + 8.0 + 10.0,
                &format!("{}{lock}", z.label),
                &egui::FontId::proportional(tok::REM),
                name_color,
            );
            pa_client_core::emoji::paint_text(
                ui.painter(),
                nx,
                item.top() + 8.0 + 31.0,
                &format!("{} \u{b7} \u{1F43E}{}", z.id, pet_count(z)),
                &egui::FontId::proportional(0.78 * tok::REM),
                tok::DIM,
            );
            // The controls, from the right edge inwards, in reverse reading order.
            let mut right = item.right() - 0.1 * tok::REM;
            let mut button = |ui: &mut Ui, label: &str, tip: &str| -> bool {
                let size = kit::small_button_size(ui.painter(), label);
                let rect = egui::Rect::from_min_size(
                    egui::pos2(right - size.x, item.center().y - 0.5 - size.y / 2.0 + 0.5),
                    size,
                );
                right -= size.x + 0.5 * tok::REM;
                kit::small_button_at(ui, rect, label, Tone::Plain).on_hover_text(tip).clicked()
            };
            if c.take && button(ui, "\u{1F451}", "Take ownership") {
                out.send("zoneSetOwner", json!({ "id": z.id, "ownerId": who.user_id }));
            }
            if c.settings && button(ui, "\u{2699}", "Privacy & access") {
                out.send("zoneMembers", json!({ "id": z.id }));
                out.send("requestUserList", Value::Null);
            }
            if c.admins && button(ui, "\u{1F464}", "Zone admins") {
                ui_state.admins = Some(AdminsDlg {
                    id: z.id.clone(),
                    label: z.label.clone(),
                    ..default()
                });
                slot.0 = Some("zone-admins");
                out.send("requestUserList", Value::Null);
            }
            if c.delete && button(ui, "\u{2715}", "Delete zone") {
                prims.confirm(
                    DialogTag::DeleteZone(z.id.clone()),
                    format!("Delete zone \"{}\" and its layouts?", z.label),
                    "Delete",
                    true,
                );
            }
            if c.edit && button(ui, "\u{270e}", "Rename") {
                prims.prompt(
                    DialogTag::RenameZone(z.id.clone()),
                    format!("Rename zone \"{}\":", z.label),
                    &z.label,
                    32,
                );
            }
            if c.edit && button(ui, "\u{1F43E}", "Pets") {
                let enabled: BTreeSet<String> = match &z.pets {
                    None => ui_state.roster.iter().map(|(k, _)| k.clone()).collect(),
                    Some(p) => p.iter().cloned().collect(),
                };
                ui_state.pets = Some(PetsCard {
                    id: z.id.clone(),
                    label: z.label.clone(),
                    enabled,
                });
            }
            if here {
                let hf = egui::FontId::proportional(tok::REM);
                let t = "\u{25cf} here";
                let tw = pa_client_core::emoji::text_width(ui.painter(), t, &hf, tok::HIGHLIGHT);
                pa_client_core::emoji::paint_text(ui.painter(), right - tw, item.center().y + 1.5, t, &hf, tok::HIGHLIGHT);
            } else if button(ui, "Go", "") {
                go.write(GoToZone { zone: z.id.clone() });
            }
        }
        if who.zone_edit_admin() {
            // `#pa-zones .foot`: .8 rem above, a 1 px rule, .7 rem of padding.
            ui.add_space(0.8 * tok::REM);
            let (fr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter().rect_filled(fr, 0, common::SEPARATOR);
            ui.add_space(0.7 * tok::REM);
            let label = "\u{1F4CD} Set arrival point (this zone)";
            let size = Vec2::new(ui.available_width(), kit::small_button_size(ui.painter(), label).y);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            if kit::small_button_at(ui, rect, label, Tone::Plain).clicked() {
                close_menus = true;
                ui_state.arrival_armed = true;
                status.0 = ARRIVE_STATUS.into();
            }
        }
    });
    panels.set(ids::SPACE, open);
    if close_menus {
        for m in ids::MENUS {
            panels.close(m);
        }
    }
    Ok(())
}

/// A login-id field with the user-list suggestions under it while it has focus (core's widget).
fn login_field(ui: &mut Ui, id: Id, value: &mut String, users: Option<&[AcUser]>, width: f32) {
    widgets::login_field_pa(ui, id, value, users.unwrap_or(&[]), "login id", width);
}

/// The 22 px line the original keeps under a field for its answer (empty until there is one), 7 px
/// below the row above.
fn status_line(ui: &mut Ui, text: Option<(&str, Color32)>) {
    ui.add_space(7.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    if let Some((t, c)) = text {
        emoji::paint_text(ui.painter(), r.left(), r.center().y, t, &FontId::proportional(17.0), c);
    }
}

// --- zone settings dialog ------------------------------------------------------------------------

fn privacy_label(private: bool) -> &'static str {
    if private {
        "\u{1F510} Private"
    } else {
        "\u{1F513} Public"
    }
}

fn privacy_hint(private: bool) -> &'static str {
    if private {
        "Only the access list above (plus the owner, zone-admins and global admins) may enter."
    } else {
        "Anyone can enter."
    }
}

fn draw_settings(
    mut contexts: EguiContexts,
    mut st: ResMut<ZoneUi>,
    mut out: ResMut<Outbox>,
    mut slot: ResMut<DialogSlot>,
    access: Option<Res<ServerAccess>>,
) -> Result {
    let st = &mut *st;
    if st.settings.is_some() && slot.0 != Some("zone-settings") {
        st.settings = None;
    }
    let Some(d) = &mut st.settings else { return Ok(()) };
    let ctx = contexts.ctx_mut()?;
    let users = st.users.as_deref();
    let title = format!("Zone settings \u{2014} {}", d.label);
    let outcome = common::pa_dialog(
        ctx,
        "zone-settings",
        &title,
        22.0 * tok::REM,
        |ui| {
            let font17 = FontId::proportional(17.0);
            common::field_label(ui, "Privacy");
            let hint_font = FontId::proportional(16.4);
            let label = privacy_label(d.private);
            let bsz = kit::dialog_b_size(ui.painter(), label);
            let hint_w = ui.available_width() - bsz.x - 12.0;
            let hint_lines = kit::wrap_words(ui.painter(), privacy_hint(d.private), &hint_font, hint_w);
            let row_h = 40.0f32.max(20.0 * hint_lines.len() as f32);
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());
            let btn = egui::Rect::from_min_size(row.min, bsz);
            let tone = if d.private { Tone::Primary } else { Tone::Plain };
            if kit::button_at_look(ui, btn, label, kit::Look::PA_B_17, tone).clicked() {
                d.private = !d.private;
                out.send("zoneSetPrivate", json!({ "id": d.id, "private": d.private }));
            }
            let top = row.center().y - 10.0 * hint_lines.len() as f32;
            for (i, l) in hint_lines.iter().enumerate() {
                emoji::paint_text(ui.painter(), btn.right() + 12.0, top + 10.0 + 20.0 * i as f32, l, &hint_font, tok::DIM);
            }
            ui.add_space(17.0);
            common::field_label(ui, "Who has access");
            if d.owner.is_none() && d.admins.is_empty() && d.acl.is_empty() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
                emoji::paint_text(ui.painter(), r.left(), r.center().y, "No one has special access yet.", &font17, tok::DIM);
            }
            let rows = d
                .owner
                .iter()
                .map(|m| (m, "\u{1F451} owner", false))
                .chain(
                    d.admins
                        .iter()
                        .map(|m| (m, "\u{1F6E0} zone-admin (edits the layout)", false)),
                )
                .chain(d.acl.iter().map(|m| (m, "\u{2713} access list", true)));
            let mut remove = None;
            kit::pa_scroll(ui, "zone-members", 11.0 * tok::REM, [true, true], 0.0, false, |ui| {
                    for (m, sub, removable) in rows {
                        let h = if removable { 28.0 } else { 20.0 };
                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
                        // One inline run on one baseline: the star is a fallback glyph that the picture
                        // sits a pixel above the text's, the muted span follows two pixels after.
                        let mut nw = 0.0;
                        if m.is_admin {
                            nw += emoji::paint_text(ui.painter(), r.left(), r.center().y + 1.0, "\u{2605} ", &font17, tok::TEXT);
                        }
                        nw += emoji::paint_text(ui.painter(), r.left() + nw, r.center().y, &m.name, &font17, tok::TEXT);
                        emoji::paint_text(
                            ui.painter(),
                            r.left() + nw + 2.0,
                            r.center().y + 1.5,
                            sub,
                            &FontId::proportional(15.2),
                            tok::DIM,
                        );
                        if removable {
                            let size = kit::small_button_size(ui.painter(), "Remove");
                            let b = egui::Rect::from_min_size(
                                egui::pos2(r.right() - size.x, r.center().y - size.y / 2.0),
                                size,
                            );
                            if kit::small_button_at(ui, b, "Remove", Tone::Plain).clicked() {
                                remove = Some(m.user_id.clone());
                            }
                        }
                    }
                });
            if let Some(uid) = remove {
                out.send("zoneAclRemove", json!({ "id": d.id, "userId": uid }));
            }
            ui.add_space(10.0);
            let add_w = kit::dialog_b_size(ui.painter(), "Add to access list").x;
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 39.0), Sense::hover());
            let field_w = row.width() - add_w - 7.0;
            let mut fld = ui.new_child(egui::UiBuilder::new().max_rect(row));
            login_field(&mut fld, Id::new(("zone-acl-add", &d.id)), &mut d.add, users, field_w);
            let b = egui::Rect::from_min_size(egui::pos2(row.right() - add_w, row.top()), Vec2::new(add_w, 39.0));
            if kit::button_at_look(ui, b, "Add to access list", kit::Look::PA_B_17, Tone::Plain).clicked() {
                let uid = clean_name(&d.add, 32);
                if !uid.is_empty() {
                    out.send("zoneAclAdd", json!({ "id": d.id, "userId": uid }));
                    d.add.clear();
                }
            }
            ui.add_space(17.0);
            common::field_label(ui, "Invite someone now");
            let inv_w = kit::dialog_b_size(ui.painter(), "Invite").x;
            let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 39.0), Sense::hover());
            let mut fld = ui.new_child(egui::UiBuilder::new().max_rect(row));
            login_field(&mut fld, Id::new(("zone-invite", &d.id)), &mut d.invite, users, row.width() - inv_w - 7.0);
            let b = egui::Rect::from_min_size(egui::pos2(row.right() - inv_w, row.top()), Vec2::new(inv_w, 39.0));
            if kit::button_at_look(ui, b, "Invite", kit::Look::PA_B_17, Tone::Primary).clicked() {
                let uid = clean_name(&d.invite, 32);
                if !uid.is_empty() {
                    out.send("zoneInvite", json!({ "id": d.id, "userId": uid }));
                    d.invite_msg = Some((format!("Inviting {uid}\u{2026}"), tok::TEXT));
                }
            }
            status_line(ui, d.invite_msg.as_ref().map(|(t, c)| (t.as_str(), *c)));
            ui.add_space(17.0);
            common::field_label(ui, "Entry password");
            if let Some(a) = access.as_deref() {
                match d.pw.show_pa(ui, a, &d.id) {
                    Some(WidgetEvent::Locked(_)) => d.pw_error = None,
                    Some(WidgetEvent::Failed(action, e)) => d.pw_error = Some(failure_line(action, e)),
                    None => {}
                }
            }
            status_line(ui, d.pw_error.as_deref().map(|e| (e, ERR)));
            ui.add_space(17.0);
        },
        |_| {},
    );
    if outcome.cancelled {
        st.settings = None;
        slot.0 = None;
    }
    Ok(())
}

/// `<Action> failed: <error>.` or `<Action> failed.` (the widgets' error line).
fn failure_line(action: &str, e: Option<String>) -> String {
    match e {
        Some(e) => format!("{action} failed: {e}."),
        None => format!("{action} failed."),
    }
}

// --- zone admins dialog --------------------------------------------------------------------------

fn draw_admins(
    mut contexts: EguiContexts,
    mut st: ResMut<ZoneUi>,
    mut slot: ResMut<DialogSlot>,
    access: Option<Res<ServerAccess>>,
) -> Result {
    let st = &mut *st;
    if st.admins.is_some() && slot.0 != Some("zone-admins") {
        st.admins = None;
    }
    let Some(d) = &mut st.admins else { return Ok(()) };
    let Some(access) = access else { return Ok(()) };
    let ctx = contexts.ctx_mut()?;
    let users = st.users.as_deref().unwrap_or(&[]);
    let title = format!("Zone admins \u{2014} {}", d.label);
    let outcome = common::pa_dialog(
        ctx,
        "zone-admins",
        &title,
        22.0 * tok::REM,
        |ui| {
            common::field_label(ui, "Zone admins may edit this zone's layout");
            match d.widget.show_pa(ui, &access, &d.id, users) {
                Some(WidgetEvent::Failed(action, e)) => d.error = Some(failure_line(action, e)),
                Some(WidgetEvent::Locked(_)) => {}
                None => {}
            }
            status_line(ui, d.error.as_deref().map(|e| (e, ERR)));
            ui.add_space(17.0);
        },
        |_| {},
    );
    if outcome.cancelled {
        st.admins = None;
        slot.0 = None;
    }
    Ok(())
}

// --- pets card -----------------------------------------------------------------------------------

fn draw_pets(mut contexts: EguiContexts, mut st: ResMut<ZoneUi>, mut out: ResMut<Outbox>) -> Result {
    let st = &mut *st;
    let Some(card) = &mut st.pets else { return Ok(()) };
    let ctx = contexts.ctx_mut()?;
    let mut close = false;
    let mut send = false;
    egui::Window::new("pa-social-zone-pets")
        .id(Id::new("pa-social/zone-pets"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(ctx, |ui| {
            Frame::new().inner_margin(Margin::same(20)).show(ui, |ui| {
                ui.set_width(280.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                // The title is a 1.15 rem line, 27 px high, 12 px above the first row.
                let (t, _) = ui.allocate_exact_size(Vec2::new(280.0, 27.0), Sense::hover());
                let title = format!("\u{1F43E} pets \u{2014} {}", card.label);
                emoji::paint_text(ui.painter(), t.left(), t.center().y, &title, &FontId::proportional(23.0), tok::TEXT_BRIGHT);
                ui.add_space(12.0);
                kit::pa_scroll(ui, "zone-pets", ctx.content_rect().height() * 0.55, [true, true], 0.0, false, |ui| {
                        if st.roster.is_empty() {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(280.0, 30.0), Sense::hover());
                            emoji::paint_text(ui.painter(), r.left(), r.center().y, "No pet variants loaded.", &FontId::proportional(20.0), tok::DIM);
                        }
                        for (key, label) in &st.roster {
                            let mut on = card.enabled.contains(key);
                            let (row, rr) = ui.allocate_exact_size(Vec2::new(280.0, 30.0), Sense::click());
                            let boxr = egui::Rect::from_min_size(egui::pos2(row.left() + 4.0, row.top() + 8.5), Vec2::splat(13.0));
                            let mut changed = kit::chrome_checkbox(ui, boxr, &mut on).clicked();
                            if rr.clicked() && !changed {
                                on = !on;
                                changed = true;
                            }
                            emoji::paint_text(ui.painter(), row.left() + 30.0, row.center().y, label, &FontId::proportional(20.0), tok::TEXT);
                            if changed {
                                if on {
                                    card.enabled.insert(key.clone());
                                } else {
                                    card.enabled.remove(key);
                                }
                                send = true;
                            }
                        }
                    });
                ui.add_space(14.0);
                let (row, _) = ui.allocate_exact_size(Vec2::new(280.0, 39.0), Sense::hover());
                let w = (280.0 - 20.0) / 3.0;
                let look = kit::Look { size: 19.0, ..kit::Look::PA_B_17 };
                for (i, name) in ["All", "None", "Close"].into_iter().enumerate() {
                    let r = egui::Rect::from_min_size(egui::pos2(row.left() + i as f32 * (w + 10.0), row.top()), Vec2::new(w, 39.0));
                    if kit::button_at_look(ui, r, name, look, Tone::Plain).clicked() {
                        match i {
                            0 => {
                                card.enabled = st.roster.iter().map(|(k, _)| k.clone()).collect();
                                send = true;
                            }
                            1 => {
                                card.enabled.clear();
                                send = true;
                            }
                            _ => close = true,
                        }
                    }
                }
            });
            kit::paint_bevel(
                ui,
                ui.min_rect().expand(tok::BORDER_W),
                tok::PANEL_BEVEL_TOP,
                tok::PANEL_BEVEL_BOTTOM,
                tok::PANEL_RADIUS,
            );
        });
    if send {
        out.send(
            "setZonePets",
            json!({ "id": card.id, "pets": pets_payload(&st.roster, &card.enabled) }),
        );
    }
    if close {
        st.pets = None;
    }
    Ok(())
}

// --- set arrival point ---------------------------------------------------------------------------

/// While armed, the next left click on the world (not on a panel) sends `editZone {id, arrive}`.
#[allow(clippy::too_many_arguments)]
/// Who claims the world click for "Set arrival point".
pub const ARRIVAL_CLAIM: &str = "zone-arrival";

/// "Set arrival point": while armed, this module holds the world's next click
/// ([`WorldClickClaim`]), so the renderer neither walks nor selects on it and hands it over.
fn arrival_click(
    mut st: ResMut<ZoneUi>,
    zones: Res<Zones>,
    mut out: ResMut<Outbox>,
    mut status: ResMut<StatusLine>,
    mut claim: ResMut<WorldClickClaim>,
    mut clicks: MessageReader<ClaimedClick>,
) {
    for c in clicks.read() {
        if c.by != ARRIVAL_CLAIM || !st.arrival_armed {
            continue;
        }
        st.arrival_armed = false;
        out.send(
            "editZone",
            json!({ "id": zones.current, "arrive": { "col": c.col, "row": c.row } }),
        );
        status.0 = format!("Arrival point set to ({}, {}).", c.col, c.row);
    }
    if st.arrival_armed {
        if claim.claimed_by() != Some(ARRIVAL_CLAIM) {
            claim.claim(ARRIVAL_CLAIM);
        }
    } else {
        claim.release(ARRIVAL_CLAIM);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(id: &str, owner: Option<&str>) -> ZoneConfig {
        ZoneConfig {
            id: id.into(),
            label: id.into(),
            owner_id: owner.map(Into::into),
            ..default()
        }
    }

    #[test]
    fn parses_zone_config() {
        let v = json!({"id": "a", "label": "A", "private": true, "locked": true, "ownerId": "me", "pets": ["cat_0"]});
        let c = parse_zone(&v).unwrap();
        assert_eq!(c.label, "A");
        assert!(c.private && c.locked);
        assert_eq!(c.owner_id.as_deref(), Some("me"));
        assert_eq!(c.pets, Some(vec!["cat_0".to_owned()]));
        let c = parse_zone(&json!({"id": "b", "pets": null})).unwrap();
        assert_eq!(c.label, "b");
        assert_eq!(pet_count(&c), "all");
        assert!(parse_zone(&json!({"label": "x"})).is_none());
    }

    #[test]
    fn row_controls_by_role() {
        let user = Who {
            user_id: "me".into(),
            ..default()
        };
        let c = row_controls(&z("mine", Some("me")), "elsewhere", &user);
        assert_eq!(
            c,
            RowControls {
                edit: false,
                delete: false,
                admins: true,
                settings: true,
                take: false
            }
        );
        let za = Who {
            user_id: "me".into(),
            zone_admin: true,
            ..default()
        };
        let c = row_controls(&z(DEFAULT_ZONE, None), DEFAULT_ZONE, &za);
        assert!(c.edit && !c.delete, "the default zone cannot be deleted");
        let admin = Who {
            user_id: "root".into(),
            is_admin: true,
            ..default()
        };
        let c = row_controls(&z("x", None), "y", &admin);
        assert_eq!(
            c,
            RowControls {
                edit: true,
                delete: true,
                admins: true,
                settings: false,
                take: true
            }
        );
    }

    #[test]
    fn current_label() {
        let mut zs = Zones::default();
        assert_eq!(zs.current_label(), "Zone");
        zs.list = vec![ZoneConfig {
            id: "a".into(),
            label: "Alpha".into(),
            ..default()
        }];
        zs.current = "a".into();
        assert_eq!(zs.current_label(), "Alpha");
        zs.current = "b".into();
        assert_eq!(zs.current_label(), "b");
    }

    #[test]
    fn suggestions() {
        let users: Vec<AcUser> = (0..30)
            .map(|i| AcUser {
                user_id: format!("u{i}"),
                label: format!("Name{i}"),
                is_admin: false,
            })
            .collect();
        assert_eq!(suggest(&users, "").len(), 20);
        assert_eq!(suggest(&users, " NAME2 ").len(), 1 + 10);
        assert_eq!(suggest(&users, "u29")[0].user_id, "u29");
    }

    #[test]
    fn invite_lines() {
        assert_eq!(
            invite_sent_line(&json!({"error": "not online"})).0,
            "That user is not online right now."
        );
        assert_eq!(invite_sent_line(&json!({"error": "nope"})).0, "Could not invite: nope.");
        assert_eq!(
            invite_sent_line(&json!({"targetUserId": "bob"})).0,
            "Invite sent to bob."
        );
        assert_eq!(
            invite_result_line(&json!({"byName": "Bob", "zoneLabel": "Den", "accepted": true})),
            "Bob joined \u{201c}Den\u{201d}."
        );
        assert_eq!(
            invite_result_line(&json!({})),
            "They declined your invite to \u{201c}your zone\u{201d}."
        );
    }

    #[test]
    fn pets_payload_is_null_when_all() {
        let roster = vec![
            ("dog_0".to_owned(), "Rex".to_owned()),
            ("cat_0".to_owned(), "Tom".to_owned()),
        ];
        let all: BTreeSet<String> = ["dog_0", "cat_0"].iter().map(|s| s.to_string()).collect();
        assert_eq!(pets_payload(&roster, &all), Value::Null);
        let one: BTreeSet<String> = ["cat_0".to_owned()].into();
        assert_eq!(pets_payload(&roster, &one), json!(["cat_0"]));
        assert_eq!(pets_payload(&roster, &BTreeSet::new()), json!([]));
    }
}
