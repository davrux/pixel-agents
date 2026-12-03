//! Every `onMessage` handler of `SimRoom.ts` (plus the arcade's), one match arm each, with the
//! same validation, the same permission checks and the same refusals — silent where the
//! TypeScript is silent. A payload is untrusted: identity always comes from the session
//! (`self.clients[sid].auth`), never from a field of the message.

use pa_api::app_store::AssetRow;
use pa_api::art::PLAYER_AVATAR;
use pa_api::bus::ControlEvent;
use pa_api::meeting::store::{MAX_ACTIVE_ROOMS_PER_OWNER, MIN_MEETING_ROOM_PASSWORD_LEN, MeetingRoomStore};
use pa_api::permissions::{Capability, Principal, can};
use pa_api::user_store::{MAX_PASSWORD_LEN, is_valid_password};
use pa_sim::effects::WarpStyleId;
use pa_sim::engine::office_state::RaceSetupPatch;
use pa_sim::types::Direction;
use serde_json::{Value, json};

use crate::js::{collapse_trim, int_field, number, str_field, strict_int, string_of, truthy};
use crate::room::{
    CHAT_MIN_INTERVAL_MS, Ctx, Request, Sid, WORK_STATUSES, Zone, avatar_message, avatar_seed_from, conference_key,
    meeting_room_key, player_avatar_skin_id,
};

/// The most a chat line may be (`.slice(0, 200)`).
const MAX_CHAT_LEN: usize = 200;

/// What a guest on a shared database (`PIXEL_RS_SHARED_DB`) refuses: changes to state the Node
/// server keeps in memory (zones, their rights and pets, the shared art gallery). Written here they
/// would reach the database and stay invisible to Node until its next restart — and Node writing
/// over them from its stale copy. Personal data (position, prefs, avatar, saves) stays allowed.
pub const GUEST_REFUSED: &[&str] = &[
    "zoneSetPrivate",
    "zoneSetOwner",
    "zoneAclAdd",
    "zoneAclRemove",
    "zoneInvite",
    "zoneInviteRespond",
    "editZone",
    "deleteZone",
    "setZonePets",
    "avatarToTemplate",
    "deleteAsset",
];
pub const GUEST_REFUSAL: &str =
    "This server shares its world data with the main server: change zones, rights and the gallery there.";

impl Zone {
    /// `may(client, capability, zoneId = this zone)`: the central policy, from the session.
    pub fn may(&self, ctx: &Ctx, sid: Sid, cap: Capability, zone_id: Option<&str>) -> bool {
        let Some(a) = self.auth(sid) else { return false };
        let p = Principal {
            user_id: a.user_id.clone(),
            is_admin: a.is_admin,
        };
        can(&p, cap, &ctx.api.zones, Some(zone_id.unwrap_or(&self.id)))
    }

    /// `isKnownSkin`: `char_<n>` and currently loaded.
    pub fn is_known_skin(ctx: &Ctx, id: &str) -> bool {
        let shape = id
            .strip_prefix("char_")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        shape && ctx.merged.characters.iter().any(|(c, _)| c == id)
    }

    /// `nextCharTemplateId`.
    fn next_char_template_id(ctx: &Ctx) -> String {
        let max = ctx
            .merged
            .characters
            .iter()
            .filter_map(|(id, _)| id.strip_prefix("char_")?.parse::<i64>().ok())
            .max()
            .unwrap_or(-1);
        format!("char_{}", max + 1)
    }

    /// `zoneMemberView`.
    fn zone_member_view(ctx: &Ctx, user_id: &str) -> Value {
        let u = ctx.api.users.get(user_id);
        let name = u
            .as_ref()
            .map(|u| u.username.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| user_id.to_owned());
        json!({ "userId": user_id, "name": name, "isAdmin": u.is_some_and(|u| u.is_admin) })
    }

    /// `zoneMembersPayload` as the `zoneMembers` message.
    fn zone_members_message(ctx: &Ctx, id: &str) -> Value {
        let owner = ctx.api.zones.zone_owner(id).map(|o| Self::zone_member_view(ctx, &o));
        let admins: Vec<Value> = ctx
            .api
            .zones
            .list_zone_admins(id)
            .iter()
            .map(|u| Self::zone_member_view(ctx, u))
            .collect();
        let acl: Vec<Value> = ctx
            .api
            .zones
            .list_acl(id)
            .iter()
            .map(|u| Self::zone_member_view(ctx, u))
            .collect();
        json!({ "type": "zoneMembers", "id": id, "owner": owner, "admins": admins, "acl": acl })
    }

    /// Persist an avatar and push it to everyone here (`setAvatar`).
    fn set_avatar(&mut self, ctx: &mut Ctx, user_id: &str, row: AssetRow) {
        if let Err(e) = ctx.api.app.save_asset(PLAYER_AVATAR, user_id, &row) {
            bevy::log::warn!("[zone {}] save avatar of {user_id}: {e}", self.id);
            return;
        }
        let sid = player_avatar_skin_id(user_id);
        let msg = avatar_message(&sid, &row);
        if self.avatar_data.contains_key(&sid) {
            self.avatar_data.insert(sid, row);
        }
        self.broadcast(ctx, msg);
    }

    /// One client message. `ty` is the envelope's `type`; `msg` the whole object.
    pub fn handle(&mut self, ctx: &mut Ctx, sid: Sid, ty: &str, msg: &Value) {
        let Some(me) = self.auth(sid).cloned() else { return };
        let player = self.player_of(sid);
        let user_id = me.user_id.clone();
        if ctx.api.config.shared_db && GUEST_REFUSED.contains(&ty) {
            ctx.system(sid, GUEST_REFUSAL);
            return;
        }
        match ty {
            // ── chat ────────────────────────────────────────────────
            "chat" => {
                let now = ctx.now_ms;
                let last = self.clients.get(&sid).map_or(0.0, |c| c.last_chat_at);
                if now - last < CHAT_MIN_INTERVAL_MS {
                    return;
                }
                let text = collapse_trim(str_field(msg, "text").unwrap_or(""), MAX_CHAT_LEN);
                if text.is_empty() {
                    return;
                }
                if let Some(c) = self.clients.get_mut(&sid) {
                    c.last_chat_at = now;
                }
                let from = self.chat_name_for(sid);
                self.log_chat(&from, &text, now, false);
                self.broadcast(
                    ctx,
                    json!({ "type": "chat", "from": from, "text": text, "id": player, "at": now }),
                );
            }

            // ── the race ────────────────────────────────────────────
            "raceSetup" => {
                if player.is_none() || self.os.race_track().is_none() {
                    return;
                }
                let n = |k: &str| msg.get(k).map(|v| number(Some(v)));
                let patch = RaceSetupPatch {
                    laps: n("laps"),
                    bots: n("bots"),
                    countdown_sec: n("countdownSec"),
                    difficulty: msg.get("difficulty").map(|v| string_of(Some(v))),
                    gadgets: msg.get("gadgets").and_then(Value::as_array).map(|a| {
                        a.iter()
                            .map(|v| {
                                let f = number(Some(v));
                                if f.is_nan() { 0.0 } else { f.floor() }
                            })
                            .collect()
                    }),
                };
                self.os.set_race_setup(&patch);
            }
            "raceStop" => {
                if player.is_none() || self.os.race_info().phase == pa_race::race_state::RacePhase::Idle {
                    return;
                }
                self.os.abandon_race();
                self.broadcast(
                    ctx,
                    json!({ "type": "system", "text": format!("{} called the race off.", me.username) }),
                );
            }
            "raceStart" => {
                if player.is_none() {
                    return;
                }
                if self.os.race_track().is_none() {
                    return ctx.system(sid, "There is no race track in this zone.");
                }
                if self.os.race_info().phase != pa_race::race_state::RacePhase::Idle {
                    return ctx.system(sid, "A race is already under way.");
                }
                self.start_configured_race(ctx, sid, &me.username);
            }

            // ── furniture actions ───────────────────────────────────
            "actionApproach" => {
                let (Some(id), Some(col), Some(row)) = (player, int_field(msg, "col"), int_field(msg, "row")) else {
                    return;
                };
                if !self.os.walk_player_to_action(id, col, row) {
                    ctx.system(sid, "Can't reach that — walk up to it first.");
                }
            }
            "applianceApproach" => {
                let (Some(id), Some(col), Some(row)) = (player, int_field(msg, "col"), int_field(msg, "row")) else {
                    return;
                };
                if !self.os.use_appliance(id, col, row) {
                    ctx.system(sid, "Can't reach that — walk up to it first.");
                }
            }

            // ── meeting calls and rooms ─────────────────────────────
            "meetingRoomLeave" => {
                let Some(id) = player else { return };
                // NaN keys match nothing, exactly as `furniture:NaN,NaN` matched nothing.
                let (Some(col), Some(row)) = (int_field(msg, "col"), int_field(msg, "row")) else {
                    return;
                };
                self.leave_meeting_room(ctx, id, &meeting_room_key("furniture", col, row));
            }
            "meetingRoomCreate" => {
                if user_id.is_empty() {
                    return ctx.send(
                        sid,
                        json!({ "type": "meetingRoomCreated", "error": "sign-in required" }),
                    );
                }
                let (Some(col), Some(row)) = (int_field(msg, "col"), int_field(msg, "row")) else {
                    return;
                };
                if !matches!(self.action_at(col, row), Some(pa_world::layout::Action::MeetingManager)) {
                    return;
                }
                let store = MeetingRoomStore::new(ctx.api.db.clone());
                if store.count_active_by_owner(&user_id) >= MAX_ACTIVE_ROOMS_PER_OWNER {
                    return ctx.send(
                        sid,
                        json!({ "type": "meetingRoomCreated", "error": "too many active rooms — close one first" }),
                    );
                }
                let password = str_field(msg, "password").unwrap_or("");
                let len = password.encode_utf16().count();
                if !password.is_empty() && !(MIN_MEETING_ROOM_PASSWORD_LEN..=MAX_PASSWORD_LEN).contains(&len) {
                    return ctx.send(
                        sid,
                        json!({ "type": "meetingRoomCreated",
                            "error": format!("weak password (must be {MIN_MEETING_ROOM_PASSWORD_LEN}-{MAX_PASSWORD_LEN} characters)") }),
                    );
                }
                let ttl = number(msg.get("ttlDays")).floor();
                let ttl_days = if ttl.is_finite() && ttl != 0.0 { ttl } else { 7.0 }.clamp(1.0, 180.0) as i64;
                match store.create(
                    &user_id,
                    ttl_days * 24 * 60 * 60 * 1000,
                    "",
                    Some(password).filter(|p| !p.is_empty()),
                ) {
                    Ok(room) => ctx.send(
                        sid,
                        json!({ "type": "meetingRoomCreated", "slug": room.slug, "expiresAt": room.expires_at }),
                    ),
                    Err(e) => bevy::log::warn!("[zone {}] meeting room: {e}", self.id),
                }
            }
            "meetingRoomList" => {
                if user_id.is_empty() {
                    return;
                }
                let rooms: Vec<Value> = MeetingRoomStore::new(ctx.api.db.clone())
                    .list_by_owner(&user_id)
                    .into_iter()
                    .map(|r| {
                        let expired = MeetingRoomStore::is_expired(&r);
                        json!({ "slug": r.slug, "label": r.label, "createdAt": r.created_at, "expiresAt": r.expires_at,
                                "hasPassword": r.has_password, "expired": expired })
                    })
                    .collect();
                ctx.send(sid, json!({ "type": "meetingRoomList", "rooms": rooms }));
            }
            "meetingRoomDelete" => {
                let slug = str_field(msg, "slug").unwrap_or("");
                if user_id.is_empty() || slug.is_empty() {
                    return;
                }
                let store = MeetingRoomStore::new(ctx.api.db.clone());
                match store.get(slug) {
                    Some(r) if r.owner_id == user_id => {
                        store.delete(slug);
                        ctx.send(sid, json!({ "type": "meetingRoomDeleted", "slug": slug }));
                    }
                    _ => ctx.send(
                        sid,
                        json!({ "type": "meetingRoomDeleted", "slug": slug, "error": "not found" }),
                    ),
                }
            }
            "meetingRoomToken" => self.meeting_room_token(ctx, sid, msg),

            // ── directory and zones ─────────────────────────────────
            "requestUserList" => {
                if user_id.is_empty() {
                    return;
                }
                let users: Vec<Value> = ctx
                    .api
                    .users
                    .list()
                    .into_iter()
                    .filter(|u| !u.disabled)
                    .map(|u| json!({ "userId": u.user_id, "name": u.display_name(), "isAdmin": u.is_admin }))
                    .collect();
                ctx.send(sid, json!({ "type": "userList", "users": users }));
            }
            "requestZones" => {
                let m = self.zone_list_message(ctx.api);
                ctx.send(sid, m);
            }
            "zoneSetPrivate" => {
                let id = str_field(msg, "id").unwrap_or("").to_owned();
                if id.is_empty() || !self.may(ctx, sid, Capability::ZoneManagePrivacy, Some(&id)) {
                    return;
                }
                if ctx.api.zones.set_private(&id, truthy(msg, "private")) {
                    self.refresh_config(ctx, &id);
                    self.broadcast_zone_list(ctx);
                }
            }
            "zoneSetOwner" => {
                let id = str_field(msg, "id").unwrap_or("").to_owned();
                if id.is_empty() || !self.may(ctx, sid, Capability::ZoneSetOwner, None) {
                    return;
                }
                let target = match msg.get("ownerId") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if s.is_empty() => None,
                    Some(v) => Some(pa_api::auth::normalize_login_id(&string_of(Some(v)))),
                };
                if let Some(t) = &target
                    && (t.is_empty() || ctx.api.users.get(t).is_none())
                {
                    return;
                }
                if ctx.api.zones.set_owner(&id, target.as_deref()) {
                    self.refresh_config(ctx, &id);
                    self.broadcast_zone_list(ctx);
                }
            }
            "zoneMembers" => {
                let id = str_field(msg, "id").unwrap_or("");
                if id.is_empty() || !self.may(ctx, sid, Capability::ZoneManagePrivacy, Some(id)) {
                    return;
                }
                let m = Self::zone_members_message(ctx, id);
                ctx.send(sid, m);
            }
            "zoneAclAdd" | "zoneAclRemove" => {
                let id = str_field(msg, "id").unwrap_or("");
                let target = pa_api::auth::normalize_login_id(str_field(msg, "userId").unwrap_or(""));
                if id.is_empty() || target.is_empty() || !self.may(ctx, sid, Capability::ZoneManagePrivacy, Some(id)) {
                    return;
                }
                if ty == "zoneAclAdd" {
                    if ctx.api.users.get(&target).is_none() {
                        return;
                    }
                    ctx.api.zones.acl_add(id, &target);
                } else {
                    ctx.api.zones.acl_remove(id, &target);
                }
                let m = Self::zone_members_message(ctx, id);
                ctx.send(sid, m);
            }
            "zoneInvite" => {
                let id = str_field(msg, "id").unwrap_or("");
                let target = pa_api::auth::normalize_login_id(str_field(msg, "userId").unwrap_or(""));
                if id.is_empty() || target.is_empty() || !self.may(ctx, sid, Capability::ZoneManagePrivacy, Some(id)) {
                    return;
                }
                if target == user_id {
                    return;
                }
                if ctx.api.presence.zone_of(&target).is_none() {
                    return ctx.send(
                        sid,
                        json!({ "type": "zoneInviteSent", "targetUserId": target, "error": "not online" }),
                    );
                }
                let label = ctx.api.zones.get(id).map(|z| z.label).unwrap_or_else(|| id.to_owned());
                ctx.invites.record(&target, id, ctx.now_ms);
                ctx.api.bus.emit(ControlEvent::ZoneInvite {
                    target_user_id: target.clone(),
                    from_user_id: user_id.clone(),
                    from_name: if me.username.is_empty() {
                        user_id.clone()
                    } else {
                        me.username.clone()
                    },
                    zone_id: id.to_owned(),
                    zone_label: label,
                });
                ctx.send(sid, json!({ "type": "zoneInviteSent", "targetUserId": target }));
            }
            "zoneInviteRespond" => {
                let zone_id = str_field(msg, "zoneId").unwrap_or("");
                if zone_id.is_empty() || user_id.is_empty() || ctx.api.zones.get(zone_id).is_none() {
                    return;
                }
                let accept = truthy(msg, "accept") && ctx.invites.consume(&user_id, zone_id, ctx.now_ms);
                if accept {
                    ctx.api.zones.acl_add(zone_id, &user_id);
                }
                let zone = ctx.api.zones.get(zone_id);
                if let Some(owner) = zone.as_ref().and_then(|z| z.owner_id.clone()) {
                    ctx.api.bus.emit(ControlEvent::ZoneInviteResult {
                        to_user_id: owner,
                        accepted: accept,
                        by_name: if me.username.is_empty() {
                            user_id.clone()
                        } else {
                            me.username.clone()
                        },
                        zone_label: zone.as_ref().map_or_else(|| zone_id.to_owned(), |z| z.label.clone()),
                    });
                }
                if accept {
                    ctx.send(sid, json!({ "type": "zoneInviteAccepted", "zoneId": zone_id }));
                }
            }
            "editZone" => {
                let Some(id) = str_field(msg, "id").map(str::to_owned) else {
                    return;
                };
                if !self.may(ctx, sid, Capability::ZoneEdit, Some(&id)) {
                    return;
                }
                let label = str_field(msg, "label");
                let arrive = msg
                    .get("arrive")
                    .and_then(|a| Some((strict_int(a, "col")?, strict_int(a, "row")?)))
                    .map(|(c, r)| (i64::from(c), i64::from(r)));
                if ctx.api.zones.edit(&id, label, arrive) {
                    self.refresh_config(ctx, &id);
                    self.broadcast_zone_list(ctx);
                }
            }
            "deleteZone" => {
                let Some(id) = str_field(msg, "id").map(str::to_owned) else {
                    return;
                };
                if !self.may(ctx, sid, Capability::ZoneDelete, Some(&id)) {
                    return;
                }
                if ctx.api.zones.delete(&id) {
                    ctx.api.maps.delete(&id);
                    self.broadcast_zone_list(ctx);
                    ctx.api.bus.emit(ControlEvent::ZoneDeleted { zone_id: id });
                }
            }
            "setZonePets" => {
                let Some(id) = str_field(msg, "id").map(str::to_owned) else {
                    return;
                };
                if !self.may(ctx, sid, Capability::ZoneEdit, Some(&id)) {
                    return;
                }
                let pets: Option<Vec<String>> = match msg.get("pets") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(a)) => Some(
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .take(256)
                            .collect(),
                    ),
                    Some(_) => return, // malformed
                };
                if ctx.api.zones.set_pets(&id, pets.as_deref()) {
                    if id == self.id {
                        self.refresh_config(ctx, &id);
                        self.apply_zone_pet_filter();
                    }
                    self.broadcast_zone_list(ctx);
                }
            }

            // ── self-reports ────────────────────────────────────────
            "workStatus" => {
                let Some(id) = player else { return };
                let Some(s) = str_field(msg, "status").filter(|s| WORK_STATUSES.contains(s)) else {
                    return;
                };
                self.work_statuses.insert(id, (s.to_owned(), ctx.now_ms));
            }
            "voiceChannel" => {
                let Some(id) = player else { return };
                let name = pa_api::text::clean_name(str_field(msg, "name").unwrap_or(""), pa_api::text::MAX_NAME_LEN);
                if name.is_empty() {
                    self.voice_channels.remove(&id);
                } else {
                    self.voice_channels.insert(id, name.clone());
                }
                if !user_id.is_empty() {
                    ctx.api.presence.set_voice(&ctx.api.bus, &user_id, &name);
                }
            }

            // ── viewer settings (self only) ─────────────────────────
            "setSoundEnabled" | "setAlwaysShowLabels" | "setCameraFollow" | "setIframeOverlay" => {
                if user_id.is_empty() {
                    return;
                }
                let key = match ty {
                    "setSoundEnabled" => "soundEnabled",
                    "setAlwaysShowLabels" => "alwaysShowLabels",
                    "setCameraFollow" => "cameraFollow",
                    _ => "iframeOverlay",
                };
                ctx.api
                    .app
                    .set_viewer_setting(&user_id, key, json!(truthy(msg, "enabled")));
            }
            "setAlertVolume" => {
                if user_id.is_empty() {
                    return;
                }
                let v = number(msg.get("volume"));
                let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 };
                ctx.api.app.set_viewer_setting(&user_id, "alertVolume", json!(v));
            }

            // ── karts ───────────────────────────────────────────────
            "kartBoard" => {
                if let Some(id) = player {
                    self.os.board_kart(id, None, None);
                }
            }
            "kartApproach" => {
                let Some(id) = player else { return };
                let k = number(msg.get("kartId"));
                if k.fract() != 0.0 || !k.is_finite() || k.abs() > f64::from(i32::MAX) {
                    return;
                }
                self.os.walk_player_to_kart(id, k as i32);
            }
            "kartInput" => {
                if let Some(id) = player {
                    let null = Value::Null;
                    self.os.set_kart_input(
                        id,
                        msg.get("throttle").unwrap_or(&null),
                        msg.get("steer").unwrap_or(&null),
                    );
                }
            }
            "useKartItem" => {
                if let Some(id) = player {
                    self.os.use_kart_item(id);
                }
            }
            "setWarpStyle" => {
                let Some(style) = str_field(msg, "style") else { return };
                if user_id.is_empty() || !ctx.api.app.set_warp_style(&user_id, style) {
                    return;
                }
                if let Some(s) = WarpStyleId::parse(style) {
                    self.os.set_warp_style_pref(&user_id, s);
                }
            }
            "setKartSpec" => {
                let Some(spec) = str_field(msg, "spec") else { return };
                if user_id.is_empty() || !ctx.api.app.set_kart_spec(&user_id, spec) {
                    return;
                }
                self.os.set_kart_pref(&user_id, spec);
            }
            "setHelmet" => {
                let Some(h) = str_field(msg, "helmet") else { return };
                if user_id.is_empty() || !ctx.api.app.set_helmet(&user_id, h) {
                    return;
                }
                self.os.set_helmet_pref(&user_id, h);
            }

            // ── skins and avatars ───────────────────────────────────
            "setCharacter" => {
                let skin = str_field(msg, "skin").unwrap_or("");
                if !skin.is_empty() && !Self::is_known_skin(ctx, skin) {
                    return;
                }
                // Logged-in users only (there is no anonymous mode): the key is the account.
                let key: String = user_id.trim().chars().take(32).collect();
                if key.is_empty() {
                    return;
                }
                if skin.is_empty() {
                    ctx.api.app.clear_char_pref(&key);
                    self.os.clear_skin_pref(&key);
                } else {
                    ctx.api.app.set_char_pref(&key, skin);
                    self.os.set_skin_pref(&key, skin);
                }
            }
            "avatarFromTemplate" => {
                if user_id.is_empty() {
                    return;
                }
                let id = str_field(msg, "templateId").unwrap_or("");
                if !Self::is_known_skin(ctx, id) {
                    return;
                }
                if let Some(src) = ctx.merged.character(id).cloned() {
                    self.set_avatar(ctx, &user_id, avatar_seed_from(&src));
                }
            }
            "avatarToTemplate" => {
                if user_id.is_empty() || !self.may(ctx, sid, Capability::GalleryEdit, None) {
                    return;
                }
                let Some(mut row) = ctx.api.app.asset_row(PLAYER_AVATAR, &user_id) else {
                    return;
                };
                if !row.meta.is_object() {
                    return;
                }
                let mut name = pa_api::text::clean_name(str_field(msg, "name").unwrap_or(""), 16);
                if name.is_empty() {
                    let base = if me.username.is_empty() { &user_id } else { &me.username };
                    name = pa_api::text::clean_name(base, 16);
                }
                if !pa_api::art::guard::valid_sheet_name(&name) {
                    return;
                }
                // A packed row is copied as bytes; a legacy pixel row is refused rather than
                // re-validated here (pa-api has no SpriteData guard).
                if row.png.is_none() {
                    return;
                }
                row.meta["name"] = json!(name);
                let id = Self::next_char_template_id(ctx);
                if ctx.api.app.save_asset("character", &id, &row).is_ok() {
                    ctx.api.bundle.invalidate();
                    ctx.api.bus.emit(ControlEvent::AssetChanged {
                        asset_type: "character".into(),
                    });
                }
            }
            "deleteAsset" => {
                if !self.may(ctx, sid, Capability::GalleryEdit, None) {
                    return;
                }
                let Some(t) = str_field(msg, "assetType").filter(|t| pa_api::art::bundle::ASSET_TYPES.contains(t))
                else {
                    return;
                };
                let Some(name) = str_field(msg, "name") else { return };
                if ctx.api.app.delete_asset(t, name) {
                    ctx.api.bundle.invalidate();
                    ctx.api.bus.emit(ControlEvent::AssetChanged { asset_type: t.into() });
                }
            }

            // ── account ─────────────────────────────────────────────
            "setPassword" => {
                let pw = string_of(msg.get("password"));
                if user_id.is_empty() || !is_valid_password(&pw) {
                    return;
                }
                ctx.api.users.set_password(&user_id, &pw);
                ctx.api.app.delete_sessions_for_user(&user_id);
                ctx.api.bus.emit(ControlEvent::Kick {
                    user_id: user_id.clone(),
                });
            }
            "setUsername" => {
                if user_id.is_empty() {
                    return;
                }
                ctx.api.users.set_username(&user_id, &string_of(msg.get("username")));
                if let (Some(u), Some(id)) = (ctx.api.users.get(&user_id), player) {
                    let name = u.display_name().to_owned();
                    self.os.set_character_name(id, &name);
                    if let Some(c) = self.clients.get_mut(&sid) {
                        c.auth.username = name;
                    }
                }
            }
            "regenerateAgentToken" => {
                if user_id.is_empty() {
                    return;
                }
                let token = ctx.api.users.regenerate_agent_token(&user_id);
                ctx.send(sid, json!({ "type": "agentToken", "token": token }));
            }

            // ── movement ────────────────────────────────────────────
            "playerMove" | "playerWarp" | "playerSitAt" => {
                let (Some(id), Some(col), Some(row)) = (player, int_field(msg, "col"), int_field(msg, "row")) else {
                    return;
                };
                match ty {
                    "playerMove" => {
                        self.os.walk_player(id, col, row);
                    }
                    "playerWarp" => {
                        self.os.warp_player(id, col, row);
                    }
                    _ => {
                        self.os.sit_player_at(id, col, row);
                    }
                }
            }
            "playerDir" => {
                let Some(id) = player else { return };
                let dir = strict_int(msg, "dir")
                    .filter(|d| (0..=3).contains(d))
                    .map(|d| Direction::from_u8(d as u8));
                self.os.set_player_dir(id, dir);
            }
            "playerSit" => {
                if let Some(id) = player {
                    self.os.set_player_sit(id, truthy(msg, "sit"));
                }
            }
            "command" => {
                let name = str_field(msg, "name").unwrap_or("");
                let Some(spec) = pa_world::commands::find_command(name) else {
                    return ctx.system(sid, "Unknown command. Try /help.");
                };
                if !pa_world::commands::may_run_command(spec, me.is_admin) {
                    return ctx.system(sid, format!("/{} is for admins only.", spec.name));
                }
                self.run_command(ctx, sid, spec, str_field(msg, "args").unwrap_or(""));
            }
            "portalGo" => {
                let Some(target) = str_field(msg, "zone").and_then(|z| ctx.api.zones.get(z)) else {
                    return;
                };
                if target.id == self.id || player.is_none() {
                    return;
                }
                // The world checks the target's gate, then moves the session with the arrival flag.
                ctx.requests.push(Request::Travel {
                    sid,
                    zone: target.id,
                    arrive: true,
                    password: None,
                });
            }
            "setPlayerName" => {
                // The avatar's name is always the account's display name.
                let name = if me.username.is_empty() {
                    user_id.clone()
                } else {
                    me.username.clone()
                };
                if let Some(id) = player {
                    self.os.set_character_name(id, &name);
                }
            }

            // ── the arcade ──────────────────────────────────────────
            "arcadeSaveGet" | "arcadeSavePut" | "arcadeSaveReset" => self.arcade_save(ctx, sid, ty, msg),
            "arcadeLobbyJoin" | "arcadeLobbyLeave" | "arcadeLobbyMode" | "arcadeLobbyStart" => {
                self.arcade_lobby(ctx, sid, ty, msg)
            }
            _ => {}
        }
    }

    /// Re-read a zone's row after an edit, if it is this one.
    fn refresh_config(&mut self, ctx: &Ctx, id: &str) {
        if id == self.id
            && let Some(z) = ctx.api.zones.get(id)
        {
            self.config = z;
        }
    }

    /// `meetingRoomToken`: only for a member of that call (server-authoritative gate).
    fn meeting_room_token(&mut self, ctx: &mut Ctx, sid: Sid, msg: &Value) {
        let Some(id) = self.player_of(sid) else { return };
        let (Some(col), Some(row)) = (int_field(msg, "col"), int_field(msg, "row")) else {
            return;
        };
        let source = if str_field(msg, "source") == Some("tile") {
            "tile"
        } else {
            "furniture"
        };
        let key = if source == "tile" {
            self.tile_meeting_room(col, row).map(|r| r.0).unwrap_or_default()
        } else {
            meeting_room_key(source, col, row)
        };
        if !self.meeting_rooms.get(&key).is_some_and(|s| s.contains(&id)) {
            return; // not a member → no token
        }
        let Some(cfg) = ctx.api.config.livekit.clone() else {
            return ctx.send(
                sid,
                json!({ "type": "meetingRoomToken", "source": source, "col": col, "row": row, "error": "not-configured" }),
            );
        };
        let suffix = if source == "furniture" {
            let name = self
                .os
                .get_layout()
                .furniture
                .iter()
                .find(|f| f.col == col && f.row == row)
                .and_then(|f| f.name.clone());
            format!("{}-{}", self.id, conference_key(name.as_deref(), col, row))
        } else {
            let tail = key
                .strip_prefix("tile:n:")
                .map(|r| format!("n:{r}"))
                .unwrap_or_else(|| format!("{col},{row}"));
            format!("{}-meet:{tail}", self.id)
        };
        let ns = cfg.prefix.clone().unwrap_or_else(|| ctx.voice_ns.to_owned());
        let room = pa_api::meeting::voice_room_name(&ns, &suffix);
        let name = self
            .os
            .get_character(id)
            .and_then(|c| c.folder_name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("Guest-{id}"));
        let user = self.auth(sid).map(|a| a.user_id.clone()).unwrap_or_default();
        let Some(token) =
            ctx.api
                .meetings
                .member_token(Some(&cfg), &self.call_id(&key), &user, &format!("p{id}"), &name, &room)
        else {
            return;
        };
        ctx.send(
            sid,
            json!({ "type": "meetingRoomToken", "source": source, "col": col, "row": row, "url": cfg.url,
                    "token": token, "room": room, "video": self.video_for_meeting_room_key(&key) }),
        );
    }

    /// `arcadeSaveRoom.ts`: per-account save games, by catalog game id. Over this JSON wire the
    /// bytes travel as base64 (`data`), where Colyseus carried a `Uint8Array`.
    fn arcade_save(&mut self, ctx: &mut Ctx, sid: Sid, ty: &str, msg: &Value) {
        use base64::Engine;
        let user = self.auth(sid).map(|a| a.user_id.clone()).unwrap_or_default();
        let Some(game) = str_field(msg, "game").filter(|g| !g.is_empty()) else {
            return;
        };
        let games = pa_api::arcade::api::catalog(ctx.api);
        if !games.iter().any(|g| g.id == game) {
            return;
        }
        let b64 = base64::engine::general_purpose::STANDARD;
        match ty {
            "arcadeSaveGet" => {
                let data = pa_api::arcade::save_get(&ctx.api.db, &user, game).map(|b| b64.encode(b));
                ctx.send(sid, json!({ "type": "arcadeSaveData", "game": game, "data": data }));
            }
            "arcadeSavePut" => {
                let bytes = match msg.get("data") {
                    Some(Value::String(s)) => b64.decode(s).ok(),
                    Some(Value::Array(a)) => a
                        .iter()
                        .map(|v| v.as_u64().filter(|n| *n < 256).map(|n| n as u8))
                        .collect(),
                    _ => None,
                };
                if let Some(b) = bytes.filter(|b| b.len() <= pa_api::arcade::ARCADE_SAVE_MAX_BYTES) {
                    pa_api::arcade::save_set(&ctx.api.db, &user, game, &b);
                }
            }
            _ => pa_api::arcade::save_remove(&ctx.api.db, &user, game),
        }
    }

    /// `arcadeLobby.ts`: multiplayer matches per cabinet, per zone (as the room-local map was).
    fn arcade_lobby(&mut self, ctx: &mut Ctx, sid: Sid, ty: &str, msg: &Value) {
        let session = sid.to_string();
        let cabinet = str_field(msg, "cabinet").unwrap_or("");
        let outbox = match ty {
            "arcadeLobbyJoin" => {
                let games = pa_api::arcade::api::catalog(ctx.api);
                let game = str_field(msg, "game").and_then(|g| games.iter().find(|x| x.id == g));
                let name = self
                    .auth(sid)
                    .map(|a| {
                        if a.username.is_empty() {
                            a.user_id.clone()
                        } else {
                            a.username.clone()
                        }
                    })
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "Player".into());
                self.arcade.join(&session, &name, game, cabinet)
            }
            "arcadeLobbyLeave" => self.arcade.leave_cabinet(&session, cabinet),
            "arcadeLobbyMode" => self
                .arcade
                .set_mode(&session, cabinet, str_field(msg, "mode").unwrap_or("")),
            _ => self
                .arcade
                .start(&session, cabinet, pa_api::arcade::ice_servers_from_env()),
        };
        for (to, m) in outbox {
            if let Ok(s) = to.parse::<Sid>()
                && self.clients.contains_key(&s)
            {
                ctx.send(s, m);
            }
        }
    }
}
