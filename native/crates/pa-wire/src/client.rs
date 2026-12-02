//! Every client to server room message (wire.md §3.10, ui.md §3.22) as one closed enum.
//!
//! Anything that is not a variant cannot be sent, which is the point (WIRE-38): the production
//! server closes the socket with 4002 for a type it has no handler for. The retired
//! `saveAvatar`, `meetingRoomJoin` and the pseudo-type `__sound` have no variant.
//!
//! The wire form is what msgpackr (`new Packr({useRecords: false})`) writes for the same JS
//! object: maps with string keys in the order given here, absent optional keys absent (never
//! `undefined`), and a message without a payload as the type string alone. The server unpacks
//! standard msgpack, so this equals the JS client's records-encoded bytes in meaning.

use crate::msgpack;
use crate::prim::encode_string;
use pa_shared::enums::WorkStatus;
use rmpv::Value as MsgValue;

/// `{col, row}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    /// Column.
    pub col: i32,
    /// Row.
    pub row: i32,
}

/// `meetingRoomToken` source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallSource {
    /// A walk-in area.
    Tile,
    /// A monitor / furniture call.
    Furniture,
}

/// `raceSetup` patch: only present keys change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RaceSetup {
    /// Laps.
    pub laps: Option<i32>,
    /// Bots.
    pub bots: Option<i32>,
    /// 3, 5 or 10.
    pub countdown_sec: Option<i32>,
    /// easy/medium/hard.
    pub difficulty: Option<String>,
    /// Gadget kinds 1-3.
    pub gadgets: Option<Vec<i32>>,
}

/// Every client → server room message (wire.md §3.10, 59 rows). The enum is closed: anything not
/// here (incl. the retired `saveAvatar`, `meetingRoomJoin`, the pseudo-type `__sound`) cannot be
/// built.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientMsg {
    /// 1 `chat {text}`.
    Chat {
        /// Text (≤ 200 UTF-16 units, trimmed, non-empty).
        text: String,
    },
    /// 2 `command {name, args}`.
    Command {
        /// Registry name, lower case, no slash.
        name: String,
        /// Remaining words joined by one space.
        args: String,
    },
    /// 3 `playerMove`.
    PlayerMove(Tile),
    /// 4 `playerWarp`.
    PlayerWarp(Tile),
    /// 5 `playerDir {dir: 0..3 | null}`.
    PlayerDir(Option<u8>),
    /// 6 `playerSit {sit}`.
    PlayerSit(bool),
    /// 7 `playerSitAt`.
    PlayerSitAt(Tile),
    /// 8 `setPlayerName` — registered by the server but never sent by the native client (anonymous
    /// viewers only); kept so the table stays complete.
    SetPlayerName(String),
    /// 9 `actionApproach` (furniture anchor).
    ActionApproach(Tile),
    /// 10 `applianceApproach`.
    ApplianceApproach(Tile),
    /// 11 `meetingRoomLeave`.
    MeetingRoomLeave(Tile),
    /// 12 `meetingRoomCreate`.
    MeetingRoomCreate {
        /// Kiosk anchor.
        at: Tile,
        /// TTL days.
        ttl_days: Option<u32>,
        /// Password (empty or 8..128).
        password: Option<String>,
    },
    /// 13 `meetingRoomList`.
    MeetingRoomList,
    /// 14 `meetingRoomDelete {slug}`.
    MeetingRoomDelete(String),
    /// 15 `meetingRoomToken {source, col, row}`.
    MeetingRoomToken {
        /// Source.
        source: CallSource,
        /// Address.
        at: Tile,
    },
    /// 16 `requestUserList`.
    RequestUserList,
    /// 17 `requestZones`.
    RequestZones,
    /// 18 `zoneSetPrivate {id, private}`.
    ZoneSetPrivate {
        /// Zone.
        id: String,
        /// Private.
        private: bool,
    },
    /// 19 `zoneSetOwner {id, ownerId}`.
    ZoneSetOwner {
        /// Zone.
        id: String,
        /// New owner or null.
        owner_id: Option<String>,
    },
    /// 20 `zoneMembers {id}`.
    ZoneMembers(String),
    /// 21 `zoneAclAdd {id, userId}`.
    ZoneAclAdd {
        /// Zone.
        id: String,
        /// User.
        user_id: String,
    },
    /// 22 `zoneAclRemove {id, userId}`.
    ZoneAclRemove {
        /// Zone.
        id: String,
        /// User.
        user_id: String,
    },
    /// 23 `zoneInvite {id, userId}`.
    ZoneInvite {
        /// Zone.
        id: String,
        /// User.
        user_id: String,
    },
    /// 24 `zoneInviteRespond {zoneId, accept}`.
    ZoneInviteRespond {
        /// Zone.
        zone_id: String,
        /// Accept.
        accept: bool,
    },
    /// 25 `editZone {id, label?, arrive?}`.
    EditZone {
        /// Zone.
        id: String,
        /// New label.
        label: Option<String>,
        /// New arrival point.
        arrive: Option<Tile>,
    },
    /// 26 `deleteZone {id}`.
    DeleteZone(String),
    /// 27 `setZonePets {id, pets}`.
    SetZonePets {
        /// Zone.
        id: String,
        /// Variants or null (= all).
        pets: Option<Vec<String>>,
    },
    /// 28 `workStatus {status}`.
    WorkStatus(WorkStatus),
    /// 29 `voiceChannel {name}`.
    VoiceChannel(String),
    /// 30 `setSoundEnabled`.
    SetSoundEnabled(bool),
    /// 31 `setAlwaysShowLabels`.
    SetAlwaysShowLabels(bool),
    /// 32 `setCameraFollow`.
    SetCameraFollow(bool),
    /// 33 `setIframeOverlay`.
    SetIframeOverlay(bool),
    /// 34 `setAlertVolume {volume}`.
    SetAlertVolume(f64),
    /// 35 `setCharacter {skin, name?}`.
    SetCharacter {
        /// `''` = unpin, else `char_<n>`.
        skin: String,
        /// Name.
        name: Option<String>,
    },
    /// 36 `setWarpStyle {style}`.
    SetWarpStyle(String),
    /// 37 `setHelmet {helmet}`.
    SetHelmet(String),
    /// 38 `setKartSpec {spec}`.
    SetKartSpec(String),
    /// 39 `avatarFromTemplate {templateId}`.
    AvatarFromTemplate(String),
    /// 40 `avatarToTemplate {name}`.
    AvatarToTemplate(String),
    /// 41 `deleteAsset {assetType, name}`.
    DeleteAsset {
        /// `character` or `pet`.
        asset_type: String,
        /// Id.
        name: String,
    },
    /// 42 `setPassword {password}`.
    SetPassword(String),
    /// 43 `setUsername {username}`.
    SetUsername(String),
    /// 44 `regenerateAgentToken {}`.
    RegenerateAgentToken,
    /// 45 `portalGo {zone}`.
    PortalGo(String),
    /// 46 `kartBoard {}`.
    KartBoard,
    /// 47 `kartApproach {kartId}`.
    KartApproach(i32),
    /// 48 `kartInput {throttle, steer}`.
    KartInput {
        /// -1, 0, 1.
        throttle: i8,
        /// -1, 0, 1.
        steer: i8,
    },
    /// 49 `useKartItem {}`.
    UseKartItem,
    /// 50 `raceSetup`.
    RaceSetup(RaceSetup),
    /// 51 `raceStart`.
    RaceStart,
    /// 52 `raceStop`.
    RaceStop,
    /// 53 `arcadeSaveGet {game}`.
    ArcadeSaveGet(String),
    /// 54 `arcadeSavePut {game, data: bin}`.
    ArcadeSavePut {
        /// Game.
        game: String,
        /// Save bytes (≤ 4 MiB).
        data: Vec<u8>,
    },
    /// 55 `arcadeSaveReset {game}`.
    ArcadeSaveReset(String),
    /// 56 `arcadeLobbyJoin {game, cabinet}`.
    ArcadeLobbyJoin {
        /// Game.
        game: String,
        /// `"col,row"`.
        cabinet: String,
    },
    /// 57 `arcadeLobbyLeave {cabinet}`.
    ArcadeLobbyLeave(String),
    /// 58 `arcadeLobbyMode {cabinet, mode}`.
    ArcadeLobbyMode {
        /// Cabinet.
        cabinet: String,
        /// `dm` or `coop`.
        mode: String,
    },
    /// 59 `arcadeLobbyStart {cabinet}`.
    ArcadeLobbyStart(String),
}

impl ClientMsg {
    /// The wire type string.
    pub fn type_name(&self) -> &'static str {
        use ClientMsg::*;
        match self {
            Chat { .. } => "chat",
            Command { .. } => "command",
            PlayerMove(_) => "playerMove",
            PlayerWarp(_) => "playerWarp",
            PlayerDir(_) => "playerDir",
            PlayerSit(_) => "playerSit",
            PlayerSitAt(_) => "playerSitAt",
            SetPlayerName(_) => "setPlayerName",
            ActionApproach(_) => "actionApproach",
            ApplianceApproach(_) => "applianceApproach",
            MeetingRoomLeave(_) => "meetingRoomLeave",
            MeetingRoomCreate { .. } => "meetingRoomCreate",
            MeetingRoomList => "meetingRoomList",
            MeetingRoomDelete(_) => "meetingRoomDelete",
            MeetingRoomToken { .. } => "meetingRoomToken",
            RequestUserList => "requestUserList",
            RequestZones => "requestZones",
            ZoneSetPrivate { .. } => "zoneSetPrivate",
            ZoneSetOwner { .. } => "zoneSetOwner",
            ZoneMembers(_) => "zoneMembers",
            ZoneAclAdd { .. } => "zoneAclAdd",
            ZoneAclRemove { .. } => "zoneAclRemove",
            ZoneInvite { .. } => "zoneInvite",
            ZoneInviteRespond { .. } => "zoneInviteRespond",
            EditZone { .. } => "editZone",
            DeleteZone(_) => "deleteZone",
            SetZonePets { .. } => "setZonePets",
            WorkStatus(_) => "workStatus",
            VoiceChannel(_) => "voiceChannel",
            SetSoundEnabled(_) => "setSoundEnabled",
            SetAlwaysShowLabels(_) => "setAlwaysShowLabels",
            SetCameraFollow(_) => "setCameraFollow",
            SetIframeOverlay(_) => "setIframeOverlay",
            SetAlertVolume(_) => "setAlertVolume",
            SetCharacter { .. } => "setCharacter",
            SetWarpStyle(_) => "setWarpStyle",
            SetHelmet(_) => "setHelmet",
            SetKartSpec(_) => "setKartSpec",
            AvatarFromTemplate(_) => "avatarFromTemplate",
            AvatarToTemplate(_) => "avatarToTemplate",
            DeleteAsset { .. } => "deleteAsset",
            SetPassword(_) => "setPassword",
            SetUsername(_) => "setUsername",
            RegenerateAgentToken => "regenerateAgentToken",
            PortalGo(_) => "portalGo",
            KartBoard => "kartBoard",
            KartApproach(_) => "kartApproach",
            KartInput { .. } => "kartInput",
            UseKartItem => "useKartItem",
            RaceSetup(_) => "raceSetup",
            RaceStart => "raceStart",
            RaceStop => "raceStop",
            ArcadeSaveGet(_) => "arcadeSaveGet",
            ArcadeSavePut { .. } => "arcadeSavePut",
            ArcadeSaveReset(_) => "arcadeSaveReset",
            ArcadeLobbyJoin { .. } => "arcadeLobbyJoin",
            ArcadeLobbyLeave(_) => "arcadeLobbyLeave",
            ArcadeLobbyMode { .. } => "arcadeLobbyMode",
            ArcadeLobbyStart(_) => "arcadeLobbyStart",
        }
    }
}

/// The 59 message types the server registers, in the order of wire.md §3.10.
pub const REGISTERED_TYPES: [&str; 59] = [
    "chat",
    "command",
    "playerMove",
    "playerWarp",
    "playerDir",
    "playerSit",
    "playerSitAt",
    "setPlayerName",
    "actionApproach",
    "applianceApproach",
    "meetingRoomLeave",
    "meetingRoomCreate",
    "meetingRoomList",
    "meetingRoomDelete",
    "meetingRoomToken",
    "requestUserList",
    "requestZones",
    "zoneSetPrivate",
    "zoneSetOwner",
    "zoneMembers",
    "zoneAclAdd",
    "zoneAclRemove",
    "zoneInvite",
    "zoneInviteRespond",
    "editZone",
    "deleteZone",
    "setZonePets",
    "workStatus",
    "voiceChannel",
    "setSoundEnabled",
    "setAlwaysShowLabels",
    "setCameraFollow",
    "setIframeOverlay",
    "setAlertVolume",
    "setCharacter",
    "setWarpStyle",
    "setHelmet",
    "setKartSpec",
    "avatarFromTemplate",
    "avatarToTemplate",
    "deleteAsset",
    "setPassword",
    "setUsername",
    "regenerateAgentToken",
    "portalGo",
    "kartBoard",
    "kartApproach",
    "kartInput",
    "useKartItem",
    "raceSetup",
    "raceStart",
    "raceStop",
    "arcadeSaveGet",
    "arcadeSavePut",
    "arcadeSaveReset",
    "arcadeLobbyJoin",
    "arcadeLobbyLeave",
    "arcadeLobbyMode",
    "arcadeLobbyStart",
];

/// A chat line's cap in UTF-16 units (`chatUI.ts` `maxLength`, and the server's own cut).
pub const CHAT_MAX_UNITS: usize = 200;

fn s(v: &str) -> MsgValue {
    MsgValue::from(v)
}

fn i(v: i64) -> MsgValue {
    MsgValue::from(v)
}

fn obj(pairs: Vec<(&str, MsgValue)>) -> MsgValue {
    MsgValue::Map(pairs.into_iter().map(|(k, v)| (s(k), v)).collect())
}

fn tile(t: Tile) -> Vec<(&'static str, MsgValue)> {
    vec![("col", i(i64::from(t.col))), ("row", i(i64::from(t.row)))]
}

fn at(t: Tile) -> MsgValue {
    obj(tile(t))
}

fn flag(key: &'static str, v: bool) -> MsgValue {
    obj(vec![(key, MsgValue::Boolean(v))])
}

impl ClientMsg {
    /// The chat line the chat box would send: trimmed with JavaScript's `trim`, cut to
    /// [`CHAT_MAX_UNITS`] UTF-16 units, `None` when nothing is left. A line starting with `/`
    /// is a command and goes through [`ClientMsg::Command`]; that routing is the chat UI's.
    pub fn chat(text: &str) -> Option<ClientMsg> {
        let t = pa_shared::js::truncate_utf16(pa_shared::js::trim(text), CHAT_MAX_UNITS);
        let t = pa_shared::js::trim(t);
        (!t.is_empty()).then(|| ClientMsg::Chat { text: t.to_owned() })
    }

    /// The msgpack payload, byte-identical to msgpackr for the same JS object (`None` = no bytes).
    pub fn payload(&self) -> Option<MsgValue> {
        use ClientMsg::*;
        Some(match self {
            Chat { text } => obj(vec![("text", s(text))]),
            Command { name, args } => obj(vec![("name", s(name)), ("args", s(args))]),
            PlayerMove(t) | PlayerWarp(t) | PlayerSitAt(t) | ActionApproach(t)
            | ApplianceApproach(t) | MeetingRoomLeave(t) => at(*t),
            PlayerDir(d) => obj(vec![("dir", d.map_or(MsgValue::Nil, |d| i(i64::from(d))))]),
            PlayerSit(b) => flag("sit", *b),
            SetPlayerName(n) => obj(vec![("name", s(n))]),
            MeetingRoomCreate {
                at: t,
                ttl_days,
                password,
            } => {
                let mut p = tile(*t);
                if let Some(d) = ttl_days {
                    p.push(("ttlDays", i(i64::from(*d))));
                }
                if let Some(pw) = password {
                    p.push(("password", s(pw)));
                }
                obj(p)
            }
            MeetingRoomList | RequestUserList | RequestZones | RaceStart | RaceStop => return None,
            MeetingRoomDelete(slug) => obj(vec![("slug", s(slug))]),
            MeetingRoomToken { source, at: t } => {
                let mut p = vec![(
                    "source",
                    s(match source {
                        CallSource::Tile => "tile",
                        CallSource::Furniture => "furniture",
                    }),
                )];
                p.extend(tile(*t));
                obj(p)
            }
            ZoneSetPrivate { id, private } => obj(vec![
                ("id", s(id)),
                ("private", MsgValue::Boolean(*private)),
            ]),
            ZoneSetOwner { id, owner_id } => obj(vec![
                ("id", s(id)),
                ("ownerId", owner_id.as_deref().map_or(MsgValue::Nil, s)),
            ]),
            ZoneMembers(id) | DeleteZone(id) => obj(vec![("id", s(id))]),
            ZoneAclAdd { id, user_id }
            | ZoneAclRemove { id, user_id }
            | ZoneInvite { id, user_id } => obj(vec![("id", s(id)), ("userId", s(user_id))]),
            ZoneInviteRespond { zone_id, accept } => obj(vec![
                ("zoneId", s(zone_id)),
                ("accept", MsgValue::Boolean(*accept)),
            ]),
            EditZone { id, label, arrive } => {
                let mut p = vec![("id", s(id))];
                if let Some(l) = label {
                    p.push(("label", s(l)));
                }
                if let Some(a) = arrive {
                    p.push(("arrive", at(*a)));
                }
                obj(p)
            }
            SetZonePets { id, pets } => obj(vec![
                ("id", s(id)),
                (
                    "pets",
                    pets.as_ref().map_or(MsgValue::Nil, |v| {
                        MsgValue::Array(v.iter().map(|p| s(p)).collect())
                    }),
                ),
            ]),
            WorkStatus(w) => obj(vec![("status", s(w.as_str()))]),
            VoiceChannel(n) => obj(vec![("name", s(n))]),
            SetSoundEnabled(b)
            | SetAlwaysShowLabels(b)
            | SetCameraFollow(b)
            | SetIframeOverlay(b) => flag("enabled", *b),
            SetAlertVolume(v) => obj(vec![("volume", MsgValue::F64(*v))]),
            SetCharacter { skin, name } => {
                let mut p = vec![("skin", s(skin))];
                if let Some(n) = name {
                    p.push(("name", s(n)));
                }
                obj(p)
            }
            SetWarpStyle(v) => obj(vec![("style", s(v))]),
            SetHelmet(v) => obj(vec![("helmet", s(v))]),
            SetKartSpec(v) => obj(vec![("spec", s(v))]),
            AvatarFromTemplate(v) => obj(vec![("templateId", s(v))]),
            AvatarToTemplate(v) => obj(vec![("name", s(v))]),
            DeleteAsset { asset_type, name } => {
                obj(vec![("assetType", s(asset_type)), ("name", s(name))])
            }
            SetPassword(v) => obj(vec![("password", s(v))]),
            SetUsername(v) => obj(vec![("username", s(v))]),
            RegenerateAgentToken | KartBoard | UseKartItem => obj(vec![]),
            PortalGo(z) => obj(vec![("zone", s(z))]),
            KartApproach(id) => obj(vec![("kartId", i(i64::from(*id)))]),
            KartInput { throttle, steer } => obj(vec![
                ("throttle", i(i64::from(*throttle))),
                ("steer", i(i64::from(*steer))),
            ]),
            RaceSetup(r) => {
                let mut p = Vec::new();
                if let Some(v) = r.laps {
                    p.push(("laps", i(i64::from(v))));
                }
                if let Some(v) = r.bots {
                    p.push(("bots", i(i64::from(v))));
                }
                if let Some(v) = r.countdown_sec {
                    p.push(("countdownSec", i(i64::from(v))));
                }
                if let Some(v) = &r.difficulty {
                    p.push(("difficulty", s(v)));
                }
                if let Some(v) = &r.gadgets {
                    p.push((
                        "gadgets",
                        MsgValue::Array(v.iter().map(|g| i(i64::from(*g))).collect()),
                    ));
                }
                obj(p)
            }
            ArcadeSaveGet(g) | ArcadeSaveReset(g) => obj(vec![("game", s(g))]),
            ArcadeSavePut { game, data } => obj(vec![
                ("game", s(game)),
                ("data", MsgValue::Binary(data.clone())),
            ]),
            ArcadeLobbyJoin { game, cabinet } => {
                obj(vec![("game", s(game)), ("cabinet", s(cabinet))])
            }
            ArcadeLobbyLeave(c) | ArcadeLobbyStart(c) => obj(vec![("cabinet", s(c))]),
            ArcadeLobbyMode { cabinet, mode } => {
                obj(vec![("cabinet", s(cabinet)), ("mode", s(mode))])
            }
        })
    }

    /// The whole ROOM_DATA frame: `[13][type as a schema string][payload as msgpack]`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![13u8];
        encode_string(&mut out, self.type_name());
        if let Some(p) = self.payload() {
            out.extend_from_slice(&msgpack::pack(&p));
        }
        out
    }
}
