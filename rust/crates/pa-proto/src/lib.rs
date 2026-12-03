//! The wire between the Rust server and every client, native or WASM.
//!
//! Same split as the Colyseus stack (AGENTS.md invariant 2): the server decides, the client draws.
//!
//! **Replicated state** mirrors `shared/src/schema/officeSync.ts` field for field:
//! - one entity per pawn — [`PawnPos`] (interpolated) and [`Pawn`] (the `PawnSync` base), plus
//!   [`Character`] + [`CharacterInfo`] (`CharacterSync`), [`Pet`] (`PetSync`) or [`Kart`]
//!   (`KartSync`). `CharacterSync` is split in two by change rate: what changes while a character
//!   works ([`Character`]) and who it is ([`CharacterInfo`]), so a typing pose does not resend names;
//! - one entity per zone — [`ZoneEntity`] with [`Race`] (`RaceSync`), [`FurnitureOn`], [`Slicks`]
//!   and [`TvScreens`], the room-level fields of `RoomState`.
//!
//! A client only receives the entities of the zone it is in (lightyear rooms, one per zone).
//!
//! **Events and commands** keep the Node server's envelope: every `client.send('m', {type, …})`
//! is a [`ServerEvent`] carrying that same JSON object, and every `room.send('<type>', payload)` is a
//! [`ClientCommand`] carrying `{"type": "<type>", …payload}`. The JSON shapes are the TypeScript
//! ones, so a handler or a panel ports one to one. JSON travels as a string because lightyear's
//! binary serializer cannot carry a self-describing value.
//!
//! The two big join payloads (map, catalog) are deflated binary messages; the kart controls go
//! on an unreliable channel ([`KartControl`]) because only the latest one matters.
//!
//! Bump [`PROTOCOL_ID`] with every wire change — netcode refuses a client with another id, which
//! is the Rust form of `PROTOCOL_VERSION` (AGENTS.md invariant 10).

use std::collections::BTreeMap;
use std::time::Duration;

use bevy::curve::{Curve, Ease, FunctionCurve, Interval};
use bevy::prelude::*;
use lightyear::prelude::*;
use serde::{Deserialize, Serialize};

/// netcode's protocol id. Change it with every wire change (see the module doc).
pub const PROTOCOL_ID: u64 = 0x5049_5845_4c00_0002;
/// The simulation tick, matching the Node server's 20 Hz.
pub const TICK_HZ: f64 = 20.0;
/// How often the server sends replication updates (`patchRate`).
pub const SEND_INTERVAL: Duration = Duration::from_millis(50);

// --- pawns -------------------------------------------------------------------------------------

/// A pawn's position in world pixels (y down, like the TypeScript engine). Interpolated linearly
/// on the client.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default, Reflect, Deref, DerefMut)]
pub struct PawnPos(pub Vec2);

impl Ease for PawnPos {
    fn interpolating_curve_unbounded(start: Self, end: Self) -> impl Curve<Self> {
        FunctionCurve::new(Interval::UNIT, move |t| PawnPos(start.0.lerp(end.0, t)))
    }
}

/// `PawnSync` minus the transform: identity, facing, coarse state, and what drives it.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Pawn {
    /// The engine's id (`Character.id`, `Pet.id`, kart id) — what other fields refer to.
    pub id: i32,
    /// `Direction`: 0 down, 1 left, 2 right, 3 up.
    pub dir: u8,
    pub state: String,
    /// `ControllerKind`: 0 NONE, 1 HUMAN, 2 AGENT, 3 PET (see office/types.ts).
    pub controller: u8,
}

/// The fast-changing half of `CharacterSync`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Character {
    pub pose: String,
    pub skin: String,
    pub is_active: bool,
    pub reading: bool,
    pub bubble: String,
    pub bubble_timer: f32,
    pub matrix_effect: String,
    pub matrix_effect_timer: f32,
    pub warp_style: String,
    pub helmet: String,
    pub afk: bool,
    pub work_status: String,
    pub voice_channel: String,
}

/// The slow-changing half of `CharacterSync`: who it is.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct CharacterInfo {
    pub is_subagent: bool,
    pub folder_name: String,
    pub team_name: String,
    pub agent_name: String,
    pub is_team_lead: bool,
    pub activity: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
}

/// `PetSync`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Pet {
    /// 0 dog, 1 cat, 2 bird.
    pub kind: u8,
    pub variant: u8,
    pub frame: u8,
    pub effect: String,
    pub effect_timer: f32,
    pub rest_lift: u16,
    pub scuffle_partner_id: i32,
}

/// `KartSync`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Kart {
    pub heading: u16,
    pub driver_id: i32,
    pub lap: u8,
    pub gate: u8,
    pub finished: bool,
    pub sliding: bool,
    pub place: u8,
    pub last_lap_ms: u32,
    pub best_lap_ms: u32,
    pub total_ms: u32,
    pub art: u8,
    pub progress: u16,
    pub wrong_way: bool,
    pub vx: i16,
    pub vy: i16,
    pub item: u8,
    pub shield_tenths: u8,
    pub rescued: bool,
    pub owner_id: i32,
}

// --- the zone ------------------------------------------------------------------------------------

/// Marks the one entity per zone that carries the room-level state.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ZoneEntity {
    pub zone: String,
}

/// `RaceSync`.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Race {
    pub phase: u8,
    pub timer_ms: u32,
    pub laps: u8,
    pub sprint: bool,
    pub entries: u8,
    pub final_lap: bool,
    pub record_lap_ms: u32,
    pub record_race_ms: u32,
    pub record_lap_by: String,
    pub record_race_by: String,
    pub setup_laps: u8,
    pub setup_bots: u8,
    pub setup_countdown: u8,
    pub setup_difficulty: u8,
    pub grid_slots: u8,
    pub setup_gadgets: u8,
}

/// `RoomState.furnitureOn`: the placement uids that are switched on.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct FurnitureOn(pub Vec<String>);

/// `RoomState.slicks`: oil slicks on the track, packed as the engine packs them.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Slicks(pub Vec<u32>);

/// `TvScreenSync`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TvScreen {
    pub src: String,
    pub frame_w: u16,
    pub frame_h: u16,
    pub delays: Vec<u16>,
}

/// `RoomState.tvScreens`, keyed by the television's anchor tile (`"col,row"`).
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TvScreens(pub BTreeMap<String, TvScreen>);

// --- messages ------------------------------------------------------------------------------------

/// Server → client: one `client.send('m', {...})` of the Node server, as JSON.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ServerEvent(pub String);

/// Client → server: one `room.send(type, payload)`, as `{"type": …, …payload}` JSON. Untrusted:
/// every handler validates what it reads (AGENTS.md invariant 7).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ClientCommand(pub String);

/// Client → server, unreliable: the latest kart controls (`kartInput`), as JSON.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct KartControl(pub String);

/// Server → client, once per join and per map change: the zone and its map (`OfficeLayout`
/// JSON, deflated) — `layoutLoaded`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ZoneLoaded {
    pub zone: String,
    pub layout: Vec<u8>,
}

/// Server → client, once per join and per asset change: the art catalog (deflated JSON of
/// `pa_world::catalog::Catalog`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogLoaded {
    pub catalog: Vec<u8>,
}

/// Everything that must arrive, in order: join payloads, events and commands.
pub struct Reliable;
/// Only the newest matters: kart controls.
pub struct Latest;

pub struct ProtocolPlugin;

impl Plugin for ProtocolPlugin {
    fn build(&self, app: &mut App) {
        app.add_channel::<Reliable>(ChannelSettings {
            mode: ChannelMode::OrderedReliable(ReliableSettings::default()),
            ..default()
        })
        .add_direction(NetworkDirection::Bidirectional);
        app.add_channel::<Latest>(ChannelSettings {
            mode: ChannelMode::SequencedUnreliable,
            ..default()
        })
        .add_direction(NetworkDirection::ClientToServer);

        app.register_message::<ZoneLoaded>()
            .add_direction(NetworkDirection::ServerToClient);
        app.register_message::<CatalogLoaded>()
            .add_direction(NetworkDirection::ServerToClient);
        app.register_message::<ServerEvent>()
            .add_direction(NetworkDirection::ServerToClient);
        app.register_message::<ClientCommand>()
            .add_direction(NetworkDirection::ClientToServer);
        app.register_message::<KartControl>()
            .add_direction(NetworkDirection::ClientToServer);

        app.component::<PawnPos>().replicate().add_linear_interpolation();
        app.component::<Pawn>().replicate();
        app.component::<Character>().replicate();
        app.component::<CharacterInfo>().replicate();
        app.component::<Pet>().replicate();
        app.component::<Kart>().replicate();
        app.component::<ZoneEntity>().replicate();
        app.component::<Race>().replicate();
        app.component::<FurnitureOn>().replicate();
        app.component::<Slicks>().replicate();
        app.component::<TvScreens>().replicate();
    }
}

/// Build a `ServerEvent` from any JSON value (the `{type, …}` object).
pub fn event(v: &impl Serialize) -> ServerEvent {
    ServerEvent(serde_json::to_string(v).unwrap_or_else(|_| "{}".into()))
}
