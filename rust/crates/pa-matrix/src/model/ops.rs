//! Room and account operations behind the panel's views (matrix.md 3.3): members, invite, leave,
//! accept and decline, start a direct chat, create a group, join by alias or id, the user
//! directory, the profile picture and the facts of the info view. Every function returns
//! display-ready text for its surface (MATRIX-101, [`Surface`]), so a host only shows the result.
//!
//! Ported from `native/crates/pa-matrix-ui/src/ops.rs`, `members.rs` and `join.rs`; the one
//! addition is [`Ops::find_direct`], which the `/matrix @user` path uses to find an existing chat by
//! actual membership when `m.direct` does not list one.

use std::collections::BTreeMap;

use matrix_sdk::ruma::api::client::media::create_content;
use matrix_sdk::ruma::api::client::room::{Visibility, create_room};
use matrix_sdk::ruma::events::room::history_visibility::HistoryVisibility;
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::events::{AnyGlobalAccountDataEventContent, GlobalAccountDataEventType};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{OwnedRoomId, OwnedServerName, RoomId, RoomOrAliasId, UserId};
use matrix_sdk::{Client, Room, RoomMemberships, RoomState};
use serde_json::{Value, json};

use crate::model::attach::sniff_image_type;
use crate::model::compat::collate::locale_compare;
use crate::session::MatrixClient;
use crate::session::error::{ApiError, Surface, text_for};
use crate::text::js::is_space;

/// The most a profile picture may weigh (MATRIX-78).
pub const MAX_AVATAR_BYTES: usize = 16 * 1024 * 1024;
/// How many people the directory returns (MATRIX-87).
pub const DIRECTORY_LIMIT: u64 = 20;

/// A bad user address (MATRIX-84, MATRIX-87).
pub const BAD_MXID: &str = "Enter an address like @user:server.";
/// Join: the input is neither an alias nor a room id (MATRIX-89).
pub const JOIN_BAD_INPUT: &str = "Enter an address like #room:server.";
/// Join: `M_FORBIDDEN`.
pub const JOIN_FORBIDDEN: &str = "You are not invited to that room, and it is not public.";
/// Join: `M_NOT_FOUND`.
pub const JOIN_NOT_FOUND: &str =
    "No such room \u{2014} a room id usually also needs the server to join through, e.g. !abc:example.org matrix.org.";
/// New group: the name is missing (MATRIX-88).
pub const NAME_REQUIRED: &str = "Name is required.";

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

/// One member of the members view's snapshot (MATRIX-84).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberVm {
    /// MXID.
    pub user_id: String,
    /// Display name in this room (MXID when none).
    pub display_name: String,
    /// Picture.
    pub avatar_mxc: Option<String>,
    /// Invited rather than joined.
    pub invited: bool,
}

/// Joined before invited, then by display name (`localeCompare`).
pub fn sort_members(members: &mut [MemberVm]) {
    members.sort_by(|a, b| {
        a.invited
            .cmp(&b.invited)
            .then_with(|| locale_compare(&a.display_name, &b.display_name))
    });
}

/// `m.room.history_visibility`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum History {
    /// Anyone can read.
    WorldReadable,
    /// Members see all.
    Shared,
    /// From the invite.
    Invited,
    /// From the join.
    Joined,
}

/// Room state the info view reads besides the room row (MATRIX-86, `MxRoomInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomMeta {
    /// The topic, `None` when absent or empty.
    pub topic: Option<String>,
    /// History visibility as set, `None` when the room never set it (matrix default `shared`).
    pub history: Option<History>,
}

/// A parsed join input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinTarget {
    /// The alias (`#...`) or room id (`!...`).
    pub id_or_alias: String,
    /// The server to route through, when one is known.
    pub via: Option<String>,
}

/// `^@[^:\s]+:[^:\s]+$` (JavaScript `\s`).
pub fn is_mxid(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('@') else {
        return false;
    };
    let mut parts = rest.split(':');
    let (Some(local), Some(server), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let ok = |p: &str| !p.is_empty() && !p.chars().any(is_space);
    ok(local) && ok(server)
}

/// Matrix.md 3.4.10. `None` is the bad-input case ([`JOIN_BAD_INPUT`]).
pub fn parse_join(input: &str) -> Option<JoinTarget> {
    let trimmed = crate::text::js::trim(input);
    let mut tokens = trimmed.split(is_space).filter(|t| !t.is_empty());
    let first = tokens.next()?;
    let second = tokens.next();
    if first.starts_with('#') {
        Some(JoinTarget {
            id_or_alias: first.to_owned(),
            via: second.map(str::to_owned),
        })
    } else if first.starts_with('!') {
        let via = match second {
            Some(v) => Some(v.to_owned()),
            None => first
                .split_once(':')
                .map(|(_, server)| server.to_owned())
                .filter(|s| !s.is_empty()),
        };
        Some(JoinTarget {
            id_or_alias: first.to_owned(),
            via: via.filter(|v| !v.is_empty()),
        })
    } else {
        None
    }
}

fn history_of(v: &HistoryVisibility) -> History {
    match v {
        HistoryVisibility::WorldReadable => History::WorldReadable,
        HistoryVisibility::Invited => History::Invited,
        HistoryVisibility::Joined => History::Joined,
        _ => History::Shared,
    }
}

/// The operations, over one client.
#[derive(Clone)]
pub struct Ops {
    client: MatrixClient,
}

impl std::fmt::Debug for Ops {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ops").finish_non_exhaustive()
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

    fn err(&self, surface: Surface, e: &matrix_sdk::Error) -> String {
        text_for(surface, &ApiError::from_sdk(e), &self.client.host())
    }

    fn http_err(e: matrix_sdk::HttpError) -> ApiError {
        ApiError::from_sdk(&matrix_sdk::Error::Http(Box::new(e)))
    }

    fn local(&self, surface: Surface, text: &str) -> String {
        text_for(surface, &ApiError::local(text), &self.client.host())
    }

    fn room_id(&self, s: Surface, id: &str) -> Result<OwnedRoomId, String> {
        RoomId::parse(id).map_err(|_| self.local(s, "That room id is not valid."))
    }

    fn room(&self, s: Surface, id: &str) -> Result<Room, String> {
        let rid = self.room_id(s, id)?;
        self.sdk()
            .get_room(&rid)
            .ok_or_else(|| self.local(s, "That chat isn\u{2019}t loaded on this device."))
    }

    /// MATRIX-84: the whole member list, joined and invited, sorted.
    pub async fn members(&self, room: &str) -> Result<Vec<MemberVm>, String> {
        let s = Surface::MembersLoad;
        let r = self.room(s, room)?;
        r.sync_members().await.map_err(|e| self.err(s, &e))?;
        let list = r
            .members(RoomMemberships::JOIN | RoomMemberships::INVITE)
            .await
            .map_err(|e| self.err(s, &e))?;
        let mut out: Vec<MemberVm> = list
            .iter()
            .map(|m| MemberVm {
                user_id: m.user_id().to_string(),
                display_name: m
                    .display_name()
                    .filter(|n| !n.is_empty())
                    .map_or_else(|| m.user_id().to_string(), str::to_owned),
                avatar_mxc: m.avatar_url().map(ToString::to_string),
                invited: matches!(m.membership(), MembershipState::Invite),
            })
            .collect();
        sort_members(&mut out);
        Ok(out)
    }

    /// MATRIX-84: invite.
    pub async fn invite(&self, room: &str, user: &str) -> Result<(), String> {
        let s = Surface::InviteSend;
        let user = crate::text::js::trim(user);
        if !is_mxid(user) {
            return Err(BAD_MXID.to_owned());
        }
        let uid = UserId::parse(user).map_err(|_| BAD_MXID.to_owned())?;
        let r = self.room(s, room)?;
        r.invite_user_by_id(&uid).await.map_err(|e| self.err(s, &e))
    }

    /// MATRIX-84: leave a room.
    pub async fn leave(&self, room: &str) -> Result<(), String> {
        self.leave_on(room, Surface::LeaveRoom).await
    }

    /// MATRIX-40: decline an invitation (a leave, worded for the invitation row).
    pub async fn decline_invite(&self, room: &str) -> Result<(), String> {
        self.leave_on(room, Surface::InviteAnswer).await
    }

    async fn leave_on(&self, room: &str, s: Surface) -> Result<(), String> {
        let r = self.room(s, room)?;
        r.leave().await.map_err(|e| self.err(s, &e))
    }

    /// MATRIX-40: accept an invitation; a direct one is recorded in `m.direct` (best effort).
    pub async fn accept_invite(&self, room: &str, inviter: &str, is_direct: bool) -> Result<(), String> {
        let s = Surface::InviteAnswer;
        let rid = self.room_id(s, room)?;
        self.sdk().join_room_by_id(&rid).await.map_err(|e| self.err(s, &e))?;
        if is_direct && !inviter.is_empty() {
            let _ = self.record_direct(inviter, room).await;
        }
        Ok(())
    }

    async fn direct_map(&self) -> serde_json::Map<String, Value> {
        self.sdk()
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
            .unwrap_or_default()
    }

    /// Appends `room` to `user`'s list in `m.direct` and writes the whole map back.
    ///
    /// # Errors
    /// The homeserver refused the write.
    pub async fn record_direct(&self, user: &str, room: &str) -> Result<(), String> {
        let mut map: BTreeMap<String, Vec<String>> = self
            .direct_map()
            .await
            .into_iter()
            .map(|(k, v)| {
                let ids = v
                    .as_array()
                    .map(|a| a.iter().filter_map(|i| i.as_str().map(str::to_owned)).collect())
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

    /// MATRIX-87: reuse the first listed `m.direct` room the client knows, else create a trusted
    /// private chat with an invite and record it in `m.direct`. Returns the room id.
    pub async fn start_chat(&self, user: &str) -> Result<String, String> {
        let s = Surface::CreateDm;
        let user = crate::text::js::trim(user);
        if !is_mxid(user) {
            return Err(BAD_MXID.to_owned());
        }
        let uid = UserId::parse(user).map_err(|_| BAD_MXID.to_owned())?;
        if let Some(existing) = self.existing_direct(user).await {
            return Ok(existing);
        }
        let mut req = create_room::v3::Request::new();
        req.is_direct = true;
        req.preset = Some(create_room::v3::RoomPreset::TrustedPrivateChat);
        req.invite = vec![uid];
        let room = self.sdk().create_room(req).await.map_err(|e| self.err(s, &e))?;
        let id = room.room_id().to_string();
        let _ = self.record_direct(user, &id).await;
        Ok(id)
    }

    /// `/matrix @user:server` (MATRIX-01): an existing direct chat with `user` by `m.direct`, else
    /// by actual membership (a joined room of at most two people, the other one being `user`), else
    /// a new one ([`start_chat`](Self::start_chat)).
    pub async fn open_dm(&self, user: &str) -> Result<String, String> {
        let user = crate::text::js::trim(user);
        if !is_mxid(user) {
            return Err(BAD_MXID.to_owned());
        }
        if let Some(id) = self.existing_direct(user).await {
            return Ok(id);
        }
        if let Some(id) = self.find_direct(user).await {
            return Ok(id);
        }
        self.start_chat(user).await
    }

    /// The first joined room `m.direct` lists for `user` that the client knows.
    async fn existing_direct(&self, user: &str) -> Option<String> {
        let map = self.direct_map().await;
        let list = map.get(user)?.as_array()?;
        list.iter()
            .filter_map(Value::as_str)
            .find(|id| {
                RoomId::parse(id)
                    .ok()
                    .and_then(|r| self.sdk().get_room(&r))
                    .is_some_and(|r| r.state() == RoomState::Joined)
            })
            .map(str::to_owned)
    }

    /// A joined room of at most two people (joined + invited, by the summary and by the cached
    /// member list) whose other member is `user` (joined or invited); the most recently active one
    /// when there are several. Reads the store only.
    pub async fn find_direct(&self, user: &str) -> Option<String> {
        let uid = UserId::parse(user).ok()?;
        if self.sdk().user_id() == Some(&*uid) {
            return None;
        }
        let mut best: Option<(u64, String)> = None;
        for room in self.sdk().joined_rooms() {
            if room.joined_members_count() + room.invited_members_count() > 2 {
                continue;
            }
            // The summary can be missing (then 0) and the member list partial (lazy loading):
            // both have to agree that this is a room of two.
            let Ok(members) = room
                .members_no_sync(RoomMemberships::JOIN | RoomMemberships::INVITE)
                .await
            else {
                continue;
            };
            if members.len() > 2 || !members.iter().any(|m| m.user_id() == &*uid) {
                continue;
            }
            let ts = room.recency_stamp().map_or(0, u64::from);
            if best.as_ref().is_none_or(|(t, _)| ts > *t) {
                best = Some((ts, room.room_id().to_string()));
            }
        }
        best.map(|(_, id)| id)
    }

    /// MATRIX-88: create a group. Returns the room id.
    pub async fn create_group(&self, name: &str, public: bool, alias: Option<&str>) -> Result<String, String> {
        let s = Surface::NewGroup;
        let name = crate::text::js::trim(name);
        if name.is_empty() {
            return Err(NAME_REQUIRED.to_owned());
        }
        let mut req = create_room::v3::Request::new();
        req.name = Some(name.to_owned());
        if public {
            req.preset = Some(create_room::v3::RoomPreset::PublicChat);
            req.visibility = Visibility::Public;
            let a = alias.map(crate::text::js::trim).filter(|a| !a.is_empty());
            req.room_alias_name = a.map(str::to_owned);
        } else {
            req.preset = Some(create_room::v3::RoomPreset::PrivateChat);
            req.visibility = Visibility::Private;
        }
        self.sdk()
            .create_room(req)
            .await
            .map(|r| r.room_id().to_string())
            .map_err(|e| self.err(s, &e))
    }

    /// MATRIX-89: join by alias or id. Returns the room id.
    pub async fn join(&self, input: &str) -> Result<String, String> {
        let s = Surface::Join;
        let target = parse_join(input).ok_or_else(|| self.local(s, JOIN_BAD_INPUT))?;
        let id = RoomOrAliasId::parse(&target.id_or_alias).map_err(|_| self.local(s, JOIN_BAD_INPUT))?;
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
                    "M_FORBIDDEN" => JOIN_FORBIDDEN.to_owned(),
                    "M_NOT_FOUND" => JOIN_NOT_FOUND.to_owned(),
                    _ => text_for(s, &api, &self.client.host()),
                })
            }
        }
    }

    /// MATRIX-87: the user directory, the entry equal to the term skipped, names falling back to ids.
    pub async fn search_users(&self, term: &str) -> Result<Vec<DirectoryHit>, String> {
        let s = Surface::DmSearch;
        let term = crate::text::js::trim(term);
        if term.is_empty() {
            return Ok(Vec::new());
        }
        let resp = self
            .sdk()
            .search_users(term, DIRECTORY_LIMIT)
            .await
            .map_err(|e| text_for(s, &Self::http_err(e), &self.client.host()))?;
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

    /// MATRIX-78: upload a profile picture (PNG, JPEG or GIF, at most 16 MiB, unencrypted) and set
    /// it; returns the `mxc://` address.
    pub async fn set_avatar(&self, bytes: Vec<u8>) -> Result<String, String> {
        let s = Surface::ProfilePicture;
        let Some(mime) = sniff_image_type(&bytes).filter(|m| matches!(*m, "image/png" | "image/jpeg" | "image/gif"))
        else {
            return Err(self.local(s, "That file is not a PNG, JPEG or GIF."));
        };
        if bytes.len() > MAX_AVATAR_BYTES {
            return Err(self.local(s, "That picture is too big (limit 16 MB)."));
        }
        let mut req = create_content::v3::Request::new(bytes);
        req.content_type = Some(mime.to_owned());
        let resp = self.sdk().send(req).await.map_err(|e| {
            let api = Self::http_err(e);
            if api.errcode == "M_TOO_LARGE" {
                "The homeserver rejected that picture as too large.".to_owned()
            } else {
                text_for(s, &api, &self.client.host())
            }
        })?;
        if resp.content_uri.as_str().is_empty() {
            return Err(self.local(s, "The homeserver did not return an address for that picture."));
        }
        self.sdk()
            .account()
            .set_avatar_url(Some(&resp.content_uri))
            .await
            .map_err(|e| self.err(s, &e))?;
        Ok(resp.content_uri.to_string())
    }

    /// MATRIX-86: topic and history visibility of a room, `None` when the room is not known.
    pub fn room_meta(&self, room: &str) -> Option<RoomMeta> {
        let rid = RoomId::parse(room).ok()?;
        let r = self.sdk().get_room(&rid)?;
        let history = r.history_visibility().as_ref().map(history_of);
        Some(RoomMeta {
            topic: r.topic().filter(|t| !t.is_empty()),
            history,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, name: &str, invited: bool) -> MemberVm {
        MemberVm {
            user_id: id.into(),
            display_name: name.into(),
            avatar_mxc: None,
            invited,
        }
    }

    #[test]
    fn matrix_84_members_joined_first_then_by_name() {
        let mut v = vec![
            m("@z:x", "Zed", false),
            m("@b:x", "bob", true),
            m("@a:x", "alice", false),
            m("@c:x", "Carl", true),
        ];
        sort_members(&mut v);
        let ids: Vec<&str> = v.iter().map(|m| m.user_id.as_str()).collect();
        assert_eq!(ids, ["@a:x", "@z:x", "@b:x", "@c:x"]);
    }

    #[test]
    fn matrix_89_join_parsing() {
        assert_eq!(
            parse_join("  #room:hs  "),
            Some(JoinTarget {
                id_or_alias: "#room:hs".into(),
                via: None
            })
        );
        assert_eq!(
            parse_join("!abc:hs via.org"),
            Some(JoinTarget {
                id_or_alias: "!abc:hs".into(),
                via: Some("via.org".into())
            })
        );
        assert_eq!(parse_join("!abc:hs").unwrap().via.as_deref(), Some("hs"));
        assert_eq!(parse_join("!abc").unwrap().via, None);
        assert_eq!(parse_join("room:server"), None);
        assert_eq!(parse_join("   "), None);
    }

    #[test]
    fn mxid_rule() {
        assert!(is_mxid("@a:b.c"));
        assert!(!is_mxid("@a:b:c"));
        assert!(!is_mxid("a:b"));
        assert!(!is_mxid("@a b:c"));
        assert!(!is_mxid("@:c"));
    }
}
