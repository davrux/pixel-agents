//! `shared/src/office/engine/characters.ts`: the agent FSM (type / idle / walk), the pose
//! derivation, and the one occupancy rule (`claim_point` / `release_point`) players share.

use indexmap::IndexMap;
use pa_world::layout::Walls;

use super::entity::{snap_to_tile, step_along_path, tile_center};
use crate::constants::*;
use crate::layout::tile_map::{GroundMap, TileSet, find_path};
use crate::rng::Rng;
use crate::tool_utils::ProviderCapabilities;
use crate::types::{
    ApplianceKind, Character, CharacterPose, CharacterState, ControllerKind, Direction, InteractionPoint, Path, Tile,
    appliance_spec,
};

/// The interaction points, in insertion order (a `Map` in TypeScript).
pub type Points = IndexMap<String, InteractionPoint>;

/// `isReadingTool`.
pub fn is_reading_tool(tool: Option<&str>, caps: &ProviderCapabilities) -> bool {
    caps.is_reading_tool_name(tool)
}

/// `createCharacter`: an AGENT by default (the spawn paths for other controllers set theirs).
pub fn create_character(
    id: i32,
    skin: &str,
    home_point_id: Option<String>,
    home: Option<&InteractionPoint>,
    rng: &mut Rng,
) -> Character {
    let col = home.map_or(1, |h| h.col);
    let row = home.map_or(1, |h| h.row);
    let (x, y) = tile_center(col, row);
    let wander_limit = rng.int(WANDER_MOVES_BEFORE_REST_MIN, WANDER_MOVES_BEFORE_REST_MAX);
    let coffee_cooldown = rng.range(COFFEE_COOLDOWN_MIN_SEC, COFFEE_COOLDOWN_MAX_SEC);
    Character {
        id,
        state: CharacterState::Type,
        dir: home.map_or(Direction::Down, |h| h.facing_dir),
        x,
        y,
        tile_col: col,
        tile_row: row,
        path: Path::new(),
        move_progress: 0.0,
        current_tool: None,
        skin: skin.to_owned(),
        frame: 0,
        frame_timer: 0.0,
        wander_timer: 0.0,
        wander_count: 0,
        wander_limit,
        is_active: true,
        home_point_id,
        at_point_id: None,
        at_point_timer: 0.0,
        coffee_cooldown,
        bubble_type: None,
        bubble_timer: 0.0,
        seat_timer: 0.0,
        is_subagent: false,
        controller: ControllerKind::Agent,
        afk: false,
        held_dir: None,
        pending_sit_facing: None,
        pending_sit_point_id: None,
        pending_action: None,
        pending_board: None,
        pending_appliance: None,
        pending_warp: None,
        parent_agent_id: None,
        matrix_effect: None,
        matrix_effect_timer: 0.0,
        warp_style: None,
        helmet: String::new(),
        folder_name: None,
        owner_id: None,
        racer_skill: None,
        team_name: None,
        agent_name: None,
        is_team_lead: None,
        lead_agent_id: None,
        team_uses_tmux: None,
        input_tokens: 0,
        output_tokens: 0,
    }
}

/// The grid a character walks on, borrowed for one update.
pub struct Ground<'a> {
    pub walkable_tiles: &'a [Tile],
    pub tile_map: &'a GroundMap,
    pub blocked: &'a TileSet,
    pub walls: Option<&'a Walls>,
}

impl Ground<'_> {
    fn path_to(&self, ch: &Character, col: i32, row: i32) -> Path {
        find_path(
            ch.tile_col,
            ch.tile_row,
            col,
            row,
            self.tile_map,
            self.blocked,
            None,
            self.walls,
            None,
        )
    }
}

fn start_walk(ch: &mut Character, path: Path) {
    ch.path = path;
    ch.move_progress = 0.0;
    ch.state = CharacterState::Walk;
    ch.frame = 0;
    ch.frame_timer = 0.0;
}

/// `updateCharacter`: one tick of the agent FSM.
pub fn update_character(ch: &mut Character, dt: f64, g: &Ground, points: &mut Points, rng: &mut Rng) {
    // Frame phase is cosmetic and timed client-side; the engine no longer advances frames.
    match ch.state {
        CharacterState::Type => {
            if !ch.is_active {
                if ch.seat_timer > 0.0 {
                    ch.seat_timer -= dt;
                    return;
                }
                ch.seat_timer = 0.0; // clear sentinel
                ch.state = CharacterState::Idle;
                ch.frame = 0;
                ch.frame_timer = 0.0;
                ch.wander_timer = rng.range(WANDER_PAUSE_MIN_SEC, WANDER_PAUSE_MAX_SEC);
                ch.wander_count = 0;
                ch.wander_limit = rng.int(WANDER_MOVES_BEFORE_REST_MIN, WANDER_MOVES_BEFORE_REST_MAX);
            }
        }
        CharacterState::Idle => {
            if ch.seat_timer < 0.0 {
                ch.seat_timer = 0.0; // clear turn-end sentinel
            }
            if let Some(at_id) = ch.at_point_id.clone() {
                match points.get(&at_id).map(|p| p.facing_dir) {
                    Some(facing) if !ch.is_active => {
                        ch.dir = facing;
                        ch.at_point_timer -= dt;
                        if ch.at_point_timer <= 0.0 {
                            release_point(ch, points);
                            ch.frame = 0;
                            ch.wander_timer = rng.range(WANDER_PAUSE_MIN_SEC, WANDER_PAUSE_MAX_SEC);
                        }
                        return; // stay at the station while on the break
                    }
                    _ => release_point(ch, points),
                }
            }
            ch.frame = 0;
            if ch.is_active {
                let Some(home_id) = ch.home_point_id.as_deref() else {
                    ch.state = CharacterState::Type;
                    ch.frame = 0;
                    ch.frame_timer = 0.0;
                    return;
                };
                if let Some(home) = points.get(home_id) {
                    let path = g.path_to(ch, home.col, home.row);
                    if !path.is_empty() {
                        start_walk(ch, path);
                    } else {
                        ch.state = CharacterState::Type;
                        ch.dir = home.facing_dir;
                        ch.frame = 0;
                        ch.frame_timer = 0.0;
                    }
                }
                return;
            }
            ch.wander_timer -= dt;
            if ch.wander_timer <= 0.0 {
                if ch.wander_count >= ch.wander_limit
                    && let Some(home) = ch.home_point_id.as_deref().and_then(|h| points.get(h))
                {
                    let path = g.path_to(ch, home.col, home.row);
                    if !path.is_empty() {
                        start_walk(ch, path);
                        return;
                    }
                }
                if !g.walkable_tiles.is_empty() {
                    let target = g.walkable_tiles[rng.index(g.walkable_tiles.len())];
                    let path = g.path_to(ch, target.col, target.row);
                    if !path.is_empty() {
                        start_walk(ch, path);
                        ch.wander_count += 1;
                    }
                }
                ch.wander_timer = rng.range(WANDER_PAUSE_MIN_SEC, WANDER_PAUSE_MAX_SEC);
            }
        }
        CharacterState::Walk => {
            if ch.path.is_empty() {
                snap_to_tile(ch);
                if let Some(at_id) = ch.at_point_id.clone() {
                    if let Some(at) = points.get(&at_id)
                        && !ch.is_active
                        && ch.tile_col == at.col
                        && ch.tile_row == at.row
                    {
                        ch.state = CharacterState::Idle;
                        ch.dir = at.facing_dir;
                        ch.at_point_timer = rng.range(COFFEE_STAND_MIN_SEC, COFFEE_STAND_MAX_SEC);
                        ch.frame = 0;
                        ch.frame_timer = 0.0;
                        return;
                    }
                    release_point(ch, points);
                }
                let at_home = |ch: &Character, points: &Points| {
                    ch.home_point_id
                        .as_deref()
                        .and_then(|h| points.get(h))
                        .filter(|home| ch.tile_col == home.col && ch.tile_row == home.row)
                        .map(|home| home.facing_dir)
                };
                if ch.is_active {
                    if ch.home_point_id.is_none() {
                        ch.state = CharacterState::Type;
                    } else if let Some(facing) = at_home(ch, points) {
                        ch.state = CharacterState::Type;
                        ch.dir = facing;
                        let home = ch.home_point_id.clone().expect("checked");
                        claim_point(ch, points, &home);
                    } else {
                        ch.state = CharacterState::Idle;
                    }
                } else {
                    if let Some(facing) = at_home(ch, points) {
                        ch.state = CharacterState::Type;
                        ch.dir = facing;
                        let home = ch.home_point_id.clone().expect("checked");
                        claim_point(ch, points, &home);
                        if ch.seat_timer < 0.0 {
                            ch.seat_timer = 0.0;
                        } else {
                            ch.seat_timer = rng.range(SEAT_REST_MIN_SEC, SEAT_REST_MAX_SEC);
                        }
                        ch.wander_count = 0;
                        ch.wander_limit = rng.int(WANDER_MOVES_BEFORE_REST_MIN, WANDER_MOVES_BEFORE_REST_MAX);
                        ch.frame = 0;
                        ch.frame_timer = 0.0;
                        return;
                    }
                    ch.state = CharacterState::Idle;
                    ch.wander_timer = rng.range(WANDER_PAUSE_MIN_SEC, WANDER_PAUSE_MAX_SEC);
                }
                ch.frame = 0;
                ch.frame_timer = 0.0;
                return;
            }

            step_along_path(ch, dt, WALK_SPEED_PX_PER_SEC);

            if ch.is_active && ch.at_point_id.is_some() {
                release_point(ch, points);
            }
            // An agent turned active mid-wander re-routes to its desk.
            if ch.is_active
                && let Some(home) = ch.home_point_id.as_deref().and_then(|h| points.get(h))
            {
                let last = ch.path.back();
                if last.is_none_or(|l| l.col != home.col || l.row != home.row) {
                    let new_path = g.path_to(ch, home.col, home.row);
                    if !new_path.is_empty() {
                        ch.path = new_path;
                        ch.move_progress = 0.0;
                    }
                }
            }
        }
        CharacterState::Sit => {}
    }
}

/// `getCharacterPose`: the only place that reads the station and the tool, so the renderer stays
/// pose-only. `appliance` is the kind of the point held (the server always knows it).
pub fn get_character_pose(
    ch: &Character,
    appliance: Option<ApplianceKind>,
    caps: &ProviderCapabilities,
) -> CharacterPose {
    match ch.state {
        CharacterState::Walk => CharacterPose::Walk,
        CharacterState::Sit => CharacterPose::Sit,
        CharacterState::Type => {
            if is_reading_tool(ch.current_tool.as_deref(), caps) {
                CharacterPose::Reading
            } else {
                CharacterPose::Typing
            }
        }
        CharacterState::Idle => match (ch.at_point_id.as_ref(), appliance) {
            (Some(_), Some(kind)) => CharacterPose::parse(appliance_spec(kind).pose).unwrap_or(CharacterPose::Idle),
            _ => CharacterPose::Idle,
        },
    }
}

/// `releasePoint`: let go of whatever point this character occupies (idempotent).
pub fn release_point(ch: &mut Character, points: &mut Points) {
    let Some(at) = ch.at_point_id.take() else { return };
    if let Some(p) = points.get_mut(&at)
        && p.occupant_id == Some(ch.id)
    {
        p.occupant_id = None;
    }
    ch.at_point_timer = 0.0;
}

/// `claimPoint`: take a point if free or already ours. The one rule that makes occupancy symmetric.
pub fn claim_point(ch: &mut Character, points: &mut Points, uid: &str) -> bool {
    match points.get(uid) {
        Some(p) if p.occupant_id.is_none() || p.occupant_id == Some(ch.id) => {}
        _ => return false,
    }
    if ch.at_point_id.as_deref().is_some_and(|a| a != uid) {
        release_point(ch, points);
    }
    if let Some(p) = points.get_mut(uid) {
        p.occupant_id = Some(ch.id);
    }
    ch.at_point_id = Some(uid.to_owned());
    true
}
