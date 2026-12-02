//! Room-message dispatch (SCENE-03..05, 08, 13..17; WIRE-11, 22, 26, 48).
//!
//! Every `'m'` message first wakes the loop (the host does that on every call). What the scene
//! keeps state for it handles; what belongs to another crate it hands over unchanged as
//! [`SceneIntent::Deliver`]. The ASSET messages (`characterSpritesLoaded`, `petSpritesLoaded`,
//! `furnitureAssetsLoaded`, `layoutLoaded`, `playerAvatar`, `playerAvatarGone`,
//! `providerCapabilities`) are applied here only for what the scene itself reads (templates for
//! hit boxes and playback length, the catalog and the layout for clicks and furniture, the
//! bundled-skin set); the host also gives them to pa-assets, which owns the art, and nothing is
//! delivered twice.

use crate::Scene;
use crate::intent::{ChatEvent, DialogRequest, SceneIntent};
use crate::view::{BubbleAnchor, PortalPicker};
use pa_shared::commands::{CLIENT_ONLY, ClientOutcome, Submit, client_command, submit};
use pa_shared::consts::{PROTOCOL_VERSION, check_protocol, version_flag};
use pa_shared::layout::{Catalog, accept_layout};
use pa_shared::names::is_zone_id;
use pa_shared::race::is_helmet_id;
use pa_shared::templates::TemplateData;
use pa_shared::warp::is_warp_style_id;
use pa_wire::{ClientMsg, ServerMsg, ViewerIdentity, ViewerSettings};
use serde_json::Value;

impl Scene {
    /// Dispatches a room message (`room.onMessage('m')` and the three bare arcade types).
    pub fn on_message(&mut self, msg: ServerMsg) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        match msg {
            ServerMsg::ZoneList { zones, current } => {
                // The registry is replaced only by a NON-EMPTY list.
                if !zones.is_empty() {
                    self.view.zones = zones;
                }
                // The server may have resolved an unknown id to another zone: remember where we
                // really are.
                if is_zone_id(&current) {
                    self.view.zone = current.clone();
                    out.push(SceneIntent::RememberZone(current));
                }
            }
            ServerMsg::ChatHistory(lines) => out.push(SceneIntent::Chat(ChatEvent::History(lines))),
            ServerMsg::System(text) => out.push(SceneIntent::Chat(ChatEvent::System(text))),
            ServerMsg::Chat(line) => {
                let from = if line.from.is_empty() {
                    "?".to_owned()
                } else {
                    line.from
                };
                out.extend(self.on_chat_line(from, line.text, line.id, line.at));
            }
            ServerMsg::FurnitureSay { at, text, from } => {
                out.extend(self.on_furniture_say(at.col, at.row, &text, &from));
            }
            ServerMsg::MeetingRoomMembers(m) => {
                if m.get("source").and_then(Value::as_str) == Some("tile") {
                    out.extend(self.on_meeting_area_members(&m));
                } else {
                    out.extend(self.on_conference_members(&m));
                }
            }
            ServerMsg::MeetingRoomToken(m) => {
                if m.get("source").and_then(Value::as_str) == Some("tile") {
                    out.extend(self.on_meeting_area_token(&m));
                } else {
                    out.extend(self.on_conference_token(&m));
                }
            }
            ServerMsg::MeetingRoomCreated(v) => {
                out.push(SceneIntent::Open(DialogRequest::MeetingRoomCreated(v)));
            }
            ServerMsg::MeetingRoomList(v) => {
                // Only while a kiosk is remembered; the kiosk is cleared on receipt. A second
                // list, or one nobody asked for, is stale and dropped.
                if let Some(kiosk) = self.pending_meeting_kiosk.take() {
                    out.push(SceneIntent::Open(DialogRequest::MeetingRooms {
                        kiosk,
                        payload: v,
                    }));
                }
            }
            ServerMsg::ViewerIdentity(id) => out.extend(self.on_identity(id)),
            ServerMsg::SettingsLoaded(s) => out.extend(self.apply_settings(&s)),
            ServerMsg::AgentToken(t) => {
                self.view.agent_token = t;
                out.push(SceneIntent::IdentityApplied);
            }
            ServerMsg::PortalOptions(zones) => self.show_portal_picker(zones),
            ServerMsg::ZoneTransition(zone) => out.extend(self.go_to_zone(&zone)),
            ServerMsg::ActionReady { kind, at, url } => {
                out.extend(self.on_action_ready(&kind, at.col, at.row, url))
            }
            ServerMsg::TvScreenReady { ticket, showing } => {
                out.push(SceneIntent::Open(DialogRequest::Tv { ticket, showing }));
            }
            ServerMsg::PetScores(v) => out.push(SceneIntent::Open(DialogRequest::PetScores(v))),
            ServerMsg::RaceRecords(v) => self.pending_records = Some(v),
            ServerMsg::RaceSeason(v) => {
                out.push(SceneIntent::Open(DialogRequest::RaceBoard {
                    season: v,
                    records: self.pending_records.take(),
                }));
            }
            ServerMsg::ZoneInvitePrompt(m) => {
                let id = m.get("zoneId").and_then(Value::as_str).unwrap_or("");
                if is_zone_id(id) {
                    let s = |k: &str| m.get(k).and_then(Value::as_str);
                    out.push(SceneIntent::Open(DialogRequest::InvitePrompt {
                        zone_id: id.to_owned(),
                        zone_label: s("zoneLabel").unwrap_or(id).to_owned(),
                        from_name: s("fromName").unwrap_or("Someone").to_owned(),
                    }));
                }
            }
            ServerMsg::ZoneInviteAccepted(zone) => out.extend(self.go_to_zone(&zone)),
            ServerMsg::ZoneInviteResult(m) => {
                let s = |k: &str| m.get(k).and_then(Value::as_str);
                let by = s("byName").unwrap_or("They");
                let label = s("zoneLabel").unwrap_or("your zone");
                let accepted = m.get("accepted").is_some_and(pa_shared::js::truthy);
                let line = if accepted {
                    format!("{by} joined \u{201c}{label}\u{201d}.")
                } else {
                    format!("{by} declined your invite to \u{201c}{label}\u{201d}.")
                };
                out.push(SceneIntent::Chat(ChatEvent::System(line)));
            }
            // The asset messages: applied for the scene's own reads, never delivered on.
            ServerMsg::CharacterSpritesLoaded(v) => self.on_character_sprites(&v),
            ServerMsg::PetSpritesLoaded(v) => self.on_pet_sprites(&v),
            ServerMsg::PlayerAvatar(v) => self.on_player_avatar(&v),
            ServerMsg::PlayerAvatarGone(id) => {
                self.avatars.retain(|(i, _)| *i != id);
                self.view.templates.remove_character_template(&id);
            }
            ServerMsg::FurnitureAssetsLoaded(v) => out.extend(self.on_catalog(&v)),
            ServerMsg::LayoutLoaded(v) => out.extend(self.on_layout(&v)),
            ServerMsg::ProviderCapabilities { .. } => {}
            // Owned by the chrome crates: handed over unchanged.
            m @ (ServerMsg::ZoneMembers(_)
            | ServerMsg::UserList(_)
            | ServerMsg::OnlineUsers(_)
            | ServerMsg::ZoneInviteSent(_)
            | ServerMsg::MeetingRoomDeleted(_)
            | ServerMsg::ArcadeSaveData { .. }
            | ServerMsg::ArcadeLobby(_)
            | ServerMsg::ArcadeLaunch(_)) => out.push(SceneIntent::Deliver(m)),
            ServerMsg::Unknown { .. } => {}
        }
        out
    }

    /// `playerSpawned {playerId}`: a handler for a message this server no longer sends (WIRE-41)
    /// and that [`ServerMsg`] therefore does not carry; a host that decodes it by hand calls this.
    /// Adopts (or clears) the avatar id at runtime and re-asserts an anonymous viewer's name.
    pub fn on_player_spawned(&mut self, player_id: Option<i32>) -> Vec<SceneIntent> {
        self.view.my_player_id = player_id;
        for c in self.view.characters.values_mut() {
            c.is_self = Some(c.id) == player_id;
        }
        let mut out = Vec::new();
        if player_id.is_some() && self.my_user_id.is_empty() && !self.viewer_username.is_empty() {
            out.push(SceneIntent::Send(ClientMsg::SetPlayerName(
                self.viewer_username.clone(),
            )));
        }
        out
    }

    /// `viewerIdentity` (SCENE-04, WIRE-22): adoption of who we are, and the version gate. May
    /// arrive more than once (reconnect); every step is idempotent. `role` is read by the chrome
    /// from the message itself; the privileges are fixed for the session (WIRE-48).
    fn on_identity(&mut self, id: ViewerIdentity) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        self.my_user_id = id.user_id.clone();
        self.identity_resolved = true;
        self.is_admin = id.is_admin;
        self.zone_admin = id.zone_admin;
        self.view.agent_token = id.agent_token.clone();
        // Logged-in users: the display name is server-owned. Anonymous (open dev) viewers keep a
        // locally chosen name if any.
        if !self.my_user_id.is_empty() || self.name_override.is_none() {
            self.viewer_username = id.username.clone();
        }
        if id.player_id != 0 {
            self.view.my_player_id = Some(id.player_id);
            for c in self.view.characters.values_mut() {
                c.is_self = c.id == id.player_id;
            }
        }
        if !id.version.is_empty() {
            self.view.status = format!("connected \u{b7} {}", id.version);
            out.push(SceneIntent::Status(self.view.status.clone()));
        }
        // Wire compatibility before anything is drawn from synced state: an older build decodes a
        // shifted schema into nonsense without erroring. Silent when the numbers agree, and for a
        // server that sent no number.
        if let Some(flag) = version_flag(
            id.protocol_known.then_some(id.protocol),
            PROTOCOL_VERSION,
            Some(id.version.as_str()),
        ) {
            out.push(SceneIntent::ProtocolMismatch {
                check: check_protocol(id.protocol),
                flag,
            });
        }
        if let Some(s) = &id.player_skin {
            self.view.my_avatar_id = Some(s.clone());
        }
        // Anonymous viewers carry their chosen name to the avatar.
        if self.my_user_id.is_empty() && !self.viewer_username.is_empty() {
            out.push(SceneIntent::Send(ClientMsg::SetPlayerName(
                self.viewer_username.clone(),
            )));
        }
        // Adopt the server-pinned skin only if the viewer has not picked one here.
        if self.view.my_skin.is_none()
            && let Some(s) = &id.character_skin
        {
            self.view.my_skin = Some(s.clone());
        }
        self.view.identity = Some(id);
        out.push(SceneIntent::IdentityApplied);
        out
    }

    /// `applySettings`: the sound gate, the volume, name labels, camera follow, the iframe mode,
    /// and the three values that arrive on the same message although they are not viewer settings
    /// (warp style, helmet, kart spec), each only when it is one this build knows.
    fn apply_settings(&mut self, s: &ViewerSettings) -> Vec<SceneIntent> {
        let cur = &mut self.view.settings;
        cur.sound_enabled = s.sound_enabled;
        cur.alert_volume = s.alert_volume;
        cur.always_show_labels = s.always_show_labels;
        if is_warp_style_id(&s.warp_style) {
            cur.warp_style = s.warp_style.clone();
        }
        if is_helmet_id(&s.helmet) {
            cur.helmet = s.helmet.clone();
        }
        if !s.kart_spec.is_empty() {
            cur.kart_spec = s.kart_spec.clone();
            self.view.my_kart_spec = s.kart_spec.clone();
        }
        cur.camera_follow = s.camera_follow;
        cur.iframe_overlay = s.iframe_overlay;
        self.view.sound_on = s.sound_enabled;
        // A settings message with sound off does NOT silence the race itself: the engine stops on
        // the next frame that runs the race sound driver, which sees `sound_on == false`.
        vec![SceneIntent::SettingsApplied]
    }

    /// `actionReady` (SCENE-29): arrival at a clicked kiosk. Unknown kinds are ignored.
    fn on_action_ready(
        &mut self,
        kind: &str,
        col: i32,
        row: i32,
        url: Option<String>,
    ) -> Vec<SceneIntent> {
        match kind {
            // Refused while the arcade is already open.
            "arcade" if !self.focus.arcade_open => {
                vec![SceneIntent::Open(DialogRequest::Arcade { col, row })]
            }
            "timeClock" => vec![SceneIntent::Open(DialogRequest::TimeClock)],
            "meetingManager" => {
                self.pending_meeting_kiosk = Some((col, row));
                vec![SceneIntent::Send(ClientMsg::MeetingRoomList)]
            }
            "iframe" => match url {
                Some(url) => vec![SceneIntent::Open(DialogRequest::Iframe {
                    url,
                    overlay: self.view.settings.iframe_overlay,
                })],
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// `showPortalPicker`: replaces any open picker; remembers the avatar's synced tile so the
    /// frame update can close it when the avatar walks off.
    fn show_portal_picker(&mut self, zones: Vec<(String, String)>) {
        if zones.is_empty() {
            return;
        }
        let tile = self
            .view
            .my_player_id
            .and_then(|id| self.view.characters.get(id))
            .map(|me| {
                (
                    (me.tx() / 16.0).floor() as i32,
                    (me.ty() / 16.0).floor() as i32,
                )
            });
        self.view.portal_picker = Some(PortalPicker { zones, tile });
    }

    // ------------------------------------------------------------------------- asset side effects

    /// `characterSpritesLoaded`: the bundled-skin set and the skin metadata (SCENE-16).
    fn on_character_sprites(&mut self, v: &Value) {
        if let Some(ids) = v.get("bundledIds").and_then(Value::as_array) {
            self.view.bundled_skin_ids = ids
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
        let list: Vec<(String, TemplateData)> = v
            .get("characters")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|c| {
                        let id = c.get("id")?.as_str()?.to_owned();
                        let data = c
                            .get("data")
                            .map_or_else(TemplateData::default, TemplateData::from_wire);
                        Some((id, data))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.view.templates.set_character_templates(list);
        // Re-apply the zone's avatars on top of the refreshed gallery.
        for (id, data) in &self.avatars {
            self.view
                .templates
                .upsert_character_template(id, data.clone());
        }
        self.view.loaded.skins = true;
    }

    fn on_pet_sprites(&mut self, v: &Value) {
        let kind = |k: &str| -> Vec<TemplateData> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().map(TemplateData::from_wire).collect())
                .unwrap_or_default()
        };
        self.view
            .templates
            .set_pet_templates(kind("dogs"), kind("cats"), kind("birds"));
    }

    /// `playerAvatar`: with a `url` the message IS the entry; without one the entry is `data`.
    fn on_player_avatar(&mut self, v: &Value) {
        let Some(id) = v.get("id").and_then(Value::as_str) else {
            return;
        };
        let has_url = v.get("url").is_some_and(pa_shared::js::truthy);
        let data = if has_url {
            TemplateData::from_wire(v)
        } else {
            v.get("data")
                .map_or_else(TemplateData::default, TemplateData::from_wire)
        };
        match self.avatars.iter_mut().find(|(i, _)| i == id) {
            Some(slot) => slot.1 = data.clone(),
            None => self.avatars.push((id.to_owned(), data.clone())),
        }
        self.view.templates.upsert_character_template(id, data);
    }

    /// `furnitureAssetsLoaded`: the catalog; marks the furniture dirty (covers the
    /// schema-before-catalog race and any later catalog rebuild). A catalog with no usable row
    /// keeps the old one. Rebuilds statics when not loading and the map has decals.
    fn on_catalog(&mut self, v: &Value) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        match Catalog::from_message(v) {
            Ok(c) => {
                self.view.catalog = Some(c);
                self.view.loaded.catalog = true;
            }
            Err(_) => return out,
        }
        self.furniture_dirty = true;
        let decals = self
            .view
            .layout
            .as_ref()
            .and_then(|l| l.decals.as_ref())
            .is_some_and(|d| !d.is_empty());
        if !self.loading && decals {
            out.push(SceneIntent::RebuildStatics);
        }
        out
    }

    /// `layoutLoaded` (`onLayout`): version 3 or ignored. The placements live in the map, so this
    /// message IS the furniture update; the camera frames the map on the first layout only.
    fn on_layout(&mut self, v: &Value) -> Vec<SceneIntent> {
        let Some(layout) = v.get("layout").and_then(accept_layout) else {
            return Vec::new();
        };
        let (w, h) = (f64::from(layout.cols) * 16.0, f64::from(layout.rows) * 16.0);
        self.view.layout = Some(layout);
        self.view.layout_generation += 1;
        self.view.loaded.layout = true;
        self.furniture_dirty = true;
        let driving = self.my_kart_index().is_some();
        self.view.camera.on_layout(w, h, driving);
        self.view.camera.pre_render();
        // After the loading phase a pushed map may name a tileset nobody fetched yet; the host
        // fetches what is missing and rebuilds the statics.
        if self.loading {
            Vec::new()
        } else {
            vec![SceneIntent::LayoutChanged]
        }
    }

    // ------------------------------------------------------------------- client-side commands

    /// A submitted chat line, routed (scene.md 3.28, WIRE-43): plain text is a `chat`, the three
    /// client-only commands never reach the server, everything else is checked against the
    /// registry. The chat panel offers every typed line here first.
    pub fn submit_chat(&mut self, text: &str) -> Vec<SceneIntent> {
        match submit(text, self.is_admin) {
            Submit::Chat(t) => vec![SceneIntent::Send(ClientMsg::Chat { text: t })],
            Submit::System(s) => vec![SceneIntent::Chat(ChatEvent::System(s))],
            Submit::Send { name, args } => {
                vec![SceneIntent::Send(ClientMsg::Command { name, args })]
            }
            Submit::Client { name, args } => self.client_command(&name, &args),
        }
    }

    /// `/admin-site`, `/reload`, `/matrix [@user:server]`: handled here, never sent.
    pub fn client_command(&mut self, name: &str, args: &str) -> Vec<SceneIntent> {
        debug_assert!(CLIENT_ONLY.contains(&name));
        match client_command(name, args, self.is_admin, self.identity_resolved) {
            ClientOutcome::System(s) => vec![SceneIntent::Chat(ChatEvent::System(s))],
            ClientOutcome::OpenAdmin => vec![SceneIntent::OpenAdmin],
            ClientOutcome::Reload => vec![
                SceneIntent::Chat(ChatEvent::System("Reloading\u{2026}".to_owned())),
                SceneIntent::Reload,
            ],
            ClientOutcome::OpenMatrix { dm } => vec![SceneIntent::OpenMatrix { dm }],
        }
    }

    /// A bubble over a character or furniture, for the chat panel's own history replay of live
    /// lines (not used by the dispatch table).
    pub fn show_chat_bubble(&mut self, pawn: i32, text: &str) {
        self.show_bubble(BubbleAnchor::Pawn(pawn), text);
    }
}
