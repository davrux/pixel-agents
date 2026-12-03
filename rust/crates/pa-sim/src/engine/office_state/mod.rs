//! `shared/src/office/engine/officeState.ts`: the authoritative world of one zone. The server
//! ticks it (`update`), the room's commands mutate it, and the room reads its fields to sync
//! (see the crate docs for exactly which, per tick).
//!
//! Split over four files by concern (the TypeScript class is one): this one holds the state, the
//! layout-derived tables, occupancy and the agents; `players` the human command surface; `karts`
//! the race; `pet_world` what the pet FSM asks of the world.

mod karts;
mod pet_world;
mod players;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};
use pa_race::kart::Kart;
use pa_race::race_state::{Race, RaceSetup, create_race};
use pa_race::racer_names::RaceDifficulty;
use pa_race::track::RaceTrack;
use pa_world::layout::{Action, Layout, PlacedFurniture, Side, Walls};

pub use self::karts::RaceSetupPatch;
pub use self::pet_world::ScuffleResult;
use super::characters::{Ground, Points, create_character, get_character_pose, update_character};
use super::pets::PetAffordances;
use super::talking_objects::{QuoteSchedule, SpokenLine, announce_due, hour_chimes, talking_objects};
use crate::constants::*;
use crate::effects::{DEFAULT_WARP_STYLE, WarpStyleId, warp_style};
use crate::layout::action_areas::{
    ActionAreaMap, MeetingAreaIdentity, action_area_anchor, action_area_id_at, canonical_key, compute_action_areas,
    meeting_area_at, meeting_canonical_anchors,
};
use crate::layout::furniture_catalog::{
    FurnitureCatalog, Resolved, effective_action, entry_for, resolve_background_tiles, resolve_on_state,
};
use crate::layout::layout_serializer::{
    create_default_layout, get_blocked_floor_tiles, get_blocked_tiles, get_reach_through_tiles, layout_to_sit_points,
    layout_to_tile_map,
};
use crate::layout::tile_map::{GroundMap, TileSet, find_path, get_walkable_tiles, is_walkable};
use crate::protocol::{agent_count, is_player_avatar_skin};
use crate::rng::Rng;
use crate::sprites::registry::SpriteRegistry;
use crate::tool_utils::ProviderCapabilities;
use crate::types::*;
use crate::wall_edges::{face_blocked_tiles, wall_on_north_edge};

/// A player who reached an action (drained by the room, `takePendingActionArrivals`).
#[derive(Clone, Debug, PartialEq)]
pub struct ActionArrival {
    pub id: i32,
    pub action: Action,
    pub col: i32,
    pub row: i32,
}

/// `subagentMeta` values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentMeta {
    pub parent_agent_id: i32,
    pub parent_tool_id: String,
}

/// The injected pet decider: the pet, its affordances, and the engine's random source (the
/// server's brain rolls its "wants" from it).
pub type PetDecider = Box<dyn FnMut(&Pet, PetAffordances, &mut Rng) -> PetAction + Send>;

/// Which pet variants may spawn here (per-zone config).
pub type PetSpawnFilter = Box<dyn Fn(PetKind, u32) -> bool + Send>;

/// Per cell, the indices (into `layout.furniture`) of the placements standing there.
type CellUids = HashMap<(i32, i32), Vec<usize>>;

/// The world of one zone. Every field the room syncs is public; see the crate docs.
pub struct OfficeState {
    pub layout: Layout,
    catalog: Arc<FurnitureCatalog>,
    /// The skins and pet variants loaded (spriteData's registry).
    pub sprites: SpriteRegistry,
    /// Which tools read and which spawn sub-agents (the `providerCapabilities` message).
    pub provider_caps: ProviderCapabilities,
    pub tile_map: GroundMap,
    /// Every place a character can occupy, chairs and stand tiles, one occupant each.
    pub points: Points,
    pub blocked_tiles: TileSet,
    reach_through_tiles: TileSet,
    action_tile_keys: TileSet,
    action_areas: ActionAreaMap,
    meeting_canonical: HashMap<String, (i32, i32)>,
    /// Placements with the on-state applied — the engine's own view (no animation frame: that is
    /// the client's, invariant 2).
    pub furniture_placements: Vec<PlacedFurniture>,
    pub walkable_tiles: Vec<Tile>,
    footprint_uids: CellUids,
    surface_uids: CellUids,
    spawnable_pool: Vec<Tile>,
    pub characters: IndexMap<i32, Character>,
    /// Uids switched ON, sorted — the one furniture fact on the wire.
    pub furniture_on_uids: Vec<String>,
    last_auto_on_sig: Vec<(i32, i32, Direction)>,
    auto_on_scratch: Vec<(i32, i32, Direction)>,
    manually_toggled_on: HashSet<String>,
    pub selected_agent_id: Option<i32>,
    pub camera_follow_id: Option<i32>,
    pub hovered_agent_id: Option<i32>,
    pub hovered_tile: Option<Tile>,
    /// `"parentId:toolId"` → sub-agent id (negative).
    pub subagent_id_map: IndexMap<String, i32>,
    pub subagent_meta: IndexMap<i32, SubagentMeta>,
    next_subagent_id: i32,
    skin_prefs: IndexMap<String, String>,
    warp_style_prefs: HashMap<String, WarpStyleId>,
    helmet_prefs: HashMap<String, String>,
    kart_prefs: HashMap<String, String>,
    /// The karts on this zone's track (empty elsewhere).
    pub karts: IndexMap<i32, Kart>,
    track: Option<Arc<RaceTrack>>,
    race: Race,
    slicks: IndexMap<(i32, i32), f64>,
    racers: IndexSet<i32>,
    next_racer_name: usize,
    finish_tiles: TileSet,
    difficulty: RaceDifficulty,
    setup: RaceSetup,
    next_kart_id: i32,
    pub pets: IndexMap<i32, Pet>,
    pet_seat_claims: HashSet<String>,
    pet_furniture_claims: HashSet<String>,
    pet_station_claims: HashSet<String>,
    pet_talk_claims: HashSet<i32>,
    pet_spawn_timers: HashMap<(PetKind, u32), f64>,
    pet_living_scratch: HashMap<(PetKind, u32), u32>,
    pet_spawn_filter: PetSpawnFilter,
    next_pet_id: i32,
    next_player_id: i32,
    portal_tiles: TileSet,
    pending_action_arrivals: Vec<ActionArrival>,
    spoken_lines: Vec<SpokenLine>,
    last_chime_stamp: Option<i64>,
    talkers: Vec<PlacedFurniture>,
    quote_schedule: QuoteSchedule,
    pet_decide: Option<PetDecider>,
    unclaimed_warned: bool,
    pending_scuffle_results: Vec<ScuffleResult>,
    /// Every `Math.random()` of the engine.
    pub rng: Rng,
}

/// `computeBlockedTiles`: furniture footprints ∪ painted blocks ∪ wall faces.
fn compute_blocked_tiles(layout: &Layout, cat: &FurnitureCatalog) -> TileSet {
    let mut set = get_blocked_tiles(&layout.furniture, cat, layout.cols, layout.rows, None);
    set.extend_from(&get_blocked_floor_tiles(layout));
    set.extend_from(&face_blocked_tiles(layout.walls.as_ref(), layout.cols, layout.rows));
    set
}

/// `computeActionTileKeys`: tiles a plain walk-click routes around when it can.
fn compute_action_tile_keys(layout: &Layout) -> TileSet {
    let mut keys = TileSet::new(layout.cols, layout.rows);
    if layout.cols <= 0 {
        return keys;
    }
    for (i, a) in layout.tile_actions().iter().enumerate() {
        if a.is_some() {
            keys.insert(i as i32 % layout.cols, i as i32 / layout.cols);
        }
    }
    keys
}

fn facing_delta(dir: Direction) -> (i32, i32) {
    match dir {
        Direction::Right => (1, 0),
        Direction::Left => (-1, 0),
        Direction::Down => (0, 1),
        Direction::Up => (0, -1),
    }
}

fn side_letter(side: Side) -> char {
    match side {
        Side::N => 'N',
        Side::S => 'S',
        Side::E => 'E',
        Side::W => 'W',
    }
}

impl OfficeState {
    /// `new OfficeState(layout)`, with the catalog the layout's ids resolve against and the seed
    /// of the engine's random source.
    pub fn new(layout: Option<Layout>, catalog: Arc<FurnitureCatalog>, seed: u64) -> OfficeState {
        let layout = layout.unwrap_or_else(create_default_layout);
        let tile_map = layout_to_tile_map(&layout);
        let blocked_tiles = compute_blocked_tiles(&layout, &catalog);
        let walkable_tiles = get_walkable_tiles(&tile_map, &blocked_tiles);
        let mut os = OfficeState {
            reach_through_tiles: get_reach_through_tiles(&layout.furniture, &catalog, layout.cols, layout.rows),
            action_areas: compute_action_areas(&layout),
            meeting_canonical: meeting_canonical_anchors(&layout),
            action_tile_keys: compute_action_tile_keys(&layout),
            talkers: talking_objects(&layout.furniture, &catalog),
            // No characters or toggles yet, so the raw furniture IS the placement list.
            furniture_placements: layout.furniture.clone(),
            portal_tiles: TileSet::new(layout.cols, layout.rows),
            finish_tiles: TileSet::new(layout.cols, layout.rows),
            tile_map,
            blocked_tiles,
            walkable_tiles,
            layout,
            catalog,
            sprites: SpriteRegistry::new(),
            provider_caps: ProviderCapabilities::default(),
            points: Points::new(),
            footprint_uids: HashMap::new(),
            surface_uids: HashMap::new(),
            spawnable_pool: Vec::new(),
            characters: IndexMap::new(),
            furniture_on_uids: Vec::new(),
            last_auto_on_sig: Vec::new(),
            auto_on_scratch: Vec::new(),
            manually_toggled_on: HashSet::new(),
            selected_agent_id: None,
            camera_follow_id: None,
            hovered_agent_id: None,
            hovered_tile: None,
            subagent_id_map: IndexMap::new(),
            subagent_meta: IndexMap::new(),
            next_subagent_id: -1,
            skin_prefs: IndexMap::new(),
            warp_style_prefs: HashMap::new(),
            helmet_prefs: HashMap::new(),
            kart_prefs: HashMap::new(),
            karts: IndexMap::new(),
            track: None,
            race: create_race(),
            slicks: IndexMap::new(),
            racers: IndexSet::new(),
            next_racer_name: 0,
            difficulty: RaceDifficulty::Medium,
            setup: karts::default_setup(),
            next_kart_id: 3_000_000,
            pets: IndexMap::new(),
            pet_seat_claims: HashSet::new(),
            pet_furniture_claims: HashSet::new(),
            pet_station_claims: HashSet::new(),
            pet_talk_claims: HashSet::new(),
            pet_spawn_timers: HashMap::new(),
            pet_living_scratch: HashMap::new(),
            pet_spawn_filter: Box::new(|_, _| true),
            next_pet_id: 1_000_000,
            next_player_id: 2_000_000,
            pending_action_arrivals: Vec::new(),
            spoken_lines: Vec::new(),
            last_chime_stamp: None,
            quote_schedule: QuoteSchedule::new(Rng::seeded(seed ^ 0x9007e5)),
            pet_decide: None,
            unclaimed_warned: false,
            pending_scuffle_results: Vec::new(),
            rng: Rng::seeded(seed),
        };
        os.layout_derived();
        os.build_points();
        os.compute_portal_tiles();
        os
    }

    /// The catalog the layout resolves against.
    pub fn catalog(&self) -> &Arc<FurnitureCatalog> {
        &self.catalog
    }

    /// A catalog reload counts as a layout change (SimRoom rebuilds on ASSET_CHANGED).
    pub fn set_catalog(&mut self, catalog: Arc<FurnitureCatalog>) {
        self.catalog = catalog;
        let layout = self.layout.clone();
        self.rebuild_from_layout(layout, None);
    }

    /// `entryFor` against this world's catalog.
    pub fn entry_for(&self, item: &PlacedFurniture) -> Option<Resolved<'_>> {
        entry_for(&self.catalog, item)
    }

    /// `rebuildFromLayout`: every derived table from a new layout; claims re-derived from what the
    /// characters say, agents re-seated, strays relocated. `shift` moves everyone when the grid
    /// grew left/up.
    pub fn rebuild_from_layout(&mut self, layout: Layout, shift: Option<(i32, i32)>) {
        // Pets hold claims that cannot survive a rebuild; they respawn from the spawn loop.
        self.pets.clear();
        self.pet_seat_claims.clear();
        self.pet_furniture_claims.clear();
        self.pet_station_claims.clear();
        self.pet_talk_claims.clear();

        if !self.manually_toggled_on.is_empty() {
            let still: HashSet<&str> = layout.furniture.iter().map(|f| f.uid.as_str()).collect();
            self.manually_toggled_on.retain(|u| still.contains(u.as_str()));
        }

        self.layout = layout;
        self.tile_map = layout_to_tile_map(&self.layout);
        self.blocked_tiles = compute_blocked_tiles(&self.layout, &self.catalog);
        self.reach_through_tiles = get_reach_through_tiles(
            &self.layout.furniture,
            &self.catalog,
            self.layout.cols,
            self.layout.rows,
        );
        self.action_areas = compute_action_areas(&self.layout);
        self.meeting_canonical = meeting_canonical_anchors(&self.layout);
        self.action_tile_keys = compute_action_tile_keys(&self.layout);
        self.talkers = talking_objects(&self.layout.furniture, &self.catalog);
        let live: HashSet<String> = self.talkers.iter().map(|t| t.uid.clone()).collect();
        self.quote_schedule.prune(&live);
        self.rebuild_furniture_instances();
        self.walkable_tiles = get_walkable_tiles(&self.tile_map, &self.blocked_tiles);
        self.layout_derived();

        self.build_points();
        self.compute_portal_tiles();
        for ch in self.characters.values_mut() {
            ch.at_point_id = None;
            ch.at_point_timer = 0.0;
        }

        if let Some((sc, sr)) = shift
            && (sc != 0 || sr != 0)
        {
            for ch in self.characters.values_mut() {
                ch.tile_col += sc;
                ch.tile_row += sr;
                ch.x += (sc * TILE_SIZE) as f64;
                ch.y += (sr * TILE_SIZE) as f64;
                ch.path.clear();
                ch.move_progress = 0.0;
            }
        }

        // Occupancy is re-DERIVED: `occupant_id` names its holder, so re-applying what the
        // characters say is the whole job.
        for p in self.points.values_mut() {
            p.occupant_id = None;
        }
        let points = &mut self.points;
        let reclaim = |points: &mut Points, id: i32, uid: &str| -> bool {
            match points.get_mut(uid) {
                Some(p) if p.occupant_id.is_none() || p.occupant_id == Some(id) => {
                    p.occupant_id = Some(id);
                    true
                }
                _ => false,
            }
        };
        for ch in self.characters.values_mut() {
            if let Some(h) = ch.home_point_id.clone()
                && !reclaim(points, ch.id, &h)
            {
                ch.home_point_id = None;
            }
        }
        for ch in self.characters.values_mut() {
            if let Some(a) = ch.at_point_id.clone()
                && !reclaim(points, ch.id, &a)
            {
                ch.at_point_id = None;
                ch.at_point_timer = 0.0;
            }
        }
        for ch in self.characters.values_mut() {
            let Some(home) = ch.home_point_id.as_deref().and_then(|h| self.points.get(h)) else {
                continue;
            };
            ch.tile_col = home.col;
            ch.tile_row = home.row;
            (ch.x, ch.y) = super::entity::tile_center(home.col, home.row);
            ch.dir = home.facing_dir;
        }
        // Anyone left without one gets a free point — agents only: a player has no desk.
        for i in 0..self.characters.len() {
            let (has_home, controller) = {
                let ch = &self.characters[i];
                (ch.home_point_id.is_some(), ch.controller)
            };
            if has_home || controller == ControllerKind::Human {
                continue;
            }
            let Some(uid) = self.find_free_sit_point() else {
                continue;
            };
            let id = self.characters[i].id;
            let point = self.points.get_mut(&uid).expect("found");
            point.occupant_id = Some(id);
            let (col, row, facing) = (point.col, point.row, point.facing_dir);
            let ch = &mut self.characters[i];
            ch.home_point_id = Some(uid);
            ch.tile_col = col;
            ch.tile_row = row;
            (ch.x, ch.y) = super::entity::tile_center(col, row);
            ch.dir = facing;
        }
        for i in 0..self.characters.len() {
            let ch = &self.characters[i];
            if ch.home_point_id.is_some() {
                continue;
            }
            if ch.tile_col < 0 || ch.tile_col >= self.layout.cols || ch.tile_row < 0 || ch.tile_row >= self.layout.rows
            {
                self.relocate_character_to_walkable(i);
            }
        }
    }

    /// `relocateCharacterToWalkable`.
    fn relocate_character_to_walkable(&mut self, index: usize) {
        if self.walkable_tiles.is_empty() {
            return;
        }
        let pool = &self.spawnable_pool;
        let spawn = pool[self.rng.index(pool.len())];
        let ch = &mut self.characters[index];
        ch.tile_col = spawn.col;
        ch.tile_row = spawn.row;
        (ch.x, ch.y) = super::entity::tile_center(spawn.col, spawn.row);
        ch.path.clear();
        ch.move_progress = 0.0;
    }

    /// `getLayout`.
    pub fn get_layout(&self) -> &Layout {
        &self.layout
    }

    pub fn walls(&self) -> Option<&Walls> {
        self.layout.walls.as_ref()
    }

    /// `areaIdAt`.
    pub fn area_id_at(&self, col: i32, row: i32) -> Option<i32> {
        action_area_id_at(&self.action_areas, self.layout.cols, self.layout.rows, col, row)
    }

    /// `areaAnchor`.
    pub fn area_anchor(&self, area_id: i32) -> Option<(i32, i32)> {
        action_area_anchor(&self.action_areas, area_id)
    }

    /// `meetingAreaAt`.
    pub fn meeting_area_at(&self, col: i32, row: i32) -> Option<MeetingAreaIdentity> {
        meeting_area_at(&self.layout, &self.action_areas, col, row, &self.meeting_canonical)
    }

    /// `meetingCanonicalAnchor`.
    pub fn meeting_canonical_anchor(&self, slug: &str, video: bool) -> Option<(i32, i32)> {
        self.meeting_canonical.get(&canonical_key(slug, video)).copied()
    }

    /// `ownSeatKey`: the cell of a character's own point.
    fn own_seat_key(&self, ch: &Character) -> Option<(i32, i32)> {
        let p = self.points.get(ch.home_point_id.as_deref()?)?;
        Some((p.col, p.row))
    }

    /// `withTileUnblocked`, open half: returns whether the cell was blocked (and is now not).
    fn unblock(&mut self, key: Option<(i32, i32)>) -> Option<(i32, i32)> {
        let (c, r) = key?;
        self.blocked_tiles.remove(c, r).then_some((c, r))
    }

    /// …and the close half: put back exactly what was there.
    fn reblock(&mut self, had: Option<(i32, i32)>) {
        if let Some((c, r)) = had {
            self.blocked_tiles.insert(c, r);
        }
    }

    /// A path from a character's tile with its own seat unblocked (`withOwnSeatUnblocked`).
    fn path_own_seat_unblocked(&mut self, ch_col: i32, ch_row: i32, seat: Option<(i32, i32)>, to: (i32, i32)) -> Path {
        let had = self.unblock(seat);
        let path = find_path(
            ch_col,
            ch_row,
            to.0,
            to.1,
            &self.tile_map,
            &self.blocked_tiles,
            None,
            self.layout.walls.as_ref(),
            None,
        );
        self.reblock(had);
        path
    }

    /// `computeApproachTiles`: walkable tiles orthogonally adjacent to a footprint, each with the
    /// facing that looks back at it. Wall-mounted ambiguity resolves to the far side unless the
    /// placement states its sides; `approachThrough` neighbours are stepped past.
    pub(crate) fn compute_approach_tiles(
        &self,
        col: i32,
        row: i32,
        w: i32,
        h: i32,
        allowed: Option<&[Side]>,
    ) -> Vec<(i32, i32, Direction)> {
        let restrict = allowed.filter(|s| !s.is_empty());
        let walls = self.layout.walls.as_ref();
        let wall_row = row + h - 1;
        let mut wall_mounted = true;
        for dc in 0..w {
            if !wall_on_north_edge(walls, self.layout.cols, col + dc, wall_row) {
                wall_mounted = false;
                break;
            }
        }
        let art_row = row - 1;
        let far_row = wall_row + 1;
        let mut ambiguous = false;
        if wall_mounted && restrict.is_none() {
            ambiguous = true;
            for dc in 0..w {
                if !is_walkable(col + dc, art_row, &self.tile_map, &self.blocked_tiles)
                    || !is_walkable(col + dc, far_row, &self.tile_map, &self.blocked_tiles)
                {
                    ambiguous = false;
                    break;
                }
            }
        }
        let mut seen: HashSet<(i32, i32)> = HashSet::new();
        let mut out = Vec::new();
        for dr in 0..h {
            for dc in 0..w {
                let (fc, fr) = (col + dc, row + dr);
                let cands = [
                    (fc, fr - 1, 0, -1, Direction::Down, Side::N),
                    (fc, fr + 1, 0, 1, Direction::Up, Side::S),
                    (fc - 1, fr, -1, 0, Direction::Right, Side::W),
                    (fc + 1, fr, 1, 0, Direction::Left, Side::E),
                ];
                for (nc0, nr0, ddc, ddr, facing, side) in cands {
                    if let Some(r) = restrict
                        && !r.iter().any(|s| side_letter(*s) == side_letter(side))
                    {
                        continue;
                    }
                    if ambiguous && nr0 < wall_row {
                        continue;
                    }
                    let (mut nc, mut nr, mut hops) = (nc0, nr0, 0);
                    while !is_walkable(nc, nr, &self.tile_map, &self.blocked_tiles)
                        && self.reach_through_tiles.contains(nc, nr)
                        && hops < 8
                    {
                        nc += ddc;
                        nr += ddr;
                        hops += 1;
                    }
                    let in_foot = nc >= col && nc < col + w && nr >= row && nr < row + h;
                    if seen.contains(&(nc, nr)) || in_foot || !is_walkable(nc, nr, &self.tile_map, &self.blocked_tiles)
                    {
                        continue;
                    }
                    seen.insert((nc, nr));
                    out.push((nc, nr, facing));
                }
            }
        }
        out
    }

    /// `buildPoints`: sit points plus one stand point per walkable tile around each appliance.
    fn build_points(&mut self) {
        let mut points = layout_to_sit_points(&self.layout.furniture, &self.catalog);
        for item in &self.layout.furniture {
            let Some(entry) = entry_for(&self.catalog, item) else {
                continue;
            };
            // effectiveAction, so an override turns ANY furniture into a station.
            let Some(Action::Appliance { pose }) = effective_action(item, Some(&entry)) else {
                continue;
            };
            let pose = *pose;
            let spots: Vec<_> = self
                .compute_approach_tiles(
                    item.col,
                    item.row,
                    entry.footprint_w,
                    entry.footprint_h,
                    item.approach_sides.as_deref(),
                )
                .into_iter()
                .filter(|(c, r, _)| !points.values().any(|s| s.col == *c && s.row == *r))
                .collect();
            for (i, (c, r, facing)) in spots.into_iter().enumerate() {
                let uid = format!("station:{}:{i}", item.uid);
                points.insert(
                    uid.clone(),
                    InteractionPoint {
                        uid,
                        col: c,
                        row: r,
                        facing_dir: facing,
                        posture: Posture::Stand,
                        occupant_id: None,
                        // Defaulted at import (an Action with no pose reads as coffee).
                        appliance: Some(pose),
                    },
                );
            }
        }
        self.points = points;
    }

    /// `findFreeAppliance`: a free stand point of one of `kinds`, at random.
    fn find_free_appliance(&mut self, kinds: &[ApplianceKind]) -> Option<String> {
        let free: Vec<&String> = self
            .points
            .iter()
            .filter(|(uid, s)| {
                s.appliance.is_some_and(|a| kinds.contains(&a))
                    && s.occupant_id.is_none()
                    && !self.pet_station_claims.contains(uid.as_str())
            })
            .map(|(uid, _)| uid)
            .collect();
        if free.is_empty() {
            return None;
        }
        let i = self.rng.index(free.len());
        Some(free[i].clone())
    }

    /// `hasFreeAppliance`.
    fn has_free_appliance(&self, kinds: &[ApplianceKind]) -> bool {
        self.points.iter().any(|(uid, s)| {
            s.appliance.is_some_and(|a| kinds.contains(&a))
                && s.occupant_id.is_none()
                && !self.pet_station_claims.contains(uid)
        })
    }

    /// `maybeStartCoffeeBreak`: occasionally send an idle, inactive agent to a free appliance.
    fn maybe_start_coffee_break(&mut self, ch: &mut Character, dt: f64) {
        if ch.coffee_cooldown > 0.0 {
            ch.coffee_cooldown -= dt;
        }
        if ch.is_active || ch.at_point_id.is_some() || ch.state != CharacterState::Idle {
            return;
        }
        if !ch.path.is_empty() || ch.coffee_cooldown > 0.0 || self.points.is_empty() {
            return;
        }
        if self.rng.random() >= COFFEE_BREAK_CHANCE {
            return;
        }
        let Some(uid) = self.find_free_appliance(&APPLIANCES_FOR_CHARACTER) else {
            return;
        };
        let (sc, sr, facing) = {
            let s = &self.points[&uid];
            (s.col, s.row, s.facing_dir)
        };
        let seat = self.own_seat_key(ch);
        let path = self.path_own_seat_unblocked(ch.tile_col, ch.tile_row, seat, (sc, sr));
        if let Some(s) = self.points.get_mut(&uid) {
            s.occupant_id = Some(ch.id);
        }
        ch.at_point_id = Some(uid);
        ch.coffee_cooldown =
            COFFEE_COOLDOWN_MIN_SEC + self.rng.random() * (COFFEE_COOLDOWN_MAX_SEC - COFFEE_COOLDOWN_MIN_SEC);
        if !path.is_empty() {
            ch.path = path;
            ch.move_progress = 0.0;
            ch.state = CharacterState::Walk;
            ch.frame = 0;
            ch.frame_timer = 0.0;
        } else {
            ch.dir = facing;
            ch.at_point_timer =
                COFFEE_STAND_MIN_SEC + self.rng.random() * (COFFEE_STAND_MAX_SEC - COFFEE_STAND_MIN_SEC);
        }
    }

    /// `isSeatDrivenSwitchable`: has an on-state a seated character triggers (a `toggle` piece
    /// answers to a click and nothing else).
    fn is_seat_driven_switchable(item: &PlacedFurniture, entry: &Resolved) -> bool {
        if resolve_on_state(item, Some(entry)) == item.id {
            return false;
        }
        !matches!(effective_action(item, Some(entry)), Some(Action::Toggle))
    }

    /// `seatDrivenSwitchableTiles`.
    fn seat_driven_switchable_tiles(&self) -> TileSet {
        let mut tiles = TileSet::new(self.layout.cols, self.layout.rows);
        for item in &self.layout.furniture {
            let Some(entry) = entry_for(&self.catalog, item) else {
                continue;
            };
            if !Self::is_seat_driven_switchable(item, &entry) {
                continue;
            }
            for dr in 0..entry.footprint_h {
                for dc in 0..entry.footprint_w {
                    tiles.insert(item.col + dc, item.row + dr);
                }
            }
        }
        tiles
    }

    /// `findFreeSitPoint`: prefer seats facing something that switches on (a workstation).
    fn find_free_sit_point(&mut self) -> Option<String> {
        let switchable = self.seat_driven_switchable_tiles();
        let mut pc_seats: Vec<String> = Vec::new();
        let mut other_seats: Vec<String> = Vec::new();
        for (uid, point) in &self.points {
            if point.posture != Posture::Sit {
                continue;
            }
            if point.occupant_id.is_some() || self.pet_seat_claims.contains(uid) {
                continue;
            }
            let (dcol, drow) = facing_delta(point.facing_dir);
            let mut faces_pc = false;
            for d in 1..=AUTO_ON_FACING_DEPTH {
                let (tc, tr) = (point.col + dcol * d, point.row + drow * d);
                if switchable.contains(tc, tr) {
                    faces_pc = true;
                    break;
                }
                let side = if dcol != 0 {
                    switchable.contains(tc, tr - 1) || switchable.contains(tc, tr + 1)
                } else {
                    switchable.contains(tc - 1, tr) || switchable.contains(tc + 1, tr)
                };
                if side {
                    faces_pc = true;
                    break;
                }
            }
            if faces_pc {
                pc_seats.push(uid.clone())
            } else {
                other_seats.push(uid.clone())
            }
        }
        if !pc_seats.is_empty() {
            let i = self.rng.index(pc_seats.len());
            return Some(pc_seats.swap_remove(i));
        }
        if !other_seats.is_empty() {
            let i = self.rng.index(other_seats.len());
            return Some(other_seats.swap_remove(i));
        }
        None
    }

    /// `pickDiverseSkin`: the least-used loaded skin, ties at random.
    fn pick_diverse_skin(&mut self) -> String {
        let ids: Vec<String> = self.sprites.skin_ids().map(str::to_owned).collect();
        if ids.is_empty() {
            return self.sprites.first_skin_id();
        }
        let mut counts: Vec<usize> = vec![0; ids.len()];
        for ch in self.characters.values() {
            if ch.is_subagent {
                continue;
            }
            if let Some(i) = ids.iter().position(|id| *id == ch.skin) {
                counts[i] += 1;
            }
        }
        let min = counts.iter().copied().min().unwrap_or(0);
        let available: Vec<&String> = ids
            .iter()
            .zip(&counts)
            .filter(|(_, c)| **c == min)
            .map(|(id, _)| id)
            .collect();
        let i = self.rng.index(available.len());
        available[i].clone()
    }

    /// `dropInvalidSkins`: after the roster changes; returns the owners whose pinned skin went.
    pub fn drop_invalid_skins(&mut self, valid: &HashSet<String>) -> Vec<String> {
        let mut dropped = Vec::new();
        self.skin_prefs.retain(|name, skin| {
            if is_player_avatar_skin(skin) || valid.contains(skin) {
                true
            } else {
                dropped.push(name.clone());
                false
            }
        });
        for i in 0..self.characters.len() {
            let ch = &self.characters[i];
            if ch.is_subagent || is_player_avatar_skin(&ch.skin) || valid.contains(&ch.skin) {
                continue;
            }
            let skin = self.pick_diverse_skin();
            self.characters[i].skin = skin;
        }
        dropped
    }

    /// `clearSkinPref`.
    pub fn clear_skin_pref(&mut self, folder_name: &str) {
        if folder_name.is_empty() || self.skin_prefs.shift_remove(folder_name).is_none() {
            return;
        }
        for i in 0..self.characters.len() {
            let ch = &self.characters[i];
            if !ch.is_subagent && ch.folder_name.as_deref() == Some(folder_name) {
                let skin = self.pick_diverse_skin();
                self.characters[i].skin = skin;
            }
        }
    }

    /// `setSkinPref`.
    pub fn set_skin_pref(&mut self, folder_name: &str, skin: &str) {
        if folder_name.is_empty() {
            return;
        }
        self.skin_prefs.insert(folder_name.to_owned(), skin.to_owned());
        for ch in self.characters.values_mut() {
            if !ch.is_subagent && ch.folder_name.as_deref() == Some(folder_name) {
                ch.skin = skin.to_owned();
            }
        }
    }

    /// `addAgent`: seated at the preferred point, else a free one (preferring workstations), else
    /// a random spawnable tile.
    pub fn add_agent(
        &mut self,
        id: i32,
        preferred_skin: Option<&str>,
        preferred_seat_id: Option<&str>,
        skip_spawn_effect: bool,
        folder_name: Option<&str>,
    ) {
        if self.characters.contains_key(&id) {
            return;
        }
        let pref = folder_name.and_then(|f| self.skin_prefs.get(f)).cloned();
        let skin = match preferred_skin.map(str::to_owned).or(pref) {
            Some(s) => s,
            None => self.pick_diverse_skin(),
        };
        let mut point_id: Option<String> = None;
        if let Some(p) = preferred_seat_id
            && self
                .points
                .get(p)
                .is_some_and(|pt| pt.posture == Posture::Sit && pt.occupant_id.is_none())
        {
            point_id = Some(p.to_owned());
        }
        if point_id.is_none() {
            point_id = self.find_free_sit_point();
        }
        let mut ch = match point_id {
            Some(pid) => {
                let point = self.points.get_mut(&pid).expect("free point exists");
                point.occupant_id = Some(id);
                let point = point.clone();
                create_character(id, &skin, Some(pid), Some(&point), &mut self.rng)
            }
            None => {
                let spawn = if self.spawnable_pool.is_empty() {
                    Tile::new(1, 1)
                } else {
                    self.spawnable_pool[self.rng.index(self.spawnable_pool.len())]
                };
                let mut ch = create_character(id, &skin, None, None, &mut self.rng);
                (ch.x, ch.y) = super::entity::tile_center(spawn.col, spawn.row);
                ch.tile_col = spawn.col;
                ch.tile_row = spawn.row;
                ch
            }
        };
        if let Some(f) = folder_name.filter(|f| !f.is_empty()) {
            ch.folder_name = Some(f.to_owned());
            // An agent's label IS its owner's user id, but lookups read `owner_id` only.
            ch.owner_id = Some(f.to_owned());
        }
        if !skip_spawn_effect {
            self.begin_warp(&mut ch, WarpPhase::Spawn);
        }
        self.characters.insert(id, ch);
    }

    /// `removeAgent`: release both relations and start the despawn half.
    pub fn remove_agent(&mut self, id: i32) {
        let Some(mut ch) = self.characters.get(&id).cloned() else {
            return;
        };
        if ch.matrix_effect == Some(WarpPhase::Despawn) {
            return;
        }
        if let Some(h) = ch.home_point_id.as_deref()
            && let Some(home) = self.points.get_mut(h)
            && home.occupant_id == Some(id)
        {
            home.occupant_id = None;
        }
        if let Some(a) = ch.at_point_id.take()
            && let Some(at) = self.points.get_mut(&a)
            && at.occupant_id == Some(id)
        {
            at.occupant_id = None;
        }
        if self.selected_agent_id == Some(id) {
            self.selected_agent_id = None;
        }
        if self.camera_follow_id == Some(id) {
            self.camera_follow_id = None;
        }
        self.begin_warp(&mut ch, WarpPhase::Despawn);
        ch.bubble_type = None;
        self.characters.insert(id, ch);
    }

    /// `beginWarp`: the phase, its timer, and the style — from the OWNER's stored preference,
    /// never from a message, so every viewer draws the same thing.
    fn begin_warp(&self, ch: &mut Character, phase: WarpPhase) {
        ch.matrix_effect = Some(phase);
        ch.matrix_effect_timer = 0.0;
        ch.warp_style = Some(
            ch.owner_id
                .as_deref()
                .and_then(|o| self.warp_style_prefs.get(o).copied())
                .unwrap_or(DEFAULT_WARP_STYLE),
        );
    }

    /// `setWarpStylePref`.
    pub fn set_warp_style_pref(&mut self, folder_name: &str, style: WarpStyleId) {
        self.warp_style_prefs.insert(folder_name.to_owned(), style);
    }

    /// `setCharacterName`.
    pub fn set_character_name(&mut self, id: i32, name: &str) {
        if let Some(ch) = self.characters.get_mut(&id) {
            ch.folder_name = Some(name.to_owned());
        }
    }

    /// `getSeatAtTile`.
    pub fn get_seat_at_tile(&self, col: i32, row: i32) -> Option<String> {
        self.points
            .iter()
            .find(|(_, p)| p.posture == Posture::Sit && p.col == col && p.row == row)
            .map(|(uid, _)| uid.clone())
    }

    /// `reassignSeat`: take the new point first — if somebody holds it, nothing changes.
    pub fn reassign_seat(&mut self, agent_id: i32, point_id: &str) {
        let Some(index) = self.characters.get_index_of(&agent_id) else {
            return;
        };
        let (to, facing) = match self.points.get(point_id) {
            Some(p) if p.posture == Posture::Sit && (p.occupant_id.is_none() || p.occupant_id == Some(agent_id)) => {
                ((p.col, p.row), p.facing_dir)
            }
            _ => return,
        };
        if let Some(old) = self.characters[index].home_point_id.clone()
            && old != point_id
            && let Some(o) = self.points.get_mut(&old)
            && o.occupant_id == Some(agent_id)
        {
            o.occupant_id = None;
        }
        self.points.get_mut(point_id).expect("checked").occupant_id = Some(agent_id);
        self.characters[index].home_point_id = Some(point_id.to_owned());
        self.walk_to_point_or_sit_draw(index, to, facing);
    }

    /// The TypeScript draws the seat timer only on the sit-down branch; keep that draw order.
    fn walk_to_point_or_sit_draw(&mut self, index: usize, to: (i32, i32), facing: Direction) {
        let (col, row, seat) = {
            let ch = &self.characters[index];
            (ch.tile_col, ch.tile_row, self.own_seat_key(ch))
        };
        let path = self.path_own_seat_unblocked(col, row, seat, to);
        let inactive = !self.characters[index].is_active;
        let seat_timer = if path.is_empty() && inactive {
            Some(INACTIVE_SEAT_TIMER_MIN_SEC + self.rng.random() * INACTIVE_SEAT_TIMER_RANGE_SEC)
        } else {
            None
        };
        let ch = &mut self.characters[index];
        ch.frame = 0;
        ch.frame_timer = 0.0;
        if !path.is_empty() {
            ch.path = path;
            ch.move_progress = 0.0;
            ch.state = CharacterState::Walk;
        } else {
            ch.state = CharacterState::Type;
            ch.dir = facing;
            if let Some(t) = seat_timer {
                ch.seat_timer = t;
            }
        }
    }

    /// `sendToSeat`.
    pub fn send_to_seat(&mut self, agent_id: i32) {
        let Some(index) = self.characters.get_index_of(&agent_id) else {
            return;
        };
        let Some(home) = self.characters[index].home_point_id.clone() else {
            return;
        };
        let Some(p) = self.points.get(&home) else { return };
        let (to, facing) = ((p.col, p.row), p.facing_dir);
        self.walk_to_point_or_sit_draw(index, to, facing);
    }

    /// `walkToTile`: an agent to any walkable tile (or its own seat).
    pub fn walk_to_tile(&mut self, agent_id: i32, col: i32, row: i32) -> bool {
        let Some(index) = self.characters.get_index_of(&agent_id) else {
            return false;
        };
        let ch = &self.characters[index];
        if ch.is_subagent {
            return false;
        }
        let seat = self.own_seat_key(ch);
        if !is_walkable(col, row, &self.tile_map, &self.blocked_tiles) && seat != Some((col, row)) {
            return false;
        }
        let (fc, fr) = (ch.tile_col, ch.tile_row);
        let path = self.path_own_seat_unblocked(fc, fr, seat, (col, row));
        if path.is_empty() {
            return false;
        }
        let ch = &mut self.characters[index];
        ch.path = path;
        ch.move_progress = 0.0;
        ch.state = CharacterState::Walk;
        ch.frame = 0;
        ch.frame_timer = 0.0;
        true
    }

    /// `addSubagent`: beside the parent, on the closest free walkable tile, the parent's skin.
    pub fn add_subagent(&mut self, parent_agent_id: i32, parent_tool_id: &str) -> i32 {
        let key = format!("{parent_agent_id}:{parent_tool_id}");
        if let Some(id) = self.subagent_id_map.get(&key) {
            return *id;
        }
        let id = self.next_subagent_id;
        self.next_subagent_id -= 1;
        let parent = self.characters.get(&parent_agent_id).cloned();
        let skin = parent
            .as_ref()
            .map(|p| p.skin.clone())
            .unwrap_or_else(|| self.sprites.first_skin_id());
        let (pc, pr) = parent.as_ref().map_or((0, 0), |p| (p.tile_col, p.tile_row));
        let occupied: HashSet<(i32, i32)> = self.characters.values().map(|c| (c.tile_col, c.tile_row)).collect();
        let mut spawn = Tile::new(pc, pr);
        if let Some(first) = self.walkable_tiles.first() {
            let mut closest = *first;
            let mut best = i64::MAX;
            for t in &self.walkable_tiles {
                if occupied.contains(&(t.col, t.row)) {
                    continue;
                }
                let d = ((t.col - pc).abs() + (t.row - pr).abs()) as i64;
                if d < best {
                    closest = *t;
                    best = d;
                }
            }
            spawn = closest;
        }
        let mut ch = create_character(id, &skin, None, None, &mut self.rng);
        (ch.x, ch.y) = super::entity::tile_center(spawn.col, spawn.row);
        ch.tile_col = spawn.col;
        ch.tile_row = spawn.row;
        if let Some(p) = &parent {
            ch.dir = p.dir;
        }
        ch.is_subagent = true;
        ch.parent_agent_id = Some(parent_agent_id);
        if let Some(p) = &parent {
            if let Some(f) = p.folder_name.as_ref().filter(|f| !f.is_empty()) {
                ch.folder_name = Some(f.clone());
            }
            if let Some(o) = p.owner_id.as_ref().filter(|o| !o.is_empty()) {
                ch.owner_id = Some(o.clone());
            }
        }
        self.begin_warp(&mut ch, WarpPhase::Spawn);
        self.characters.insert(id, ch);
        self.subagent_id_map.insert(key, id);
        self.subagent_meta.insert(
            id,
            SubagentMeta {
                parent_agent_id,
                parent_tool_id: parent_tool_id.to_owned(),
            },
        );
        id
    }

    fn despawn_subagent(&mut self, id: i32) -> bool {
        let Some(mut ch) = self.characters.get(&id).cloned() else {
            return false;
        };
        if ch.matrix_effect == Some(WarpPhase::Despawn) {
            return true;
        }
        if let Some(h) = ch.home_point_id.as_deref()
            && let Some(home) = self.points.get_mut(h)
            && home.occupant_id == Some(id)
        {
            home.occupant_id = None;
        }
        self.begin_warp(&mut ch, WarpPhase::Despawn);
        ch.bubble_type = None;
        self.characters.insert(id, ch);
        false
    }

    /// `removeSubagent`.
    pub fn remove_subagent(&mut self, parent_agent_id: i32, parent_tool_id: &str) {
        let key = format!("{parent_agent_id}:{parent_tool_id}");
        let Some(&id) = self.subagent_id_map.get(&key) else {
            return;
        };
        if self.despawn_subagent(id) {
            self.subagent_id_map.shift_remove(&key);
            self.subagent_meta.shift_remove(&id);
            return;
        }
        self.subagent_id_map.shift_remove(&key);
        self.subagent_meta.shift_remove(&id);
        if self.selected_agent_id == Some(id) {
            self.selected_agent_id = None;
        }
        if self.camera_follow_id == Some(id) {
            self.camera_follow_id = None;
        }
    }

    /// `removeAllSubagents`.
    pub fn remove_all_subagents(&mut self, parent_agent_id: i32) {
        let mut to_remove = Vec::new();
        let entries: Vec<(String, i32)> = self.subagent_id_map.iter().map(|(k, v)| (k.clone(), *v)).collect();
        for (key, id) in entries {
            let Some(meta) = self.subagent_meta.get(&id) else {
                continue;
            };
            if meta.parent_agent_id != parent_agent_id {
                continue;
            }
            let already = self.despawn_subagent(id);
            self.subagent_meta.shift_remove(&id);
            if !already {
                if self.selected_agent_id == Some(id) {
                    self.selected_agent_id = None;
                }
                if self.camera_follow_id == Some(id) {
                    self.camera_follow_id = None;
                }
            }
            to_remove.push(key);
        }
        for key in to_remove {
            self.subagent_id_map.shift_remove(&key);
        }
    }

    /// `getSubagentId`.
    pub fn get_subagent_id(&self, parent_agent_id: i32, parent_tool_id: &str) -> Option<i32> {
        self.subagent_id_map
            .get(&format!("{parent_agent_id}:{parent_tool_id}"))
            .copied()
    }

    /// `setAgentActive`: inactive sets the -1 sentinel (skip the next seat rest).
    pub fn set_agent_active(&mut self, id: i32, active: bool) {
        let Some(ch) = self.characters.get_mut(&id) else { return };
        ch.is_active = active;
        if !active {
            ch.seat_timer = -1.0;
            ch.path.clear();
            ch.move_progress = 0.0;
        }
        self.rebuild_furniture_instances();
    }

    /// `autoOnSitters`: humans seated, and active agents at their own desk.
    fn auto_on_sitters_into(&self, out: &mut Vec<(i32, i32, Direction)>) {
        out.clear();
        for ch in self.characters.values() {
            if ch.controller == ControllerKind::Human {
                if ch.state == CharacterState::Sit {
                    out.push((ch.tile_col, ch.tile_row, ch.dir));
                }
                continue;
            }
            if !ch.is_active {
                continue;
            }
            let Some(home) = ch.home_point_id.as_deref().and_then(|h| self.points.get(h)) else {
                continue;
            };
            out.push((home.col, home.row, home.facing_dir));
        }
    }

    /// `rebuildFurnitureInstances`: the placement list with the on-state applied, and the sorted
    /// on-uids, in one pass — the list the engine walks and the uids a client is told agree.
    fn rebuild_furniture_instances(&mut self) {
        let mut sitters = std::mem::take(&mut self.auto_on_scratch);
        self.auto_on_sitters_into(&mut sitters);
        let mut auto_on = TileSet::new(self.layout.cols, self.layout.rows);
        let mut auto_on_any = false;
        let mut add = |c: i32, r: i32| {
            auto_on.insert(c, r);
            auto_on_any = true;
        };
        for &(col, row, dir) in &sitters {
            let (dcol, drow) = facing_delta(dir);
            for d in 1..=AUTO_ON_FACING_DEPTH {
                add(col + dcol * d, row + drow * d);
            }
            for d in 1..=AUTO_ON_SIDE_DEPTH {
                let (bc, br) = (col + dcol * d, row + drow * d);
                if dcol != 0 {
                    add(bc, br - 1);
                    add(bc, br + 1);
                } else {
                    add(bc - 1, br);
                    add(bc + 1, br);
                }
            }
        }
        self.last_auto_on_sig.clone_from(&sitters);
        self.auto_on_scratch = sitters;

        let mut on: Vec<String> = Vec::new();
        let mut placements = Vec::with_capacity(self.layout.furniture.len());
        for item in &self.layout.furniture {
            let Some(entry) = entry_for(&self.catalog, item) else {
                placements.push(item.clone());
                continue;
            };
            let on_type = resolve_on_state(item, Some(&entry));
            if on_type == item.id {
                placements.push(item.clone());
                continue;
            }
            let switched = if self.manually_toggled_on.contains(&item.uid) {
                true
            } else if auto_on_any && Self::is_seat_driven_switchable(item, &entry) {
                let mut hit = false;
                'cells: for dr in 0..entry.footprint_h {
                    for dc in 0..entry.footprint_w {
                        // A cell off the map cannot be faced; TileSet drops it, as the Set never held it.
                        if auto_on.contains(item.col + dc, item.row + dr) {
                            hit = true;
                            break 'cells;
                        }
                    }
                }
                hit
            } else {
                false
            };
            if switched {
                on.push(item.uid.clone());
                let mut p = item.clone();
                p.id = on_type.to_owned();
                placements.push(p);
            } else {
                placements.push(item.clone());
            }
        }
        self.furniture_placements = placements;
        on.sort();
        self.furniture_on_uids = on;
    }

    /// `toggleFurniture`: flip a `toggle` piece at its anchor tile.
    pub fn toggle_furniture(&mut self, anchor_col: i32, anchor_row: i32) {
        let found = self.layout.furniture.iter().find(|f| {
            f.col == anchor_col
                && f.row == anchor_row
                && matches!(
                    effective_action(f, entry_for(&self.catalog, f).as_ref()),
                    Some(Action::Toggle)
                )
        });
        let Some(item) = found else { return };
        if resolve_on_state(item, entry_for(&self.catalog, item).as_ref()) == item.id {
            return;
        }
        let uid = item.uid.clone();
        if !self.manually_toggled_on.remove(&uid) {
            self.manually_toggled_on.insert(uid);
        }
        self.rebuild_furniture_instances();
    }

    /// `setAgentTool`.
    pub fn set_agent_tool(&mut self, id: i32, tool: Option<&str>) {
        if let Some(ch) = self.characters.get_mut(&id) {
            ch.current_tool = tool.map(str::to_owned);
        }
    }

    /// `showPermissionBubble`.
    pub fn show_permission_bubble(&mut self, id: i32) {
        if let Some(ch) = self.characters.get_mut(&id) {
            ch.bubble_type = Some(Bubble::Permission);
            ch.bubble_timer = 0.0;
        }
    }

    /// `clearPermissionBubble`.
    pub fn clear_permission_bubble(&mut self, id: i32) {
        if let Some(ch) = self.characters.get_mut(&id)
            && ch.bubble_type == Some(Bubble::Permission)
        {
            ch.bubble_type = None;
            ch.bubble_timer = 0.0;
        }
    }

    /// `showWaitingBubble`.
    pub fn show_waiting_bubble(&mut self, id: i32) {
        if let Some(ch) = self.characters.get_mut(&id) {
            ch.bubble_type = Some(Bubble::Waiting);
            ch.bubble_timer = WAITING_BUBBLE_DURATION_SEC;
        }
    }

    /// `dismissBubble`: permission instantly, waiting with a quick fade.
    pub fn dismiss_bubble(&mut self, id: i32) {
        let Some(ch) = self.characters.get_mut(&id) else { return };
        match ch.bubble_type {
            Some(Bubble::Permission) => {
                ch.bubble_type = None;
                ch.bubble_timer = 0.0;
            }
            Some(Bubble::Waiting) => ch.bubble_timer = ch.bubble_timer.min(DISMISS_BUBBLE_FAST_FADE_SEC),
            None => {}
        }
    }

    /// `setTeamInfo`.
    pub fn set_team_info(
        &mut self,
        id: i32,
        team_name: Option<&str>,
        agent_name: Option<&str>,
        is_team_lead: Option<bool>,
        lead_agent_id: Option<i32>,
        team_uses_tmux: Option<bool>,
    ) {
        let Some(ch) = self.characters.get_mut(&id) else { return };
        ch.team_name = team_name.map(str::to_owned);
        ch.agent_name = agent_name.map(str::to_owned);
        ch.is_team_lead = is_team_lead;
        ch.lead_agent_id = lead_agent_id;
        if team_uses_tmux.is_some() {
            ch.team_uses_tmux = team_uses_tmux;
        }
    }

    /// `setAgentTokens`: clamped on the way in, whatever the caller validated — these end up in a
    /// `uint32` on the wire, and a bad TYPE there once ended a whole server process.
    pub fn set_agent_tokens(&mut self, id: i32, input_tokens: f64, output_tokens: f64) {
        let Some(ch) = self.characters.get_mut(&id) else { return };
        ch.input_tokens = agent_count(input_tokens).unwrap_or(ch.input_tokens);
        ch.output_tokens = agent_count(output_tokens).unwrap_or(ch.output_tokens);
    }

    /// The pose the room syncs for a character (`getCharacterPose` with the held point's kind).
    pub fn character_pose(&self, ch: &Character) -> CharacterPose {
        let appliance = ch
            .at_point_id
            .as_deref()
            .and_then(|a| self.points.get(a))
            .and_then(|p| p.appliance);
        get_character_pose(ch, appliance, &self.provider_caps)
    }

    /// `warnUnclaimedPawn`: said once per process-lifetime of this world.
    fn warn_unclaimed_pawn(&mut self, kind: ControllerKind) {
        if self.unclaimed_warned {
            return;
        }
        self.unclaimed_warned = true;
        eprintln!(
            "[office] a character pawn has controller {kind:?} — no controller drives it, so it will stand still. \
             Every pawn gets one at creation (add_agent/add_player); a new ControllerKind needs a case in update()."
        );
    }

    /// `update`: karts, talking objects, the auto-on check, the per-character dispatch, the pets.
    /// `now_ms` is the wall clock (only the talking objects read a calendar).
    pub fn update(&mut self, dt: f64, now_ms: f64) {
        self.update_karts(dt);
        self.tick_talking_objects(now_ms);
        // The only reason a furniture rebuild can be due: somebody sat down or stood up.
        let mut sig = std::mem::take(&mut self.auto_on_scratch);
        self.auto_on_sitters_into(&mut sig);
        let changed = sig != self.last_auto_on_sig;
        self.auto_on_scratch = sig;
        if changed {
            self.rebuild_furniture_instances();
        }

        let mut to_delete: Vec<i32> = Vec::new();
        for i in 0..self.characters.len() {
            let mut ch = std::mem::take(&mut self.characters[i]);
            let board = self.update_one_character(&mut ch, dt, &mut to_delete);
            let id = ch.id;
            self.characters[i] = ch;
            // Arrived beside the kart it set off for: re-checked, then in (needs the pawn back).
            if let Some(want) = board {
                self.board_kart(id, None, Some(want));
            }
        }
        for id in to_delete {
            self.characters.shift_remove(&id);
        }
        self.update_pets(dt);
    }

    /// `update(dt)` with the server's own clock — what production passes (`Date.now()`).
    pub fn update_wall_clock(&mut self, dt: f64) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        self.update(dt, now);
    }

    fn update_one_character(&mut self, ch: &mut Character, dt: f64, to_delete: &mut Vec<i32>) -> Option<i32> {
        if let Some(effect) = ch.matrix_effect {
            ch.matrix_effect_timer += dt;
            // The ACTIVE style decides the length: the body is repositioned at this boundary.
            if ch.matrix_effect_timer >= warp_style(ch.warp_style).duration_sec {
                if effect == WarpPhase::Spawn {
                    ch.matrix_effect = None;
                    ch.matrix_effect_timer = 0.0;
                    ch.warp_style = None;
                } else if let Some(to) = ch.pending_warp.take() {
                    ch.tile_col = to.col;
                    ch.tile_row = to.row;
                    (ch.x, ch.y) = super::entity::tile_center(to.col, to.row);
                    // Arrive facing the viewer, not with your back turned.
                    ch.dir = Direction::Down;
                    self.begin_warp(ch, WarpPhase::Spawn);
                } else {
                    to_delete.push(ch.id);
                }
            }
            return None;
        }
        // ── Controller dispatch: one place decides who moves this pawn ──
        match ch.controller {
            ControllerKind::Human => return self.update_player_movement(ch, dt),
            // Carried by its kart; decisions made in update_karts.
            ControllerKind::Racer => return None,
            ControllerKind::Agent => {}
            other => {
                // NONE or unknown: inert, said once — never defaulted into the agent FSM.
                self.warn_unclaimed_pawn(other);
                return None;
            }
        }
        self.maybe_start_coffee_break(ch, dt);
        let seat = self.own_seat_key(ch);
        let had = self.unblock(seat);
        {
            let g = Ground {
                walkable_tiles: &self.walkable_tiles,
                tile_map: &self.tile_map,
                blocked: &self.blocked_tiles,
                walls: self.layout.walls.as_ref(),
            };
            update_character(ch, dt, &g, &mut self.points, &mut self.rng);
        }
        self.reblock(had);
        if ch.bubble_type == Some(Bubble::Waiting) {
            ch.bubble_timer -= dt;
            if ch.bubble_timer <= 0.0 {
                ch.bubble_type = None;
                ch.bubble_timer = 0.0;
            }
        }
        None
    }

    /// `tickTalkingObjects`.
    fn tick_talking_objects(&mut self, now_ms: f64) {
        let (due, stamp) = announce_due(now_ms, self.last_chime_stamp);
        self.last_chime_stamp = Some(stamp);
        if self.talkers.is_empty() {
            return;
        }
        if due {
            let lines = hour_chimes(&self.talkers, now_ms, &self.catalog);
            self.spoken_lines.extend(lines);
        }
        let lines = self.quote_schedule.chimes(&self.talkers, now_ms, &self.catalog);
        self.spoken_lines.extend(lines);
    }

    /// `setQuotes`: the pool talking objects say (server-injected), optionally with its own rng.
    pub fn set_quotes(&mut self, quotes: &[String], rng: Option<Rng>) {
        self.quote_schedule.set_quotes(quotes, rng);
    }

    /// `takeSpokenLines`: drained by the read.
    pub fn take_spoken_lines(&mut self) -> Vec<SpokenLine> {
        std::mem::take(&mut self.spoken_lines)
    }

    /// `takePendingActionArrivals`.
    pub fn take_pending_action_arrivals(&mut self) -> Vec<ActionArrival> {
        std::mem::take(&mut self.pending_action_arrivals)
    }

    /// `getCharacters`, in insertion order.
    pub fn get_characters(&self) -> impl Iterator<Item = &Character> {
        self.characters.values()
    }

    /// `getCharacter`.
    pub fn get_character(&self, id: i32) -> Option<&Character> {
        self.characters.get(&id)
    }

    /// `getPets`.
    pub fn get_pets(&self) -> impl Iterator<Item = &Pet> {
        self.pets.values()
    }

    /// `getConnectedAgentCount`: real agents, not sub-agents, not despawning.
    pub fn get_connected_agent_count(&self) -> usize {
        self.characters
            .values()
            .filter(|c| {
                c.id > 0
                    && !c.is_subagent
                    && c.controller == ControllerKind::Agent
                    && c.matrix_effect != Some(WarpPhase::Despawn)
            })
            .count()
    }

    /// `computePortalTiles`: the walkable footprint cells of `portal` placements.
    fn compute_portal_tiles(&mut self) {
        let mut tiles = TileSet::new(self.layout.cols, self.layout.rows);
        for item in &self.layout.furniture {
            let Some(entry) = entry_for(&self.catalog, item) else {
                continue;
            };
            if !matches!(effective_action(item, Some(&entry)), Some(Action::Portal)) {
                continue;
            }
            for dr in 0..entry.footprint_h {
                for dc in 0..entry.footprint_w {
                    let (fc, fr) = (item.col + dc, item.row + dr);
                    if is_walkable(fc, fr, &self.tile_map, &self.blocked_tiles) {
                        tiles.insert(fc, fr);
                    }
                }
            }
        }
        self.portal_tiles = tiles;
    }

    /// `layoutDerived`: footprints, surfaces and the spawn pool, built WITH the layout and
    /// assigned wholesale; then the track.
    fn layout_derived(&mut self) {
        let mut footprint: CellUids = HashMap::new();
        let mut surface: CellUids = HashMap::new();
        for (idx, item) in self.layout.furniture.iter().enumerate() {
            let Some(entry) = entry_for(&self.catalog, item) else {
                continue;
            };
            let bg = resolve_background_tiles(item, Some(&entry));
            for dr in 0..entry.footprint_h {
                for dc in 0..entry.footprint_w {
                    let key = (item.col + dc, item.row + dr);
                    let f = footprint.entry(key).or_default();
                    if !f.iter().any(|&j| self.layout.furniture[j].uid == item.uid) {
                        f.push(idx);
                    }
                    if dr >= bg {
                        let s = surface.entry(key).or_default();
                        if !s.iter().any(|&j| self.layout.furniture[j].uid == item.uid) {
                            s.push(idx);
                        }
                    }
                }
            }
        }
        self.footprint_uids = footprint;
        self.surface_uids = surface;
        let outside: Vec<Tile> = self
            .walkable_tiles
            .iter()
            .copied()
            .filter(|t| self.area_id_at(t.col, t.row).is_none())
            .collect();
        // Where a map SAYS people arrive, if it says so: the pool an automatic placement draws from.
        let declared: Vec<Tile> = outside
            .iter()
            .copied()
            .filter(|t| matches!(self.layout.tile_action(t.col, t.row), Some(Action::SpawnPoint)))
            .collect();
        self.spawnable_pool = if !declared.is_empty() {
            declared
        } else if !outside.is_empty() {
            outside
        } else {
            self.walkable_tiles.clone()
        };
        self.build_track();
    }

    /// `getCharacterAt`: hit test, topmost (largest y) first.
    pub fn get_character_at(&self, world_x: f64, world_y: f64) -> Option<i32> {
        let mut chars: Vec<&Character> = self.characters.values().collect();
        chars.sort_by(|a, b| b.y.partial_cmp(&a.y).unwrap_or(std::cmp::Ordering::Equal));
        for ch in chars {
            if ch.matrix_effect == Some(WarpPhase::Despawn) {
                continue;
            }
            let sitting = if ch.state == CharacterState::Type {
                CHARACTER_SITTING_OFFSET_PX
            } else {
                0.0
            };
            let anchor_y = ch.y + sitting;
            let (l, r) = (ch.x - CHARACTER_HIT_HALF_WIDTH, ch.x + CHARACTER_HIT_HALF_WIDTH);
            let (t, b) = (anchor_y - CHARACTER_HIT_HEIGHT, anchor_y);
            if world_x >= l && world_x <= r && world_y >= t && world_y <= b {
                return Some(ch.id);
            }
        }
        None
    }

    // ── Test hooks: the TypeScript tests reach these privates through a cast. ──

    /// `withOwnSeatUnblocked`: run `f` with the character's own seat unblocked, then put back
    /// exactly what was there (a seat that was never blocked stays unblocked).
    #[doc(hidden)]
    pub fn with_own_seat_unblocked<T>(&mut self, ch_id: i32, f: impl FnOnce(&Self) -> T) -> T {
        let seat = self.characters.get(&ch_id).and_then(|c| self.own_seat_key(c));
        let had = self.unblock(seat);
        let out = f(self);
        self.reblock(had);
        out
    }

    #[doc(hidden)]
    pub fn derived_cell_counts(&self) -> (usize, usize) {
        (self.footprint_uids.len(), self.surface_uids.len())
    }

    #[doc(hidden)]
    pub fn unclaimed_warned(&self) -> bool {
        self.unclaimed_warned
    }

    #[doc(hidden)]
    pub fn spawnable_pool(&self) -> &[Tile] {
        &self.spawnable_pool
    }

    #[doc(hidden)]
    pub fn footprint_uids_at(&self, col: i32, row: i32) -> Vec<&str> {
        self.footprint_uids.get(&(col, row)).map_or_else(Vec::new, |v| {
            v.iter().map(|&i| self.layout.furniture[i].uid.as_str()).collect()
        })
    }

    #[doc(hidden)]
    pub fn surface_uids_at(&self, col: i32, row: i32) -> Vec<&str> {
        self.surface_uids.get(&(col, row)).map_or_else(Vec::new, |v| {
            v.iter().map(|&i| self.layout.furniture[i].uid.as_str()).collect()
        })
    }

    #[doc(hidden)]
    pub fn portal_tiles(&self) -> &TileSet {
        &self.portal_tiles
    }

    #[doc(hidden)]
    pub fn action_tile_keys(&self) -> &TileSet {
        &self.action_tile_keys
    }

    #[doc(hidden)]
    pub fn manually_toggled(&self) -> &HashSet<String> {
        &self.manually_toggled_on
    }
}
