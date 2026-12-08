//! One zone: the Rust counterpart of `server/src/rooms/SimRoom.ts`.
//!
//! A zone is an instance of the one room type (AGENTS.md invariant 8). It owns its simulation
//! (`OfficeState`), its clients (each a session of one account, with the pawn it drives), the
//! chat log, the meeting calls, the arcade lobby and the per-pawn self-reports. Nothing here
//! touches the network: every message goes into the [`Ctx`] outbox addressed to a session, and the
//! Bevy layer (`net.rs`) delivers it. That is what lets the handlers be tested without a socket.
//!
//! The handlers live in `handlers.rs`, the slash commands in `commands.rs`; this file holds the
//! state, the join/leave sequence, the tick and its drains, and the bus reactions.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};
use pa_api::ApiState;
use pa_api::app_store::{AssetRow, PlayerSpot as ApiSpot};
use pa_api::art::PLAYER_AVATAR;
use pa_api::art::bundle::{ArtEntry, CHAR_FRAME, Merged, with_art_url};
use pa_api::bus::ControlEvent;
use pa_api::scores::RaceRecords;
use pa_api::zone_store::ZoneConfig;
use pa_race::race_state::RaceNoticeKind;
use pa_sim::OfficeState;
use pa_sim::director::{AgentDirector, AgentInfo};
use pa_sim::effects::WarpStyleId;
use pa_sim::layout::furniture_catalog::{effective_action, entry_for};
use pa_sim::protocol::{AgentEvent, AgentStatus};
use pa_sim::sprites::character_spec::resolve_character_spec;
use pa_sim::sprites::registry::{PetTemplate, SkinTemplate};
use pa_sim::tool_utils::ProviderCapabilities;
use pa_sim::types::{Direction, PetKind, PlayerSpot, Tile};
use pa_world::layout::{Action, Layout};
use serde_json::{Value, json};

use crate::assets::CatalogSet;

/// A connection, as the world knows it (the link entity's bits).
pub type Sid = u64;

/// `READING_TOOLS` / `SUBAGENT_TOOL_NAMES` (`server/src/constants.ts`).
pub const READING_TOOLS: [&str; 5] = ["Read", "Grep", "Glob", "WebFetch", "WebSearch"];
pub const SUBAGENT_TOOL_NAMES: [&str; 2] = ["Task", "Agent"];

pub const TICK_HZ: f64 = 20.0;
/// How long a self-reported working status is trusted without a fresh report.
pub const WORK_STATUS_TTL_MS: f64 = 5.0 * 60_000.0;
/// How often a player's spot is written down.
pub const SPOT_CHECKPOINT_SEC: f64 = 5.0;
/// How often a zone with viewers reads its televisions from the store again. `pixel.db` can have a
/// second writer — while the port runs beside the Node server the two share the file — and a
/// picture changed through the other one raises no event in this process: the room would go on
/// announcing a hash the picture route no longer answers for (a 404 for every viewer, for good).
pub const TV_REFRESH_SEC: f64 = 5.0;
/// The chat ring buffer joiners receive.
pub const CHAT_LOG_MAX: usize = 50;
/// Per-session chat rate limit (~1.4/s).
pub const CHAT_MIN_INTERVAL_MS: f64 = 700.0;

/// `WORK_STATUSES` (`shared/timetracking.ts`).
pub const WORK_STATUSES: [&str; 6] = ["", "working", "break", "homeoffice", "trip", "away"];

/// `CHARACTER_DIRECTIONS`.
const CHARACTER_DIRECTIONS: [&str; 4] = ["down", "up", "right", "left"];

/// Who a session is, resolved server-side from its account (never from a payload).
#[derive(Clone, Debug, PartialEq)]
pub struct AuthInfo {
    pub user_id: String,
    /// The free display name (`UserStore.displayName`).
    pub username: String,
    pub is_admin: bool,
    pub role: String,
}

/// What goes out to one session.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// A `client.send('m', {type, …})`.
    Event(Value),
    /// `layoutLoaded`, deflated.
    ZoneLoaded { zone: String, layout: Arc<Vec<u8>> },
    /// `furnitureAssetsLoaded`'s replacement: the draw catalog, deflated.
    Catalog(Arc<Vec<u8>>),
    /// Disconnect, with the reason (a kick: `KICK_CLOSE_CODE`).
    Disconnect(String),
}

/// Something only the world can do (it spans zones).
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Move a session into another zone (portal, zone switcher, zone deleted).
    Travel {
        sid: Sid,
        zone: String,
        arrive: bool,
        password: Option<String>,
    },
    /// An owner's agents moved to `zone`: every other live zone drops them.
    Reroute { owner: String },
}

/// What a handler may reach: the stores, the outbox, the agent registry.
pub struct Ctx<'a> {
    pub api: &'a Arc<ApiState>,
    pub assets: &'a Arc<CatalogSet>,
    pub merged: Arc<Merged>,
    pub out: &'a mut Vec<(Sid, Out)>,
    pub requests: &'a mut Vec<Request>,
    pub director: &'a mut AgentDirector,
    pub invites: &'a mut ZoneInvites,
    pub version: &'a str,
    pub voice_ns: &'a str,
    /// Wall clock, ms since the epoch.
    pub now_ms: f64,
}

impl Ctx<'_> {
    pub fn send(&mut self, sid: Sid, v: Value) {
        self.out.push((sid, Out::Event(v)));
    }
    pub fn system(&mut self, sid: Sid, text: impl Into<String>) {
        self.send(sid, json!({ "type": "system", "text": text.into() }));
    }
}

/// `zoneInvites.ts`: pending invites, by target then zone, each with an expiry. Bounded by what
/// people actually sent in the last five minutes: expired entries are pruned on every write.
#[derive(Default)]
pub struct ZoneInvites(HashMap<String, HashMap<String, f64>>);

const INVITE_TTL_MS: f64 = 5.0 * 60_000.0;

impl ZoneInvites {
    pub fn record(&mut self, target: &str, zone: &str, now_ms: f64) {
        if target.is_empty() || zone.is_empty() {
            return;
        }
        self.0.retain(|_, m| {
            m.retain(|_, exp| *exp >= now_ms);
            !m.is_empty()
        });
        self.0
            .entry(target.to_owned())
            .or_default()
            .insert(zone.to_owned(), now_ms + INVITE_TTL_MS);
    }

    pub fn consume(&mut self, target: &str, zone: &str, now_ms: f64) -> bool {
        let Some(m) = self.0.get_mut(target) else { return false };
        let Some(exp) = m.remove(zone) else { return false };
        if m.is_empty() {
            self.0.remove(target);
        }
        exp >= now_ms
    }

    /// An account went away: forget what was pending for it.
    pub fn forget(&mut self, user: &str) {
        self.0.remove(user);
    }
}

/// One session in this zone.
#[derive(Clone, Debug)]
pub struct ZClient {
    pub auth: AuthInfo,
    /// The pawn it drives (None once a portal removed it, until the session moves).
    pub player: Option<i32>,
    pub last_chat_at: f64,
}

/// One line of the zone's chat log.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatLine {
    pub from: String,
    pub text: String,
    pub at: f64,
    pub ambient: bool,
}

impl ChatLine {
    fn json(&self) -> Value {
        if self.ambient {
            json!({ "from": self.from, "text": self.text, "at": self.at, "ambient": true })
        } else {
            json!({ "from": self.from, "text": self.text, "at": self.at })
        }
    }
}

/// The zone.
pub struct Zone {
    pub id: String,
    pub config: ZoneConfig,
    pub os: OfficeState,
    /// Whether the zone has a stored map (an empty field is served otherwise).
    pub has_map: bool,
    pub clients: IndexMap<Sid, ZClient>,
    pub work_statuses: HashMap<i32, (String, f64)>,
    pub voice_channels: HashMap<i32, String>,
    pub records: RaceRecords,
    spot_checkpoint_in: f64,
    tv_refresh_in: f64,
    saved_spots: HashMap<String, String>,
    pub avatar_data: HashMap<String, AssetRow>,
    avatar_refs: HashMap<String, u32>,
    pub chat_log: VecDeque<ChatLine>,
    /// Meeting call key → the player avatars in it.
    pub meeting_rooms: IndexMap<String, IndexSet<i32>>,
    last_meeting_area: HashMap<i32, String>,
    last_meeting_anchor: HashMap<i32, (i32, i32)>,
    pub activity: HashMap<i32, String>,
    /// Agents materialised here → their owner.
    pub hosted_agents: HashMap<i32, String>,
    pub arcade: pa_api::arcade::ArcadeLobby,
    /// The encoded `layoutLoaded`, built once per map.
    pub layout_packed: Arc<Vec<u8>>,
    /// `RoomState.tvScreens`.
    pub tv_screens: BTreeMap<String, pa_proto::TvScreen>,
    pub tick_errors: u64,
    pub tick_hz: f64,
    /// Real time not yet simulated.
    pub accumulator: f64,
    /// A presence change arrived: push the roster at the end of the frame (coalesced).
    pub presence_dirty: bool,
}

/// `namedMeetingKey`.
pub fn named_meeting_key(slug: &str, video: bool) -> String {
    format!("tile:n:{slug}:v{}", u8::from(video))
}

/// `parseNamedMeetingKey`.
pub fn parse_named_meeting_key(key: &str) -> Option<(String, bool)> {
    let rest = key.strip_prefix("tile:n:")?;
    let (slug, v) = rest.rsplit_once(":v")?;
    match v {
        "0" => Some((slug.to_owned(), false)),
        "1" => Some((slug.to_owned(), true)),
        _ => None,
    }
}

/// `meetingRoomKey`.
pub fn meeting_room_key(source: &str, col: i32, row: i32) -> String {
    format!("{source}:{col},{row}")
}

/// `parseMeetingRoomKey`: `^(furniture|tile):(-?\d+),(-?\d+)$`.
pub fn parse_meeting_room_key(key: &str) -> Option<(&'static str, i32, i32)> {
    let (source, rest) = if let Some(r) = key.strip_prefix("furniture:") {
        ("furniture", r)
    } else {
        ("tile", key.strip_prefix("tile:")?)
    };
    let (c, r) = rest.split_once(',')?;
    let int = |s: &str| -> Option<i32> {
        let d = s.strip_prefix('-').unwrap_or(s);
        (!d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
    };
    Some((source, int(c)?, int(r)?))
}

/// `conferenceKey`.
pub fn conference_key(name: Option<&str>, col: i32, row: i32) -> String {
    let slug = pa_sim::protocol::meeting_slug(name);
    if slug.is_empty() {
        format!("p:{col},{row}")
    } else {
        format!("n:{slug}")
    }
}

/// `tvScreenKey`.
pub fn tv_screen_key(col: i32, row: i32) -> String {
    format!("{col},{row}")
}

/// `playerAvatarSkinId`.
pub fn player_avatar_skin_id(user_id: &str) -> String {
    pa_sim::protocol::player_avatar_skin_id(user_id)
}

/// The engine's skin roster from the merged bundle (`setCharacterTemplates`).
pub fn skin_templates(merged: &Merged) -> Vec<SkinTemplate> {
    merged
        .characters
        .iter()
        .map(|(id, e)| SkinTemplate {
            id: id.clone(),
            spec: e.meta.get("spec").map(|s| resolve_character_spec(Some(s))),
        })
        .collect()
}

/// The engine's pet variants from the merged bundle (`setPetTemplates`).
pub fn pet_templates(merged: &Merged) -> [Vec<PetTemplate>; 3] {
    std::array::from_fn(|k| {
        merged.pets[k]
            .iter()
            .map(|e| {
                let spec = e.meta.get("spec").map(|s| resolve_character_spec(Some(s)));
                let fw = spec.as_ref().map_or(16, |s| s.frame_w.max(1));
                let columns = e
                    .png
                    .as_deref()
                    .and_then(|p| pa_api::art::sheet_png::read_png_header(p))
                    .map(|h| h.width / fw)
                    .filter(|c| *c > 0);
                PetTemplate {
                    name: e.meta.get("name").and_then(Value::as_str).map(str::to_owned),
                    spec,
                    columns,
                    pet_config: e.meta.get("petConfig").cloned(),
                }
            })
            .collect()
    })
}

/// `avatarSeedFrom`: one gallery skin as a fresh player avatar row — the sheet's bytes plus its
/// geometry (read from the PNG header, never by decoding), or a deep copy of legacy pixels.
pub fn avatar_seed_from(src: &ArtEntry) -> AssetRow {
    let Some(png) = &src.png else {
        return AssetRow {
            meta: src.meta.clone(),
            png: None,
        };
    };
    let frame = src
        .meta
        .get("spec")
        .and_then(|s| s.get("frame"))
        .cloned()
        .unwrap_or_else(|| json!({ "w": CHAR_FRAME.0, "h": CHAR_FRAME.1 }));
    let fh = frame.get("h").and_then(Value::as_i64).unwrap_or(CHAR_FRAME.1).max(1);
    let rows = pa_api::art::sheet_png::read_png_header(png)
        .map(|h| (i64::from(h.height) / fh).clamp(1, 4) as usize)
        .unwrap_or(3);
    let mut meta = src.meta.as_object().cloned().unwrap_or_default();
    meta.remove("png");
    meta.insert("frame".into(), frame);
    meta.insert("dirs".into(), json!(CHARACTER_DIRECTIONS[..rows]));
    AssetRow {
        meta: Value::Object(meta),
        png: Some(png.as_ref().clone()),
    }
}

/// `avatarMessage`: the avatar as a URL into `/art`, not as pixels.
pub fn avatar_message(sid: &str, row: &AssetRow) -> Value {
    let entry = ArtEntry {
        meta: row.meta.clone(),
        png: row.png.clone().map(Arc::new),
    };
    let e = with_art_url("character", sid, &entry, CHAR_FRAME);
    if e.get("url").is_some() {
        let mut m = e.as_object().cloned().unwrap_or_default();
        m.insert("type".into(), json!("playerAvatar"));
        m.insert("id".into(), json!(sid));
        Value::Object(m)
    } else {
        json!({ "type": "playerAvatar", "id": sid, "data": row.meta })
    }
}

fn api_spot(s: &PlayerSpot) -> ApiSpot {
    ApiSpot {
        col: i64::from(s.col),
        row: i64::from(s.row),
        dir: s.dir as u8,
        point_id: s.point_id.clone(),
        sit: s.sit,
        afk: s.afk,
    }
}

fn sim_spot(s: &ApiSpot) -> PlayerSpot {
    PlayerSpot {
        col: s.col.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        row: s.row.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        dir: Direction::from_u8(s.dir),
        point_id: s.point_id.clone(),
        sit: s.sit,
        afk: s.afk,
    }
}

/// The engine's random seed for a new zone.
fn seed() -> u64 {
    rand::random()
}

impl Zone {
    /// `onCreate`: the engine from the zone's map, the roster, the quotes, the brain, the pet
    /// filter, the per-user prefs; agents seeded from the registry for owners viewing this zone.
    pub fn new(
        api: &Arc<ApiState>,
        assets: &Arc<CatalogSet>,
        merged: &Merged,
        director: &AgentDirector,
        config: ZoneConfig,
        layout: Option<Layout>,
    ) -> Zone {
        let has_map = layout.is_some();
        let layout = layout.unwrap_or_else(|| {
            pa_sim::layout::layout_serializer::empty_zone_map(
                config.cols.unwrap_or(pa_sim::constants::DEFAULT_COLS as i64) as i32,
                config.rows.unwrap_or(pa_sim::constants::DEFAULT_ROWS as i64) as i32,
            )
        });
        let mut os = OfficeState::new(Some(layout), assets.sim.clone(), seed());
        os.provider_caps = ProviderCapabilities::new(&READING_TOOLS, &SUBAGENT_TOOL_NAMES);
        os.sprites.set_character_templates(skin_templates(merged));
        let [dogs, cats, birds] = pet_templates(merged);
        os.sprites.set_pet_templates(dogs, cats, birds);
        os.set_quotes(&pa_api::quotes::load_quotes(&api.app), None);
        os.use_pet_brain();
        for (name, skin) in api.app.char_prefs() {
            os.set_skin_pref(&name, &skin);
        }
        for (name, style) in api.app.warp_styles() {
            if let Some(s) = WarpStyleId::parse(&style) {
                os.set_warp_style_pref(&name, s);
            }
        }
        for (name, id) in api.app.helmets() {
            os.set_helmet_pref(&name, &id);
        }
        for (name, id) in api.app.kart_specs() {
            os.set_kart_pref(&name, &id);
        }
        let tick_hz = if os.race_track().is_some() {
            pa_race::constants::RACE_TICK_HZ
        } else {
            TICK_HZ
        };
        let mut z = Zone {
            id: config.id.clone(),
            config,
            os,
            has_map,
            clients: IndexMap::new(),
            work_statuses: HashMap::new(),
            voice_channels: HashMap::new(),
            records: RaceRecords::default(),
            spot_checkpoint_in: SPOT_CHECKPOINT_SEC,
            tv_refresh_in: TV_REFRESH_SEC,
            saved_spots: HashMap::new(),
            avatar_data: HashMap::new(),
            avatar_refs: HashMap::new(),
            chat_log: VecDeque::new(),
            meeting_rooms: IndexMap::new(),
            last_meeting_area: HashMap::new(),
            last_meeting_anchor: HashMap::new(),
            activity: HashMap::new(),
            hosted_agents: HashMap::new(),
            arcade: pa_api::arcade::ArcadeLobby::default(),
            layout_packed: Arc::new(Vec::new()),
            tv_screens: BTreeMap::new(),
            tick_errors: 0,
            tick_hz,
            accumulator: 0.0,
            presence_dirty: false,
        };
        z.apply_zone_pet_filter();
        z.pack_layout();
        for a in director.snapshot() {
            if director.zone_for_owner(&a.label) != z.id {
                continue;
            }
            z.hosted_agents.insert(a.id, a.label.clone());
            z.seed_agent(&a);
        }
        z.sync_tv_screens(api);
        z
    }

    /// The `layoutLoaded` payload, packed once per map (keyed on the rebuild, not per join).
    fn pack_layout(&mut self) {
        let json = serde_json::to_vec(self.os.get_layout()).unwrap_or_default();
        self.layout_packed = Arc::new(pa_world::pack(&json));
    }

    pub fn zone_loaded(&self) -> Out {
        Out::ZoneLoaded {
            zone: self.id.clone(),
            layout: self.layout_packed.clone(),
        }
    }

    // ── helpers ──────────────────────────────────────────────────────

    pub fn broadcast(&self, ctx: &mut Ctx, v: Value) {
        for sid in self.clients.keys() {
            ctx.out.push((*sid, Out::Event(v.clone())));
        }
    }

    pub fn player_of(&self, sid: Sid) -> Option<i32> {
        self.clients.get(&sid).and_then(|c| c.player)
    }

    pub fn sid_for_player(&self, id: i32) -> Option<Sid> {
        self.clients.iter().find(|(_, c)| c.player == Some(id)).map(|(s, _)| *s)
    }

    pub fn auth(&self, sid: Sid) -> Option<&AuthInfo> {
        self.clients.get(&sid).map(|c| &c.auth)
    }

    /// `chatNameFor`: the avatar's name, else the display name, else the id, else Guest.
    pub fn chat_name_for(&self, sid: Sid) -> String {
        let Some(c) = self.clients.get(&sid) else {
            return "Guest".into();
        };
        let ch = c.player.and_then(|id| self.os.get_character(id));
        let name = ch.and_then(|ch| ch.folder_name.clone()).unwrap_or_default();
        [name, c.auth.username.clone(), c.auth.user_id.clone()]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| "Guest".into())
    }

    /// `hasOtherSession`: the same account has this zone open in another session.
    pub fn has_other_session(&self, sid: Sid) -> bool {
        let Some(me) = self.clients.get(&sid) else { return false };
        if me.auth.user_id.is_empty() {
            return false;
        }
        self.clients
            .iter()
            .any(|(s, c)| *s != sid && c.auth.user_id == me.auth.user_id)
    }

    /// `logChat`: one cap and one place that trims it.
    pub fn log_chat(&mut self, from: &str, text: &str, at: f64, ambient: bool) {
        self.chat_log.push_back(ChatLine {
            from: from.to_owned(),
            text: text.to_owned(),
            at,
            ambient,
        });
        while self.chat_log.len() > CHAT_LOG_MAX {
            self.chat_log.pop_front();
        }
    }

    /// `actionAt`: the effective action of the placement anchored exactly here.
    pub fn action_at(&self, col: i32, row: i32) -> Option<Action> {
        let cat = self.os.catalog();
        let item = self
            .os
            .get_layout()
            .furniture
            .iter()
            .find(|f| f.col == col && f.row == row)?;
        let entry = entry_for(cat, item);
        effective_action(item, entry.as_ref()).cloned()
    }

    /// `applyZonePetFilter`: None = every active variant; a list = only those `<kind>_<variant>`.
    pub fn apply_zone_pet_filter(&mut self) {
        match &self.config.pets {
            None => self.os.set_pet_spawn_filter(Box::new(|_, _| true)),
            Some(list) => {
                let set: HashSet<String> = list.iter().cloned().collect();
                self.os.set_pet_spawn_filter(Box::new(move |kind: PetKind, v: u32| {
                    set.contains(&format!("{}_{v}", kind.as_str()))
                }));
            }
        }
    }

    /// `zoneListMessage`.
    pub fn zone_list_message(&self, api: &ApiState) -> Value {
        json!({ "type": "zoneList", "zones": api.zones.list(), "current": self.id })
    }

    pub fn broadcast_zone_list(&self, ctx: &mut Ctx) {
        let m = self.zone_list_message(ctx.api);
        self.broadcast(ctx, m);
    }

    /// `onlineUsersMessage`: everyone signed in, world-wide, sorted by name then id.
    pub fn online_users_message(api: &ApiState) -> Value {
        let mut users: Vec<Value> = api
            .presence
            .list()
            .into_iter()
            .map(|u| {
                let label = api
                    .zones
                    .get(&u.zone)
                    .map(|z| z.label)
                    .unwrap_or_else(|| u.zone.clone());
                let is_admin = api.users.get(&u.user_id).is_some_and(|r| r.is_admin);
                json!({ "userId": u.user_id, "name": u.name, "zone": u.zone, "zoneLabel": label,
                        "isAdmin": is_admin, "voice": u.voice })
            })
            .collect();
        users.sort_by(|a, b| {
            let s = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_owned();
            s(a, "name")
                .cmp(&s(b, "name"))
                .then(s(a, "userId").cmp(&s(b, "userId")))
        });
        json!({ "type": "onlineUsers", "users": users })
    }

    pub fn broadcast_online_users(&self, ctx: &mut Ctx) {
        let msg = Self::online_users_message(ctx.api);
        for (sid, c) in &self.clients {
            if !c.auth.user_id.is_empty() {
                ctx.out.push((*sid, Out::Event(msg.clone())));
            }
        }
    }

    // ── agents ───────────────────────────────────────────────────────

    /// `seedAgent`: replay one registry agent's full current state (status 'waiting' implicit,
    /// so seeding never fires a "done" chime).
    pub fn seed_agent(&mut self, a: &AgentInfo) {
        let apply = |z: &mut Zone, ev: AgentEvent| pa_sim::apply_event::apply_event(&mut z.os, &ev, &mut z.activity);
        apply(
            self,
            AgentEvent::Created {
                id: a.id,
                label: Some(a.label.clone()),
                is_external: None,
            },
        );
        if !a.team_name.is_empty() || !a.agent_name.is_empty() || a.is_team_lead || a.lead_id.is_some() {
            apply(
                self,
                AgentEvent::Team {
                    id: a.id,
                    team_name: Some(a.team_name.clone()),
                    agent_name: Some(a.agent_name.clone()),
                    is_team_lead: Some(a.is_team_lead),
                    lead_agent_id: a.lead_id,
                },
            );
        }
        for (tool_id, (status, tool_name)) in &a.active_tools {
            apply(
                self,
                AgentEvent::ToolStart {
                    id: a.id,
                    tool_id: tool_id.clone(),
                    status: status.clone(),
                    tool_name: tool_name.clone(),
                },
            );
        }
        if a.active {
            apply(
                self,
                AgentEvent::Status {
                    id: a.id,
                    status: AgentStatus::Active,
                },
            );
        }
        if a.permission {
            apply(self, AgentEvent::Permission { id: a.id });
        }
        if a.input_tokens != 0.0 || a.output_tokens != 0.0 {
            apply(
                self,
                AgentEvent::Tokens {
                    id: a.id,
                    input_tokens: a.input_tokens,
                    output_tokens: a.output_tokens,
                },
            );
        }
    }

    /// `onEvent`: only agents this zone hosts; 'created' is taken iff we host its owner.
    pub fn on_agent_event(&mut self, ev: &AgentEvent, director: &AgentDirector) {
        if let AgentEvent::Created { id, label, .. } = ev {
            let owner = label.clone().unwrap_or_default();
            if director.zone_for_owner(&owner) != self.id {
                return;
            }
            self.hosted_agents.insert(*id, owner);
            pa_sim::apply_event::apply_event(&mut self.os, ev, &mut self.activity);
            return;
        }
        if !self.hosted_agents.contains_key(&ev.id()) {
            return;
        }
        pa_sim::apply_event::apply_event(&mut self.os, ev, &mut self.activity);
        if let AgentEvent::Removed { id } = ev {
            self.hosted_agents.remove(id);
        }
    }

    /// `onReroute`: the zone the owner left drops their agents, the one they entered seeds them.
    pub fn on_reroute(&mut self, owner: &str, director: &AgentDirector) {
        if director.zone_for_owner(owner) != self.id {
            let mine: Vec<i32> = self
                .hosted_agents
                .iter()
                .filter(|(_, o)| o.as_str() == owner)
                .map(|(id, _)| *id)
                .collect();
            for id in mine {
                self.hosted_agents.remove(&id);
                pa_sim::apply_event::apply_event(&mut self.os, &AgentEvent::Removed { id }, &mut self.activity);
            }
            return;
        }
        for a in director.snapshot() {
            if a.label == owner && !self.hosted_agents.contains_key(&a.id) {
                self.hosted_agents.insert(a.id, a.label.clone());
                self.seed_agent(&a);
            }
        }
    }

    // ── join / leave ─────────────────────────────────────────────────

    /// `onJoin`, in the TypeScript's order.
    pub fn join(&mut self, ctx: &mut Ctx, sid: Sid, auth: AuthInfo, arrive: bool) {
        self.clients.insert(
            sid,
            ZClient {
                auth: auth.clone(),
                player: None,
                last_chat_at: 0.0,
            },
        );
        ctx.send(
            sid,
            json!({ "type": "providerCapabilities", "readingTools": READING_TOOLS, "subagentToolNames": SUBAGENT_TOOL_NAMES }),
        );
        ctx.send(sid, ctx.merged.character_sprites_loaded());
        ctx.send(sid, ctx.merged.pet_sprites_loaded());
        ctx.out.push((sid, Out::Catalog(ctx.assets.packed.clone())));
        ctx.out.push((sid, self.zone_loaded()));
        ctx.send(sid, self.zone_list_message(ctx.api));
        let history: Vec<Value> = self.chat_log.iter().map(ChatLine::json).collect();
        ctx.send(sid, json!({ "type": "chatHistory", "messages": history }));
        let keys: Vec<String> = self.meeting_rooms.keys().cloned().collect();
        for key in keys {
            let m = self.meeting_room_members_msg(&key);
            ctx.send(sid, m);
        }

        let AuthInfo {
            user_id,
            username,
            is_admin,
            role,
        } = auth;
        // This user is now viewing this zone, so their agents live here (the world forwards the
        // reroute to every zone).
        if let Some((owner, _)) = ctx.director.set_owner_zone(&user_id, &self.id) {
            self.on_reroute(&owner, ctx.director);
            ctx.requests.push(Request::Reroute { owner });
        }
        if !user_id.is_empty() {
            let name = if username.is_empty() { &user_id } else { &username };
            ctx.api.presence.join(&ctx.api.bus, &user_id, &self.id, name);
            ctx.send(sid, Self::online_users_message(ctx.api));
        }
        let character_skin = if user_id.is_empty() {
            None
        } else {
            ctx.api.app.char_pref(&user_id)
        };

        // Every owned avatar already here, so the joiner can draw who is standing in this zone.
        let mut known: Vec<(&String, &AssetRow)> = self.avatar_data.iter().collect();
        known.sort_by(|a, b| a.0.cmp(b.0));
        let msgs: Vec<Value> = known.iter().map(|(s, r)| avatar_message(s, r)).collect();
        for m in msgs {
            ctx.send(sid, m);
        }

        let mut player_skin: Option<String> = None;
        if !user_id.is_empty() {
            let data = self.ensure_player_avatar(ctx, &user_id);
            let skin = player_avatar_skin_id(&user_id);
            player_skin = Some(skin.clone());
            *self.avatar_refs.entry(skin.clone()).or_insert(0) += 1;
            let msg = avatar_message(&skin, &data);
            self.avatar_data.insert(skin, data);
            self.broadcast(ctx, msg);
        }
        let resume = if !arrive && !user_id.is_empty() {
            ctx.api.app.player_spot(&user_id, &self.id).map(|s| sim_spot(&s))
        } else {
            None
        };
        let zone_arrive = self
            .config
            .arrive
            .as_ref()
            .map(|a| Tile::new(a.col as i32, a.row as i32));
        let spawn_at = if arrive {
            zone_arrive
        } else {
            resume.as_ref().map(|s| Tile::new(s.col, s.row)).or(zone_arrive)
        };
        let display = if username.is_empty() {
            user_id.clone()
        } else {
            username.clone()
        };
        let player_id = self.os.add_player(
            player_skin.as_deref(),
            Some(display.as_str()).filter(|s| !s.is_empty()),
            spawn_at,
            Some(user_id.as_str()).filter(|s| !s.is_empty()),
        );
        if let Some(r) = &resume {
            self.os.resume_player(player_id, r);
        }
        if let Some(c) = self.clients.get_mut(&sid) {
            c.player = Some(player_id);
        }
        if !user_id.is_empty() && !self.has_other_session(sid) {
            let text = format!("{} entered the zone.", self.chat_name_for(sid));
            self.broadcast(ctx, json!({ "type": "system", "text": text }));
        }
        let agent_token = ctx.api.users.get(&user_id).map(|u| u.agent_token).unwrap_or_default();
        let zone_admin = !user_id.is_empty() && ctx.api.zones.is_zone_admin(&self.id, &user_id);
        ctx.send(
            sid,
            json!({
                "type": "viewerIdentity",
                "userId": user_id,
                "username": username,
                "isAdmin": is_admin,
                "role": role,
                "zoneAdmin": zone_admin,
                "agentToken": agent_token,
                "characterSkin": character_skin,
                "playerSkin": player_skin,
                "playerId": player_id,
                "version": ctx.version,
                "protocol": pa_proto::PROTOCOL_ID as i64,
            }),
        );
        let vs = ctx.api.app.viewer_settings(&user_id);
        let warp = ctx
            .api
            .app
            .warp_style(&user_id)
            .unwrap_or_else(|| pa_sim::effects::DEFAULT_WARP_STYLE.as_str().to_owned());
        let mut settings = serde_json::to_value(&vs).unwrap_or_else(|_| json!({}));
        if let Value::Object(m) = &mut settings {
            m.insert("type".into(), json!("settingsLoaded"));
            m.insert("warpStyle".into(), json!(warp));
            m.insert("helmet".into(), json!(ctx.api.app.helmet(&user_id)));
            m.insert("kartSpec".into(), json!(ctx.api.app.kart_spec(&user_id)));
        }
        ctx.send(sid, settings);
    }

    /// `ensurePlayerAvatar`: the stored row, seeded from the old gallery pin or the first skin the
    /// first time this account arrives.
    fn ensure_player_avatar(&mut self, ctx: &mut Ctx, user_id: &str) -> AssetRow {
        if let Some(row) = ctx.api.app.asset_row(PLAYER_AVATAR, user_id) {
            return row;
        }
        let old_pin = ctx.api.app.player_pref(user_id);
        let src = old_pin
            .and_then(|p| ctx.merged.character(&p).cloned())
            .or_else(|| ctx.merged.characters.first().map(|(_, e)| e.clone()));
        let Some(src) = src else {
            return AssetRow {
                meta: json!({}),
                png: None,
            };
        };
        let row = avatar_seed_from(&src);
        if let Err(e) = ctx.api.app.save_asset(PLAYER_AVATAR, user_id, &row) {
            bevy::log::warn!("[zone {}] seed avatar for {user_id}: {e}", self.id);
        }
        row
    }

    /// `onLeave`: save the spot, announce, release the pawn, the calls, the avatar.
    pub fn leave(&mut self, ctx: &mut Ctx, sid: Sid) {
        for (to, msg) in self.arcade.leave(&sid.to_string()) {
            if let Ok(s) = to.parse::<Sid>() {
                ctx.send(s, msg);
            }
        }
        let Some(client) = self.clients.get(&sid).cloned() else {
            return;
        };
        let user_id = client.auth.user_id.clone();
        if !user_id.is_empty() {
            ctx.api.presence.leave(&ctx.api.bus, &user_id);
        }
        let other = self.has_other_session(sid);
        let name = self.chat_name_for(sid);
        if let Some(pid) = client.player
            && !user_id.is_empty()
        {
            self.save_spot(ctx.api, &user_id, pid);
        }
        // Gone from the room before anything is announced: the leaver is not told it left.
        self.clients.shift_remove(&sid);
        if let Some(pid) = client.player {
            if !user_id.is_empty() && !other {
                self.broadcast(
                    ctx,
                    json!({ "type": "system", "text": format!("{name} left the zone.") }),
                );
            }
            // The session is gone from `clients`, so the call registry is told by account here.
            for k in self
                .meeting_rooms
                .iter()
                .filter(|(_, s)| s.contains(&pid))
                .map(|(k, _)| k.clone())
                .collect::<Vec<_>>()
            {
                if !user_id.is_empty() {
                    ctx.api.meetings.leave(&self.call_id(&k), &user_id);
                }
            }
            self.release_player(ctx, pid);
        }
        if !user_id.is_empty() {
            let skin = player_avatar_skin_id(&user_id);
            let n = self.avatar_refs.get(&skin).copied().unwrap_or(1).saturating_sub(1);
            if n > 0 {
                self.avatar_refs.insert(skin, n);
            } else {
                self.avatar_refs.remove(&skin);
                self.avatar_data.remove(&skin);
                self.broadcast(ctx, json!({ "type": "playerAvatarGone", "id": skin }));
            }
        }
        if !user_id.is_empty() && !other {
            self.saved_spots.remove(&format!("{user_id}|{}", self.id));
        }
    }

    /// The pawn goes: out of every call, out of the world, its self-reports forgotten.
    pub fn release_player(&mut self, ctx: &mut Ctx, pid: i32) {
        self.leave_all_meeting_rooms(ctx, pid);
        self.os.remove_player(pid);
        self.work_statuses.remove(&pid);
        self.voice_channels.remove(&pid);
        for c in self.clients.values_mut() {
            if c.player == Some(pid) {
                c.player = None;
            }
        }
    }

    /// `saveSpot`: skipped when nothing changed since the last write.
    fn save_spot(&mut self, api: &ApiState, user_id: &str, pid: i32) {
        let Some(spot) = self.os.player_spot(pid) else { return };
        let spot = api_spot(&spot);
        let key = format!("{user_id}|{}", self.id);
        let encoded = serde_json::to_string(&spot).unwrap_or_default();
        if self.saved_spots.get(&key) == Some(&encoded) {
            return;
        }
        self.saved_spots.insert(key, encoded);
        api.app.set_player_spot(user_id, &self.id, &spot);
    }

    // ── meeting calls ────────────────────────────────────────────────

    /// `tileMeetingRoom`: the call a meeting-area tile belongs to (key, own anchor).
    pub fn tile_meeting_room(&self, col: i32, row: i32) -> Option<(String, (i32, i32))> {
        let found = self.os.meeting_area_at(col, row)?;
        let key = if found.slug.is_empty() {
            meeting_room_key("tile", found.anchor.0, found.anchor.1)
        } else {
            named_meeting_key(&found.slug, found.video)
        };
        Some((key, found.anchor))
    }

    /// `videoForMeetingRoomKey`.
    pub fn video_for_meeting_room_key(&self, key: &str) -> bool {
        if let Some((_, video)) = parse_named_meeting_key(key) {
            return video;
        }
        let Some((source, col, row)) = parse_meeting_room_key(key) else {
            return true;
        };
        let action = if source == "furniture" {
            self.action_at(col, row)
        } else {
            let l = self.os.get_layout();
            if !l.in_bounds(col, row) {
                None
            } else {
                l.tile_actions
                    .as_ref()
                    .and_then(|a| a.get((row * l.cols + col) as usize).cloned().flatten())
            }
        };
        match action {
            Some(Action::MeetingRoom { video, .. }) => video,
            _ => true,
        }
    }

    /// `addressForMeetingKey`: where a named call is addressed (its canonical anchor).
    fn address_for_meeting_key(&self, key: &str) -> Option<(&'static str, i32, i32)> {
        let (slug, video) = parse_named_meeting_key(key)?;
        let (c, r) = self.os.meeting_canonical_anchor(&slug, video)?;
        Some(("tile", c, r))
    }

    /// `meetingRoomMembersMsg`.
    pub fn meeting_room_members_msg(&self, key: &str) -> Value {
        let empty = IndexSet::new();
        let ids = self.meeting_rooms.get(key).unwrap_or(&empty);
        let members: Vec<Value> = ids
            .iter()
            .map(|id| {
                let name = self
                    .os
                    .get_character(*id)
                    .and_then(|c| c.folder_name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "Guest".into());
                match self.last_meeting_anchor.get(id) {
                    Some((c, r)) => json!({ "id": id, "name": name, "col": c, "row": r }),
                    None => json!({ "id": id, "name": name }),
                }
            })
            .collect();
        let address = parse_meeting_room_key(key).or_else(|| self.address_for_meeting_key(key));
        json!({
            "type": "meetingRoomMembers",
            "source": address.map_or("furniture", |a| a.0),
            "col": address.map_or(0, |a| a.1),
            "row": address.map_or(0, |a| a.2),
            "video": self.video_for_meeting_room_key(key),
            "members": members,
        })
    }

    /// The account behind a player avatar, for the call registry the LiveKit token reads.
    fn user_of_player(&self, pid: i32) -> Option<String> {
        self.clients
            .values()
            .find(|c| c.player == Some(pid))
            .map(|c| c.auth.user_id.clone())
            .filter(|u| !u.is_empty())
    }

    /// The call id in the process-wide registry: zones share one process, keys are per zone.
    pub fn call_id(&self, key: &str) -> String {
        format!("{}|{key}", self.id)
    }

    pub fn join_meeting_room(&mut self, ctx: &mut Ctx, pid: i32, key: &str) {
        self.meeting_rooms.entry(key.to_owned()).or_default().insert(pid);
        if let Some(u) = self.user_of_player(pid) {
            ctx.api.meetings.join(&self.call_id(key), &u);
        }
        let m = self.meeting_room_members_msg(key);
        self.broadcast(ctx, m);
    }

    /// `leaveMeetingRoom`.
    pub fn leave_meeting_room(&mut self, ctx: &mut Ctx, pid: i32, key: &str) {
        let Some(set) = self.meeting_rooms.get_mut(key) else {
            return;
        };
        if !set.shift_remove(&pid) {
            return;
        }
        if set.is_empty() {
            self.meeting_rooms.shift_remove(key);
        }
        if let Some(u) = self.user_of_player(pid) {
            // Another session of the same account may still stand in this call.
            let still = self.meeting_rooms.get(key).is_some_and(|s| {
                s.iter()
                    .any(|other| self.user_of_player(*other).as_deref() == Some(u.as_str()))
            });
            if !still {
                ctx.api.meetings.leave(&self.call_id(key), &u);
            }
        }
        let m = self.meeting_room_members_msg(key);
        self.broadcast(ctx, m);
    }

    /// `leaveAllMeetingRooms`.
    pub fn leave_all_meeting_rooms(&mut self, ctx: &mut Ctx, pid: i32) {
        let keys: Vec<String> = self.meeting_rooms.keys().cloned().collect();
        for k in keys {
            self.leave_meeting_room(ctx, pid, &k);
        }
        self.last_meeting_area.remove(&pid);
        self.last_meeting_anchor.remove(&pid);
    }

    /// `updateMeetingRoomMembership`: standing on the tile IS the membership.
    fn update_meeting_room_membership(&mut self, ctx: &mut Ctx, pid: i32, col: i32, row: i32) {
        let room = self.tile_meeting_room(col, row);
        let new_key = room.as_ref().map(|r| r.0.clone());
        match &room {
            Some((_, anchor)) => {
                self.last_meeting_anchor.insert(pid, *anchor);
            }
            None => {
                self.last_meeting_anchor.remove(&pid);
            }
        }
        let old_key = self.last_meeting_area.get(&pid).cloned();
        if new_key == old_key {
            return;
        }
        if let Some(old) = old_key {
            self.leave_meeting_room(ctx, pid, &old);
        }
        match new_key {
            Some(k) => {
                self.last_meeting_area.insert(pid, k.clone());
                self.join_meeting_room(ctx, pid, &k);
            }
            None => {
                self.last_meeting_area.remove(&pid);
            }
        }
    }

    // ── messages for kiosks ──────────────────────────────────────────

    /// `seasonMessage`.
    pub fn season_message(&self, api: &ApiState) -> Value {
        let named = |r: &pa_api::scores::StandingRow| -> Value {
            let name = api
                .users
                .get(&r.user_id)
                .map(|u| u.display_name().to_owned())
                .unwrap_or_else(|| r.user_id.clone());
            let mut v = serde_json::to_value(r).unwrap_or_else(|_| json!({}));
            v["name"] = json!(name);
            v["tracks"] = json!(pa_api::scores::tracks_raced(&api.db, &r.user_id));
            v
        };
        json!({
            "type": "raceSeason",
            "zone": self.id,
            "label": self.config.label,
            "rows": pa_api::scores::season_table(&api.db, &self.id).iter().map(named).collect::<Vec<_>>(),
            "championship": pa_api::scores::championship_table(&api.db).iter().map(named).collect::<Vec<_>>(),
        })
    }

    /// `raceRecordsMessage`.
    pub fn race_records_message(&self, api: &ApiState) -> Value {
        let rows: Vec<Value> = pa_api::scores::all_race_records(&api.db, &self.id)
            .into_iter()
            .map(|r| json!({ "laps": r.laps, "lapMs": r.lap_ms, "lapBy": r.lap_by, "raceMs": r.race_ms, "raceBy": r.race_by }))
            .collect();
        json!({ "type": "raceRecords", "zone": self.id, "label": self.config.label, "rows": rows })
    }

    /// `petScoresMessage`.
    pub fn pet_scores_message(&self, api: &ApiState, merged: &Merged) -> Value {
        let rows: Vec<Value> = pa_api::scores::pet_table(&api.db, &self.id)
            .into_iter()
            .map(|r| json!({ "pet": r.pet, "name": merged.pet_display_name(&r.pet), "wins": r.wins, "losses": r.losses }))
            .collect();
        json!({ "type": "petScores", "zone": self.id, "rows": rows })
    }

    // ── the map ──────────────────────────────────────────────────────

    /// `applyZoneMap`: rebuild from the (re-pushed) map and push it to everyone here.
    pub fn apply_zone_map(&mut self, ctx: &mut Ctx, layout: Option<Layout>) {
        self.has_map = layout.is_some();
        if let Some(l) = layout {
            self.os.rebuild_from_layout(l, None);
        }
        self.pack_layout();
        let out = self.zone_loaded();
        for sid in self.clients.keys() {
            ctx.out.push((*sid, out.clone()));
        }
        self.sync_tv_screens(ctx.api);
    }

    /// `tvScreenKeys`: the anchor tiles of every television on the current map.
    pub fn tv_screen_keys(&self) -> HashSet<String> {
        let cat = self.os.catalog();
        self.os
            .layout
            .furniture
            .iter()
            .filter(|f| {
                let e = entry_for(cat, f);
                matches!(effective_action(f, e.as_ref()), Some(Action::TvScreen { .. }))
            })
            .map(|f| tv_screen_key(f.col, f.row))
            .collect()
    }

    fn set_tv_screen_state(&mut self, s: &pa_api::tv::store::TvScreen) {
        let src = pa_api::tv::tv_screen_src(&self.id, &s.key, &s.hash);
        if self.tv_screens.get(&s.key).is_some_and(|t| t.src == src) {
            return;
        }
        self.tv_screens.insert(
            s.key.clone(),
            pa_proto::TvScreen {
                src,
                frame_w: s.frame_w.clamp(0, 65535) as u16,
                frame_h: s.frame_h.clamp(0, 65535) as u16,
                delays: s.delays.iter().map(|d| (*d).clamp(0, 65535) as u16).collect(),
            },
        );
    }

    /// `syncTvScreens`: the synced set says what the store says, for the televisions this map
    /// has; a stored picture whose television is gone is DELETED (when the zone has a map).
    pub fn sync_tv_screens(&mut self, api: &ApiState) {
        let here = self.tv_screen_keys();
        let stored = pa_api::tv::store::list(&api.db, &self.id);
        if self.has_map {
            for s in &stored {
                if !here.contains(&s.key) {
                    pa_api::tv::store::clear(&api.db, &self.id, &s.key);
                }
            }
        }
        self.show_tv_screens(&stored, &here);
    }

    /// The synced set becomes what `stored` says, for the televisions in `here`.
    fn show_tv_screens(&mut self, stored: &[pa_api::tv::store::TvScreen], here: &HashSet<String>) {
        let kept: Vec<&pa_api::tv::store::TvScreen> = stored.iter().filter(|s| here.contains(&s.key)).collect();
        let keep: HashSet<&str> = kept.iter().map(|s| s.key.as_str()).collect();
        self.tv_screens.retain(|k, _| keep.contains(k.as_str()));
        for s in kept {
            self.set_tv_screen_state(s);
        }
    }

    /// Every `TV_REFRESH_SEC`: what the store says now, in case another process changed it. It
    /// only READS — deleting the picture of a television this map lacks stays with
    /// `sync_tv_screens`, on a map change, and is not repeated every few seconds against a file
    /// somebody else is writing. A read that fails changes nothing.
    fn refresh_tv_screens(&mut self, api: &ApiState, dt: f64) {
        self.tv_refresh_in -= dt;
        if self.tv_refresh_in > 0.0 {
            return;
        }
        self.tv_refresh_in = TV_REFRESH_SEC;
        let here = self.tv_screen_keys();
        if here.is_empty() && self.tv_screens.is_empty() {
            return;
        }
        if let Some(stored) = pa_api::tv::store::try_list(&api.db, &self.id) {
            self.show_tv_screens(&stored, &here);
        }
    }

    /// `onTvScreenChanged`.
    pub fn on_tv_screen_changed(&mut self, api: &ApiState, screen: &str) {
        if !self.tv_screen_keys().contains(screen) {
            return;
        }
        match pa_api::tv::store::get(&api.db, &self.id, screen) {
            Some(s) => self.set_tv_screen_state(&s),
            None => {
                self.tv_screens.remove(screen);
            }
        }
    }

    /// `onAvatarChanged`: only where that player stands.
    pub fn on_avatar_changed(&mut self, ctx: &mut Ctx, user_id: &str) {
        let sid = player_avatar_skin_id(user_id);
        if !self.avatar_data.contains_key(&sid) {
            return;
        }
        let Some(row) = ctx.api.app.asset_row(PLAYER_AVATAR, user_id) else {
            return;
        };
        let msg = avatar_message(&sid, &row);
        self.avatar_data.insert(sid, row);
        self.broadcast(ctx, msg);
    }

    /// `reapplyAsset`: the merged roster or the catalog changed — re-apply and rebroadcast.
    pub fn reapply_asset(&mut self, ctx: &mut Ctx, asset_type: &str) {
        match asset_type {
            "character" => {
                self.os.sprites.set_character_templates(skin_templates(&ctx.merged));
                let valid: HashSet<String> = ctx.merged.characters.iter().map(|(id, _)| id.clone()).collect();
                for name in self.os.drop_invalid_skins(&valid) {
                    ctx.api.app.clear_char_pref(&name);
                }
                let m = ctx.merged.character_sprites_loaded();
                self.broadcast(ctx, m);
            }
            "pet" => {
                let [dogs, cats, birds] = pet_templates(&ctx.merged);
                self.os.sprites.set_pet_templates(dogs, cats, birds);
                let m = ctx.merged.pet_sprites_loaded();
                self.broadcast(ctx, m);
            }
            "furniture" => {
                // Footprints and seats may have changed: the catalog swap rebuilds the world.
                self.os.set_catalog(ctx.assets.sim.clone());
                self.sync_tv_screens(ctx.api);
                for sid in self.clients.keys() {
                    ctx.out.push((*sid, Out::Catalog(ctx.assets.packed.clone())));
                }
            }
            _ => {}
        }
    }

    // ── the tick ─────────────────────────────────────────────────────

    /// `tick`: one step that may not take the process with it — a panic is caught, counted and
    /// logged (the first with its message, then every hundredth), and the world keeps running.
    pub fn tick(&mut self, ctx: &mut Ctx, dt: f64) {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.tick_once(ctx, dt)));
        if let Err(e) = r {
            self.tick_errors += 1;
            let msg = e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_else(|| "panic".into());
            if self.tick_errors == 1 {
                bevy::log::error!("[zone {}] tick failed — the world keeps running: {msg}", self.id);
            } else if self.tick_errors.is_multiple_of(100) {
                bevy::log::error!("[zone {}] tick has failed {} times: {msg}", self.id, self.tick_errors);
            }
        }
    }

    /// `tickOnce`: simulate, then drain what the engine announced (the replicated state is
    /// mirrored by the Bevy layer after this returns).
    fn tick_once(&mut self, ctx: &mut Ctx, dt: f64) {
        if self.clients.is_empty() {
            // Nobody to show a television to; the first tick with a viewer reads them afresh.
            self.tv_refresh_in = 0.0;
            return;
        }
        self.os.update(dt.min(0.1), ctx.now_ms);
        self.handle_action_arrivals(ctx);
        self.handle_spoken_lines(ctx);
        self.update_memberships(ctx);
        self.announce_race(ctx);
        for r in self.os.take_scuffle_results() {
            pa_api::scores::record_scuffle(&ctx.api.db, &self.id, &r.winner, &r.loser);
        }
        self.checkpoint_spots(ctx.api, dt);
        self.refresh_tv_screens(ctx.api, dt);
    }

    /// The meeting-area half of `syncCharacters`: every HUMAN pawn's tile, every tick.
    fn update_memberships(&mut self, ctx: &mut Ctx) {
        let humans: Vec<(i32, i32, i32)> = self
            .os
            .get_characters()
            .filter(|c| c.controller == pa_sim::types::ControllerKind::Human)
            .map(|c| (c.id, c.tile_col, c.tile_row))
            .collect();
        for (id, c, r) in humans {
            self.update_meeting_room_membership(ctx, id, c, r);
        }
    }

    /// `checkpointSpots`.
    fn checkpoint_spots(&mut self, api: &ApiState, dt: f64) {
        self.spot_checkpoint_in -= dt;
        if self.spot_checkpoint_in > 0.0 {
            return;
        }
        self.spot_checkpoint_in = SPOT_CHECKPOINT_SEC;
        self.save_all_spots(api);
    }

    /// Every connected player's spot, now (shutdown). Returns how many were written.
    pub fn save_all_spots(&mut self, api: &ApiState) -> usize {
        let list: Vec<(String, i32)> = self
            .clients
            .values()
            .filter_map(|c| Some((c.auth.user_id.clone(), c.player?)))
            .filter(|(u, _)| !u.is_empty())
            .collect();
        let n = list.len();
        for (u, pid) in list {
            self.save_spot(api, &u, pid);
        }
        n
    }

    /// `handleActionArrivals`.
    fn handle_action_arrivals(&mut self, ctx: &mut Ctx) {
        for a in self.os.take_pending_action_arrivals() {
            let (id, col, row) = (a.id, a.col, a.row);
            match &a.action {
                Action::MeetingRoom { .. } => {
                    let key = meeting_room_key("furniture", col, row);
                    self.join_meeting_room(ctx, id, &key);
                }
                Action::RaceRecords => {
                    if let Some(sid) = self.sid_for_player(id) {
                        let m = self.race_records_message(ctx.api);
                        ctx.send(sid, m);
                        let m = self.season_message(ctx.api);
                        ctx.send(sid, m);
                    }
                }
                Action::PetScores => {
                    if let Some(sid) = self.sid_for_player(id) {
                        let m = self.pet_scores_message(ctx.api, &ctx.merged);
                        ctx.send(sid, m);
                    }
                }
                Action::Toggle => self.os.toggle_furniture(col, row),
                other => {
                    let Some(sid) = self.sid_for_player(id) else { continue };
                    match other {
                        Action::TvScreen { .. } => {
                            let user = self.auth(sid).map(|a| a.user_id.clone()).unwrap_or_default();
                            if user.is_empty() {
                                continue;
                            }
                            let screen = tv_screen_key(col, row);
                            let ticket = ctx.api.tv_tickets.issue(&user, &self.id, &screen);
                            let showing = self.tv_screens.contains_key(&screen);
                            ctx.send(
                                sid,
                                json!({ "type": "tvScreenReady", "ticket": ticket, "showing": showing }),
                            );
                        }
                        Action::Portal => {
                            let zones: Vec<Value> = ctx
                                .api
                                .zones
                                .list()
                                .into_iter()
                                .filter(|z| z.id != self.id)
                                .map(|z| json!({ "id": z.id, "label": z.label }))
                                .collect();
                            if !zones.is_empty() {
                                ctx.send(sid, json!({ "type": "portalOptions", "zones": zones }));
                            }
                        }
                        _ => {
                            let mut m =
                                json!({ "type": "actionReady", "kind": action_kind(other), "col": col, "row": row });
                            if let Action::Iframe { url } = other {
                                m["url"] = json!(url);
                            }
                            ctx.send(sid, m);
                        }
                    }
                }
            }
        }
    }

    /// `handleSpokenLines`: a bubble is a moment, broadcast; kept in the log for joiners.
    fn handle_spoken_lines(&mut self, ctx: &mut Ctx) {
        let at = ctx.now_ms;
        for l in self.os.take_spoken_lines() {
            self.broadcast(
                ctx,
                json!({ "type": "furnitureSay", "col": l.col, "row": l.row, "text": l.text, "from": l.from }),
            );
            self.log_chat(&l.from, &l.text, at, true);
        }
    }

    /// `freshWorkStatus`: '' once it has gone stale.
    pub fn fresh_work_status(&mut self, id: i32, now_ms: f64) -> String {
        match self.work_statuses.get(&id) {
            None => String::new(),
            Some((_, at)) if now_ms - at > WORK_STATUS_TTL_MS => {
                self.work_statuses.remove(&id);
                String::new()
            }
            Some((s, _)) => s.clone(),
        }
    }

    /// `userIdDriving`: the account behind a car, '' for a computer driver or nobody.
    fn user_id_driving(&self, kart_id: i32) -> String {
        for c in self.clients.values() {
            if let Some(pid) = c.player
                && self.os.kart_of(pid).is_some_and(|k| k.id == kart_id)
            {
                return c.auth.user_id.clone();
            }
        }
        String::new()
    }

    /// `startConfiguredRace`: one place, so records are measured per lap count.
    pub fn start_configured_race(&mut self, ctx: &mut Ctx, sid: Sid, who: &str) -> bool {
        let setup = self.os.race_setup();
        let sprint = self.os.race_track().is_some_and(|t| t.sprint);
        let laps = if sprint { 1 } else { setup.laps };
        self.records = pa_api::scores::race_records(&ctx.api.db, &self.id, i64::from(laps));
        let records = pa_race::race_state::RaceRecords {
            lap_ms: self.records.lap_ms as f64,
            race_ms: self.records.race_ms as f64,
        };
        if !self.os.start_race(Some(setup.difficulty), records) {
            ctx.system(sid, "Nobody is in a kart — get in one first (E).");
            return false;
        }
        let mut text = format!(
            "{who} started a {} race — {}",
            setup.difficulty.as_str(),
            if sprint {
                "one run to the line".to_owned()
            } else {
                format!("{laps} laps")
            }
        );
        if setup.bots > 0 {
            text.push_str(&format!(
                ", {} computer driver{}",
                setup.bots,
                if setup.bots == 1 { "" } else { "s" }
            ));
        } else {
            text.push_str(", nobody else");
        }
        if self.records.race_ms != 0 {
            text.push_str(&format!(
                ", record {} by {}",
                pa_race::race_state::race_clock(self.records.race_ms as f64),
                self.records.race_by
            ));
        }
        text.push('!');
        self.broadcast(ctx, json!({ "type": "system", "text": text }));
        true
    }

    /// `announceRace`: notices into chat lines, records into the database (offered — SQL decides).
    fn announce_race(&mut self, ctx: &mut Ctx) {
        let notices = self.os.take_race_notices();
        if notices.is_empty() {
            return;
        }
        let mut scored: Vec<String> = Vec::new();
        let laps = i64::from(self.os.race_info().laps);
        let sprint = self.os.race_track().is_some_and(|t| t.sprint);
        for n in notices {
            let who = if n.kart_id != 0 {
                let d = self.os.kart_driver_name(n.kart_id);
                if d.is_empty() { "a driver".to_owned() } else { d }
            } else {
                String::new()
            };
            let t = pa_race::race_state::race_clock(n.ms);
            match n.kind {
                RaceNoticeKind::FinalLap => {
                    let text = if sprint {
                        "🏁 Final stretch!"
                    } else {
                        "🏁 Final lap!"
                    };
                    self.broadcast(ctx, json!({ "type": "system", "text": text }));
                }
                RaceNoticeKind::LapRecord => {
                    if pa_api::scores::offer_record(&ctx.api.db, &self.id, laps, "lap", n.ms, &who) {
                        self.records = pa_api::scores::race_records(&ctx.api.db, &self.id, laps);
                        self.broadcast(
                            ctx,
                            json!({ "type": "system", "text": format!("⏱ {who} set a new lap record: {t}") }),
                        );
                    }
                }
                RaceNoticeKind::RaceRecord => {
                    if pa_api::scores::offer_record(&ctx.api.db, &self.id, laps, "race", n.ms, &who) {
                        self.records = pa_api::scores::race_records(&ctx.api.db, &self.id, laps);
                        self.broadcast(
                            ctx,
                            json!({ "type": "system", "text": format!("🏆 {who} set a new race record: {t}") }),
                        );
                    }
                }
                RaceNoticeKind::Won | RaceNoticeKind::Finished => {
                    let user = self.user_id_driving(n.kart_id);
                    if !user.is_empty() {
                        let points = pa_race::championship::points_for(n.place);
                        pa_api::scores::score_finish(
                            &ctx.api.db,
                            &self.id,
                            &user,
                            i64::from(n.place),
                            i64::from(points),
                        );
                        if points > 0 {
                            let total = pa_api::scores::championship_table(&ctx.api.db)
                                .into_iter()
                                .find(|r| r.user_id == user)
                                .map_or(i64::from(points), |r| r.points);
                            scored.push(format!("{who} +{points} ({total})"));
                        }
                    }
                    let text = if n.kind == RaceNoticeKind::Won {
                        format!("🏁 {who} wins in {t}!")
                    } else {
                        format!("{}. {who} — {t}", n.place)
                    };
                    self.broadcast(ctx, json!({ "type": "system", "text": text }));
                }
                RaceNoticeKind::Lap => {}
            }
        }
        if !scored.is_empty() {
            self.broadcast(
                ctx,
                json!({ "type": "system", "text": format!("🏆 championship: {}", scored.join(" · ")) }),
            );
        }
    }

    /// A bus event that concerns this zone (the world filters by zone where the TS did).
    pub fn on_control(&mut self, ctx: &mut Ctx, e: &ControlEvent) {
        match e {
            ControlEvent::AvatarChanged { user_id } => self.on_avatar_changed(ctx, user_id),
            ControlEvent::QuotesChanged => {
                let q = pa_api::quotes::load_quotes(&ctx.api.app);
                self.os.set_quotes(&q, None);
            }
            ControlEvent::Presence => self.presence_dirty = true,
            _ => {}
        }
    }
}

/// The wire name of an action kind (`action.kind`).
pub fn action_kind(a: &Action) -> &'static str {
    match a {
        Action::MeetingRoom { .. } => "meetingRoom",
        Action::MeetingManager => "meetingManager",
        Action::Iframe { .. } => "iframe",
        Action::Appliance { .. } => "appliance",
        Action::Arcade => "arcade",
        Action::TimeClock => "timeClock",
        Action::PetScores => "petScores",
        Action::Portal => "portal",
        Action::Toggle => "toggle",
        Action::SpawnPoint => "spawnPoint",
        Action::RaceGate { .. } => "raceGate",
        Action::RaceStart { .. } => "raceStart",
        Action::RaceFinish => "raceFinish",
        Action::RaceRecords => "raceRecords",
        Action::TvScreen { .. } => "tvScreen",
        Action::TalkingObject => "talkingObject",
        Action::Unknown => "unknown",
    }
}
