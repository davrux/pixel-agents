//! What the panel's intents become on the homeserver (matrix.md 3.3): members, invite, leave,
//! accept and decline, create a chat or a group, join, the user directory, the profile picture and
//! the facts of the info view. Every function returns display-ready text for its surface
//! (MATRIX-101, `Surface`), so pa-app only forwards the result to the panel.

use std::collections::BTreeMap;

use pa_matrix_model::attach::sniff_image_type;
use pa_matrix_session::MatrixClient;
use pa_matrix_session::error::{ApiError, Surface, text_for};
use pa_matrix_session::sdk::ruma::api::client::media::create_content;
use pa_matrix_session::sdk::ruma::api::client::room::{Visibility, create_room};
use pa_matrix_session::sdk::ruma::events::room::history_visibility::HistoryVisibility;
use pa_matrix_session::sdk::ruma::events::{
    AnyGlobalAccountDataEventContent, GlobalAccountDataEventType,
};
use pa_matrix_session::sdk::ruma::serde::Raw;
use pa_matrix_session::sdk::ruma::{
    OwnedRoomId, OwnedServerName, OwnedUserId, RoomId, RoomOrAliasId, UserId,
};
use pa_matrix_session::sdk::{Client, Room, RoomMemberships};
use serde_json::{Value, json};

use crate::join::{is_mxid, parse_join};
use crate::members::{History, MemberVm, sort_members};
use crate::texts;

/// The most a profile picture may weigh (MATRIX-78).
pub const MAX_AVATAR_BYTES: usize = 16 * 1024 * 1024;
/// How many people the directory returns (MATRIX-87).
pub const DIRECTORY_LIMIT: u64 = 20;

/// A person of the user directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryHit {
    /// MXID.
    pub user_id: String,
    /// Name, falling back to the id.
    pub display_name: String,
    /// Picture.
    pub avatar_mxc: Option<String>,
}

/// Room state the info view reads besides the room row (`MxRoomInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomMeta {
    /// The topic, `None` when absent or empty.
    pub topic: Option<String>,
    /// History visibility as set, `None` when the room never set it (matrix default `shared`).
    pub history: Option<History>,
}

/// The operations, over one client.
#[derive(Clone)]
pub struct Ops {
    client: MatrixClient,
}

fn err(c: &MatrixClient, surface: Surface, e: &pa_matrix_session::sdk::Error) -> String {
    text_for(surface, &ApiError::from_sdk(e), &c.host())
}

fn local(c: &MatrixClient, surface: Surface, text: &str) -> String {
    text_for(surface, &ApiError::local(text), &c.host())
}

fn room_id(c: &MatrixClient, s: Surface, id: &str) -> Result<OwnedRoomId, String> {
    RoomId::parse(id).map_err(|_| local(c, s, "That room id is not valid."))
}

fn history_of(v: &HistoryVisibility) -> History {
    match v {
        HistoryVisibility::WorldReadable => History::WorldReadable,
        HistoryVisibility::Invited => History::Invited,
        HistoryVisibility::Joined => History::Joined,
        _ => History::Shared,
    }
}

impl Ops {
    /// Over this client.
    pub fn new(client: MatrixClient) -> Ops {
        Ops { client }
    }

    fn sdk(&self) -> &Client {
        self.client.sdk()
    }

    fn room(&self, s: Surface, id: &str) -> Result<Room, String> {
        let rid = room_id(&self.client, s, id)?;
        self.sdk()
            .get_room(&rid)
            .ok_or_else(|| local(&self.client, s, "That chat isn't loaded on this device."))
    }

    /// MATRIX-84: the whole member list, joined and invited, sorted.
    pub async fn members(&self, room: &str) -> Result<Vec<MemberVm>, String> {
        let r = self.room(Surface::MembersLoad, room)?;
        r.sync_members()
            .await
            .map_err(|e| err(&self.client, Surface::MembersLoad, &e))?;
        let list = r
            .members(RoomMemberships::JOIN | RoomMemberships::INVITE)
            .await
            .map_err(|e| err(&self.client, Surface::MembersLoad, &e))?;
        let mut out: Vec<MemberVm> = list
            .iter()
            .map(|m| MemberVm {
                user_id: m.user_id().to_string(),
                display_name: m
                    .display_name()
                    .map_or_else(|| m.user_id().to_string(), str::to_owned),
                avatar_mxc: m.avatar_url().map(ToString::to_string),
                invited: matches!(
                    m.membership(),
                    pa_matrix_session::sdk::ruma::events::room::member::MembershipState::Invite
                ),
            })
            .collect();
        sort_members(&mut out);
        Ok(out)
    }

    /// MATRIX-104: marks every unread joined room read; returns how many rooms stayed unread.
    pub async fn mark_all_read(&self, hub: &pa_matrix_model::CountsHub) -> u32 {
        pa_matrix_model::mark_all::mark_all_read(&self.client, hub)
            .await
            .failed
    }

    /// MATRIX-84: invite.
    pub async fn invite(&self, room: &str, user: &str) -> Result<(), String> {
        let s = Surface::InviteSend;
        let r = self.room(s, room)?;
        let uid = UserId::parse(user).map_err(|_| texts::BAD_MXID.to_owned())?;
        r.invite_user_by_id(&uid)
            .await
            .map_err(|e| err(&self.client, s, &e))
    }

    /// MATRIX-84 / MATRIX-40: leave (and decline).
    pub async fn leave(&self, room: &str, surface: Surface) -> Result<(), String> {
        let r = self.room(surface, room)?;
        r.leave().await.map_err(|e| err(&self.client, surface, &e))
    }

    /// MATRIX-40: accept an invitation; a direct one is recorded in `m.direct` (best effort).
    pub async fn accept_invite(
        &self,
        room: &str,
        inviter: &str,
        is_direct: bool,
    ) -> Result<(), String> {
        let s = Surface::InviteAnswer;
        let rid = room_id(&self.client, s, room)?;
        self.sdk()
            .join_room_by_id(&rid)
            .await
            .map_err(|e| err(&self.client, s, &e))?;
        if is_direct && !inviter.is_empty() {
            let _ = self.record_direct(inviter, room).await;
        }
        Ok(())
    }

    /// Appends `room` to `user`'s list in `m.direct` and writes the whole map back.
    pub async fn record_direct(&self, user: &str, room: &str) -> Result<(), String> {
        let existing = self
            .sdk()
            .state_store()
            .get_account_data_event(GlobalAccountDataEventType::Direct)
            .await
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Value>(raw.json().get()).ok())
            .and_then(|v| v.get("content").cloned())
            .and_then(|c| match c {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        let mut map: BTreeMap<String, Vec<String>> = existing
            .into_iter()
            .map(|(k, v)| {
                let ids = v
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|i| i.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                (k, ids)
            })
            .collect();
        let list = map.entry(user.to_owned()).or_default();
        if !list.iter().any(|r| r == room) {
            list.push(room.to_owned());
        }
        let raw: Raw<AnyGlobalAccountDataEventContent> =
            Raw::from_json_string(json!(map).to_string()).map_err(|e| e.to_string())?;
        self.sdk()
            .account()
            .set_account_data_raw(GlobalAccountDataEventType::Direct, raw)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// MATRIX-87: reuse the first listed `m.direct` room the client knows, else create one.
    pub async fn start_chat(&self, user: &str) -> Result<String, String> {
        let s = Surface::CreateDm;
        let uid = UserId::parse(user).map_err(|_| texts::BAD_MXID.to_owned())?;
        if let Some(existing) = self.existing_direct(user).await {
            return Ok(existing);
        }
        let mut req = create_room::v3::Request::new();
        req.is_direct = true;
        req.preset = Some(create_room::v3::RoomPreset::TrustedPrivateChat);
        req.invite = vec![uid];
        let room = self
            .sdk()
            .create_room(req)
            .await
            .map_err(|e| err(&self.client, s, &e))?;
        let id = room.room_id().to_string();
        let _ = self.record_direct(user, &id).await;
        Ok(id)
    }

    async fn existing_direct(&self, user: &str) -> Option<String> {
        let raw = self
            .sdk()
            .state_store()
            .get_account_data_event(GlobalAccountDataEventType::Direct)
            .await
            .ok()
            .flatten()?;
        let v: Value = serde_json::from_str(raw.json().get()).ok()?;
        let list = v.pointer("/content")?.get(user)?.as_array()?.clone();
        list.iter()
            .filter_map(Value::as_str)
            .find(|id| {
                RoomId::parse(id)
                    .ok()
                    .and_then(|r| self.sdk().get_room(&r))
                    .is_some()
            })
            .map(str::to_owned)
    }

    /// MATRIX-88: create a group.
    pub async fn create_group(
        &self,
        name: &str,
        public: bool,
        alias: Option<&str>,
    ) -> Result<String, String> {
        let s = Surface::NewGroup;
        let mut req = create_room::v3::Request::new();
        req.name = Some(name.trim().to_owned());
        if public {
            req.preset = Some(create_room::v3::RoomPreset::PublicChat);
            req.visibility = Visibility::Public;
            let a = alias.map(str::trim).filter(|a| !a.is_empty());
            req.room_alias_name = a.map(str::to_owned);
        } else {
            req.preset = Some(create_room::v3::RoomPreset::PrivateChat);
            req.visibility = Visibility::Private;
        }
        self.sdk()
            .create_room(req)
            .await
            .map(|r| r.room_id().to_string())
            .map_err(|e| err(&self.client, s, &e))
    }

    /// MATRIX-89: join by alias or id.
    pub async fn join(&self, input: &str) -> Result<String, String> {
        let s = Surface::Join;
        let target =
            parse_join(input).ok_or_else(|| local(&self.client, s, texts::JOIN_BAD_INPUT))?;
        let id = RoomOrAliasId::parse(&target.id_or_alias)
            .map_err(|_| local(&self.client, s, texts::JOIN_BAD_INPUT))?;
        let via: Vec<OwnedServerName> = target
            .via
            .iter()
            .filter_map(|v| OwnedServerName::try_from(v.as_str()).ok())
            .collect();
        match self.sdk().join_room_by_id_or_alias(&id, &via).await {
            Ok(room) => Ok(room.room_id().to_string()),
            Err(e) => {
                let api = ApiError::from_sdk(&e);
                Err(match api.errcode.as_str() {
                    "M_FORBIDDEN" => texts::JOIN_FORBIDDEN.to_owned(),
                    "M_NOT_FOUND" => texts::JOIN_NOT_FOUND.to_owned(),
                    _ => text_for(s, &api, &self.client.host()),
                })
            }
        }
    }

    /// MATRIX-87: the user directory, the entry equal to the term skipped, names falling back to ids.
    pub async fn search_users(&self, term: &str) -> Result<Vec<DirectoryHit>, String> {
        let term = pa_matrix_timeline::js::trim(term);
        if term.is_empty() {
            return Ok(Vec::new());
        }
        let resp = self
            .sdk()
            .search_users(term, DIRECTORY_LIMIT)
            .await
            .map_err(|e| {
                text_for(
                    Surface::DmSearch,
                    &ApiError::from_sdk(&pa_matrix_session::sdk::Error::Http(Box::new(e))),
                    &self.client.host(),
                )
            })?;
        Ok(resp
            .results
            .into_iter()
            .filter(|u| u.user_id.as_str() != term)
            .map(|u| DirectoryHit {
                display_name: u
                    .display_name
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| u.user_id.to_string()),
                user_id: u.user_id.to_string(),
                avatar_mxc: u.avatar_url.map(|a| a.to_string()),
            })
            .collect())
    }

    /// MATRIX-78: upload a profile picture and set it; returns the `mxc://` address.
    pub async fn set_avatar(&self, bytes: Vec<u8>) -> Result<String, String> {
        let s = Surface::ProfilePicture;
        let Some(mime) = sniff_image_type(&bytes)
            .filter(|m| matches!(*m, "image/png" | "image/jpeg" | "image/gif"))
        else {
            return Err(local(
                &self.client,
                s,
                "That file is not a PNG, JPEG or GIF.",
            ));
        };
        if bytes.len() > MAX_AVATAR_BYTES {
            return Err(local(
                &self.client,
                s,
                "That picture is too big (limit 16 MB).",
            ));
        }
        let mut req = create_content::v3::Request::new(bytes);
        req.content_type = Some(mime.to_owned());
        let resp = self.sdk().send(req).await.map_err(|e| {
            let api = ApiError::from_sdk(&pa_matrix_session::sdk::Error::Http(Box::new(e)));
            if api.errcode == "M_TOO_LARGE" {
                "The homeserver rejected that picture as too large.".to_owned()
            } else {
                text_for(s, &api, &self.client.host())
            }
        })?;
        if resp.content_uri.as_str().is_empty() {
            return Err(local(
                &self.client,
                s,
                "The homeserver did not return an address for that picture.",
            ));
        }
        self.sdk()
            .account()
            .set_avatar_url(Some(&resp.content_uri))
            .await
            .map_err(|e| err(&self.client, s, &e))?;
        Ok(resp.content_uri.to_string())
    }

    /// MATRIX-86: topic and history visibility of a room, `None` when the room is not known.
    pub async fn room_meta(&self, room: &str) -> Option<RoomMeta> {
        let rid = RoomId::parse(room).ok()?;
        let r = self.sdk().get_room(&rid)?;
        let history = r.history_visibility().as_ref().map(history_of);
        Some(RoomMeta {
            topic: r.topic().filter(|t| !t.is_empty()),
            history,
        })
    }

    /// The own user.
    pub fn own_user(&self) -> OwnedUserId {
        self.sdk()
            .user_id()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| UserId::parse("@unknown:localhost").expect("a valid literal"))
    }

    /// Whether a typed address is a valid MXID (kept beside the other input rules).
    pub fn valid_mxid(s: &str) -> bool {
        is_mxid(s)
    }
}
