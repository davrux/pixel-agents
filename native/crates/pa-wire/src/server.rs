//! Every server to client room message (wire.md §3.11, §3.12): the `'m'` subtypes and the three
//! bare arcade types, decoded tolerantly.
//!
//! Tolerant means: an unknown subtype is [`ServerMsg::Unknown`], an unknown field is ignored, a
//! field of the wrong kind falls back to its default, the msgpackr `undefined` marker is an
//! absent field (WIRE-47), and any numeric encoding is read for any numeric field (WIRE-50).
//! What it refuses is a message that cannot mean anything without a field (a `system` line with
//! no text), which comes back as a [`DecodeReport`](crate::DecodeReport) for the caller to
//! surface once.

use crate::DecodeReport;
use crate::client::Tile;
use crate::frame::MsgType;
use crate::msgpack::{as_f64, get, to_json};
use rmpv::Value as MsgValue;
use serde_json::Value as Json;

/// `viewerIdentity` (wire.md §3.11 row 13).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ViewerIdentity {
    /// Login id.
    pub user_id: String,
    /// Display name.
    pub username: String,
    /// Global admin.
    pub is_admin: bool,
    /// Zone admin here.
    pub zone_admin: bool,
    /// Agent token.
    pub agent_token: String,
    /// Pinned agent skin.
    pub character_skin: Option<String>,
    /// Pinned player skin.
    pub player_skin: Option<String>,
    /// Own pawn id.
    pub player_id: i32,
    /// Server version string.
    pub version: String,
    /// Server protocol; read it only when [`protocol_known`](Self::protocol_known).
    pub protocol: u32,
    /// The message carried a numeric `protocol` (the version gate does nothing without one).
    pub protocol_known: bool,
}

/// `settingsLoaded` (each field falls back to its default independently).
#[derive(Debug, Clone, PartialEq)]
pub struct ViewerSettings {
    /// default true
    pub sound_enabled: bool,
    /// default false
    pub always_show_labels: bool,
    /// 0..1, default 1
    pub alert_volume: f64,
    /// default true
    pub camera_follow: bool,
    /// default false
    pub iframe_overlay: bool,
    /// default `matrix`
    pub warp_style: String,
    /// default `''`
    pub helmet: String,
    /// default `balanced`
    pub kart_spec: String,
}

impl Default for ViewerSettings {
    fn default() -> Self {
        Self {
            sound_enabled: true,
            always_show_labels: false,
            alert_volume: 1.0,
            camera_follow: true,
            iframe_overlay: false,
            warp_style: "matrix".into(),
            helmet: String::new(),
            kart_spec: "balanced".into(),
        }
    }
}

/// A chat line.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatLine {
    /// Sender display name.
    pub from: String,
    /// Text.
    pub text: String,
    /// Pawn id for the bubble.
    pub id: Option<i32>,
    /// Epoch ms (float64 on the wire, WIRE-50).
    pub at: f64,
    /// Ambient (talking object).
    pub ambient: bool,
}

/// Every server → client message (`'m'` subtypes plus the arcade types). Payloads whose inner
/// shape belongs to another crate stay as JSON values (converted from msgpack; `bin` becomes an
/// array of numbers only where noted).
#[derive(Debug, Clone, PartialEq)]
pub enum ServerMsg {
    /// `providerCapabilities`.
    ProviderCapabilities {
        /// Reading tools.
        reading_tools: Vec<String>,
        /// Subagent tool names.
        subagent_tool_names: Vec<String>,
    },
    /// `characterSpritesLoaded` (entries consumed by pa-assets).
    CharacterSpritesLoaded(serde_json::Value),
    /// `petSpritesLoaded`.
    PetSpritesLoaded(serde_json::Value),
    /// `furnitureAssetsLoaded` (for `pa_shared::layout::Catalog::from_message`).
    FurnitureAssetsLoaded(serde_json::Value),
    /// `layoutLoaded`: the whole payload; `payload["layout"]` is what
    /// `pa_shared::layout::accept_layout` takes.
    LayoutLoaded(serde_json::Value),
    /// `zoneList`.
    ZoneList {
        /// Zones.
        zones: Vec<pa_shared::zones::ZoneConfig>,
        /// The zone this room resolved.
        current: String,
    },
    /// `chatHistory`.
    ChatHistory(Vec<ChatLine>),
    /// `meetingRoomMembers`.
    MeetingRoomMembers(serde_json::Value),
    /// `onlineUsers`.
    OnlineUsers(serde_json::Value),
    /// `playerAvatar`.
    PlayerAvatar(serde_json::Value),
    /// `playerAvatarGone {id}`.
    PlayerAvatarGone(String),
    /// `system {text}`.
    System(String),
    /// `viewerIdentity`.
    ViewerIdentity(ViewerIdentity),
    /// `settingsLoaded`.
    SettingsLoaded(ViewerSettings),
    /// `agentToken {token}`.
    AgentToken(String),
    /// `chat`.
    Chat(ChatLine),
    /// `furnitureSay {col, row, text, from}`.
    FurnitureSay {
        /// Anchor.
        at: Tile,
        /// Text.
        text: String,
        /// Speaker label.
        from: String,
    },
    /// `zoneTransition {zone}`.
    ZoneTransition(String),
    /// `portalOptions {zones: [{id, label}]}`.
    PortalOptions(Vec<(String, String)>),
    /// `actionReady {kind, col, row, url?}`.
    ActionReady {
        /// Action kind.
        kind: String,
        /// Anchor.
        at: Tile,
        /// iframe URL.
        url: Option<String>,
    },
    /// `tvScreenReady {ticket, showing}`.
    TvScreenReady {
        /// Upload ticket.
        ticket: String,
        /// A picture is showing.
        showing: bool,
    },
    /// `petScores`.
    PetScores(serde_json::Value),
    /// `raceRecords`.
    RaceRecords(serde_json::Value),
    /// `raceSeason`.
    RaceSeason(serde_json::Value),
    /// `zoneMembers`.
    ZoneMembers(serde_json::Value),
    /// `userList`.
    UserList(serde_json::Value),
    /// `zoneInviteSent`.
    ZoneInviteSent(serde_json::Value),
    /// `zoneInvitePrompt`.
    ZoneInvitePrompt(serde_json::Value),
    /// `zoneInviteAccepted {zoneId}`.
    ZoneInviteAccepted(String),
    /// `zoneInviteResult`.
    ZoneInviteResult(serde_json::Value),
    /// `meetingRoomCreated`.
    MeetingRoomCreated(serde_json::Value),
    /// `meetingRoomList`.
    MeetingRoomList(serde_json::Value),
    /// `meetingRoomDeleted`.
    MeetingRoomDeleted(serde_json::Value),
    /// `meetingRoomToken` (reply keyed by `(source, col, row)`, unordered).
    MeetingRoomToken(serde_json::Value),
    /// `arcadeSaveData {game, data: bin | null}`.
    ArcadeSaveData {
        /// Game.
        game: String,
        /// Save bytes.
        data: Option<Vec<u8>>,
    },
    /// `arcadeLobby` (state, closed or busy shapes).
    ArcadeLobby(serde_json::Value),
    /// `arcadeLaunch`.
    ArcadeLaunch(serde_json::Value),
    /// A subtype this build does not know: ignored (tolerant decoding).
    Unknown {
        /// Type or `'m'` subtype.
        ty: String,
    },
}

fn fail(ty: &str, detail: &str) -> DecodeReport {
    DecodeReport {
        what: format!("message:{ty}"),
        detail: detail.to_owned(),
    }
}

fn gs(m: &MsgValue, k: &str) -> Option<String> {
    get(m, k).and_then(MsgValue::as_str).map(str::to_owned)
}

fn gf(m: &MsgValue, k: &str) -> Option<f64> {
    get(m, k).and_then(as_f64)
}

fn gb(m: &MsgValue, k: &str) -> Option<bool> {
    get(m, k).and_then(MsgValue::as_bool)
}

fn int(f: f64) -> Option<i32> {
    (f.fract() == 0.0 && f >= f64::from(i32::MIN) && f <= f64::from(i32::MAX)).then_some(f as i32)
}

fn gtile(m: &MsgValue) -> Option<Tile> {
    Some(Tile {
        col: gf(m, "col").and_then(int)?,
        row: gf(m, "row").and_then(int)?,
    })
}

fn strings(v: Option<&MsgValue>) -> Vec<String> {
    match v {
        Some(MsgValue::Array(a)) => a
            .iter()
            .filter_map(MsgValue::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn chat_line(m: &MsgValue) -> ChatLine {
    ChatLine {
        from: gs(m, "from").unwrap_or_default(),
        text: gs(m, "text").unwrap_or_default(),
        id: gf(m, "id").and_then(int),
        at: gf(m, "at").unwrap_or(0.0),
        ambient: gb(m, "ambient").unwrap_or(false),
    }
}

impl ServerMsg {
    /// Decodes a ROOM_DATA message by type and payload.
    pub fn decode(ty: &MsgType, payload: Option<&MsgValue>) -> Result<ServerMsg, DecodeReport> {
        let name = match ty {
            MsgType::Str(s) => s.as_str(),
            MsgType::Num(n) => {
                return Ok(ServerMsg::Unknown { ty: n.to_string() });
            }
        };
        match name {
            "m" => {
                let Some(p @ MsgValue::Map(_)) = payload else {
                    return Err(fail("m", "the payload is not a map"));
                };
                let Some(sub) = gs(p, "type") else {
                    return Err(fail("m", "the payload has no string `type`"));
                };
                Self::decode_m(&sub, p)
            }
            "arcadeSaveData" => {
                let p = payload.ok_or_else(|| fail(name, "no payload"))?;
                let game = gs(p, "game").ok_or_else(|| fail(name, "missing game"))?;
                let data = match get(p, "data") {
                    Some(MsgValue::Binary(b)) => Some(b.clone()),
                    _ => None,
                };
                Ok(ServerMsg::ArcadeSaveData { game, data })
            }
            "arcadeLobby" => Ok(ServerMsg::ArcadeLobby(json(name, payload)?)),
            "arcadeLaunch" => Ok(ServerMsg::ArcadeLaunch(json(name, payload)?)),
            other => Ok(ServerMsg::Unknown {
                ty: other.to_owned(),
            }),
        }
    }

    fn decode_m(sub: &str, p: &MsgValue) -> Result<ServerMsg, DecodeReport> {
        let need = |k: &str| gs(p, k).ok_or_else(|| fail(sub, &format!("missing {k}")));
        let all = || to_json(p);
        Ok(match sub {
            "providerCapabilities" => ServerMsg::ProviderCapabilities {
                reading_tools: strings(get(p, "readingTools")),
                subagent_tool_names: strings(get(p, "subagentToolNames")),
            },
            "characterSpritesLoaded" => ServerMsg::CharacterSpritesLoaded(all()),
            "petSpritesLoaded" => ServerMsg::PetSpritesLoaded(all()),
            "furnitureAssetsLoaded" => ServerMsg::FurnitureAssetsLoaded(all()),
            "layoutLoaded" => ServerMsg::LayoutLoaded(all()),
            "zoneList" => {
                let zones = match get(p, "zones") {
                    Some(MsgValue::Array(a)) => a
                        .iter()
                        .filter_map(|z| {
                            serde_json::from_value::<pa_shared::zones::ZoneConfig>(to_json(z)).ok()
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                ServerMsg::ZoneList {
                    zones,
                    current: gs(p, "current").unwrap_or_default(),
                }
            }
            "chatHistory" => ServerMsg::ChatHistory(match get(p, "messages") {
                Some(MsgValue::Array(a)) => a
                    .iter()
                    .filter(|m| matches!(m, MsgValue::Map(_)))
                    .map(chat_line)
                    .collect(),
                _ => Vec::new(),
            }),
            "meetingRoomMembers" => ServerMsg::MeetingRoomMembers(all()),
            "onlineUsers" => ServerMsg::OnlineUsers(all()),
            "playerAvatar" => ServerMsg::PlayerAvatar(all()),
            "playerAvatarGone" => ServerMsg::PlayerAvatarGone(need("id")?),
            "system" => ServerMsg::System(need("text")?),
            "viewerIdentity" => {
                let protocol = gf(p, "protocol")
                    .filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f <= f64::from(u32::MAX));
                ServerMsg::ViewerIdentity(ViewerIdentity {
                    user_id: gs(p, "userId").unwrap_or_default(),
                    username: gs(p, "username").unwrap_or_default(),
                    is_admin: gb(p, "isAdmin").unwrap_or(false),
                    zone_admin: gb(p, "zoneAdmin").unwrap_or(false),
                    agent_token: gs(p, "agentToken").unwrap_or_default(),
                    character_skin: gs(p, "characterSkin"),
                    player_skin: gs(p, "playerSkin"),
                    player_id: gf(p, "playerId").and_then(int).unwrap_or(0),
                    version: gs(p, "version").unwrap_or_default(),
                    protocol: protocol.map_or(0, |f| f as u32),
                    protocol_known: protocol.is_some(),
                })
            }
            "settingsLoaded" => {
                let d = ViewerSettings::default();
                ServerMsg::SettingsLoaded(ViewerSettings {
                    sound_enabled: gb(p, "soundEnabled").unwrap_or(d.sound_enabled),
                    always_show_labels: gb(p, "alwaysShowLabels").unwrap_or(d.always_show_labels),
                    alert_volume: gf(p, "alertVolume")
                        .filter(|f| f.is_finite())
                        .unwrap_or(d.alert_volume),
                    camera_follow: gb(p, "cameraFollow").unwrap_or(d.camera_follow),
                    iframe_overlay: gb(p, "iframeOverlay").unwrap_or(d.iframe_overlay),
                    warp_style: gs(p, "warpStyle").unwrap_or(d.warp_style),
                    helmet: gs(p, "helmet").unwrap_or(d.helmet),
                    kart_spec: gs(p, "kartSpec").unwrap_or(d.kart_spec),
                })
            }
            "agentToken" => ServerMsg::AgentToken(need("token")?),
            "chat" => ServerMsg::Chat(chat_line(p)),
            "furnitureSay" => ServerMsg::FurnitureSay {
                at: gtile(p).ok_or_else(|| fail(sub, "missing col/row"))?,
                text: gs(p, "text").unwrap_or_default(),
                from: gs(p, "from").unwrap_or_default(),
            },
            "zoneTransition" => ServerMsg::ZoneTransition(need("zone")?),
            "portalOptions" => ServerMsg::PortalOptions(match get(p, "zones") {
                Some(MsgValue::Array(a)) => a
                    .iter()
                    .filter_map(|z| Some((gs(z, "id")?, gs(z, "label").unwrap_or_default())))
                    .collect(),
                _ => Vec::new(),
            }),
            "actionReady" => ServerMsg::ActionReady {
                kind: need("kind")?,
                at: gtile(p).ok_or_else(|| fail(sub, "missing col/row"))?,
                url: gs(p, "url"),
            },
            "tvScreenReady" => ServerMsg::TvScreenReady {
                ticket: need("ticket")?,
                showing: gb(p, "showing").unwrap_or(false),
            },
            "petScores" => ServerMsg::PetScores(all()),
            "raceRecords" => ServerMsg::RaceRecords(all()),
            "raceSeason" => ServerMsg::RaceSeason(all()),
            "zoneMembers" => ServerMsg::ZoneMembers(all()),
            "userList" => ServerMsg::UserList(all()),
            "zoneInviteSent" => ServerMsg::ZoneInviteSent(all()),
            "zoneInvitePrompt" => ServerMsg::ZoneInvitePrompt(all()),
            "zoneInviteAccepted" => ServerMsg::ZoneInviteAccepted(need("zoneId")?),
            "zoneInviteResult" => ServerMsg::ZoneInviteResult(all()),
            "meetingRoomCreated" => ServerMsg::MeetingRoomCreated(all()),
            "meetingRoomList" => ServerMsg::MeetingRoomList(all()),
            "meetingRoomDeleted" => ServerMsg::MeetingRoomDeleted(all()),
            "meetingRoomToken" => ServerMsg::MeetingRoomToken(all()),
            // `playerSpawned` (never sent by this server) and every future subtype.
            other => ServerMsg::Unknown {
                ty: other.to_owned(),
            },
        })
    }
}

fn json(ty: &str, payload: Option<&MsgValue>) -> Result<Json, DecodeReport> {
    payload.map(to_json).ok_or_else(|| fail(ty, "no payload"))
}
