//! The human command surface of `officeState.ts`. Every command goes through `human_pawn` (or
//! `walking_pawn`): applicability stated ONCE — ten copies of `if (!ch.isPlayer)` is where the
//! eleventh forgets. Callers pass the id from the SESSION, never from a payload.

use std::collections::HashSet;

use pa_race::jsmath;
use pa_world::layout::{Action, PlacedFurniture};

use super::{ActionArrival, OfficeState};
use crate::constants::*;
use crate::engine::characters::{claim_point, create_character, release_point};
use crate::engine::entity::{snap_to_tile, step_along_path, tile_center};
use crate::layout::furniture_catalog::{effective_action, entry_for, is_click_action};
use crate::layout::tile_map::{can_step, find_path, is_walkable, nearest_walkable_tile};
use crate::types::*;

impl OfficeState {
    /// `humanPawn`: the pawn, only if a HUMAN drives it.
    pub fn human_pawn(&self, id: i32) -> Option<&Character> {
        self.characters
            .get(&id)
            .filter(|c| c.controller == ControllerKind::Human)
    }

    fn human_index(&self, id: i32) -> Option<usize> {
        let i = self.characters.get_index_of(&id)?;
        (self.characters[i].controller == ControllerKind::Human).then_some(i)
    }

    /// `walkingPawn`: a human's, and not one currently driving.
    fn walking_index(&self, id: i32) -> Option<usize> {
        let i = self.human_index(id)?;
        self.kart_of(id).is_none().then_some(i)
    }

    /// `addPlayer`: a HUMAN pawn at a free tile (the requested one when free). Returns its id.
    pub fn add_player(
        &mut self,
        preferred_skin: Option<&str>,
        name: Option<&str>,
        spawn_at: Option<Tile>,
        owner_id: Option<&str>,
    ) -> i32 {
        let id = self.next_player_id;
        self.next_player_id += 1;
        let skin = match preferred_skin {
            Some(s) => s.to_owned(),
            None => self.pick_diverse_skin(),
        };
        let mut ch = create_character(id, &skin, None, None, &mut self.rng);
        ch.controller = ControllerKind::Human;
        ch.held_dir = None;
        ch.is_active = false;
        ch.state = CharacterState::Idle;
        if let Some(n) = name.filter(|n| !n.is_empty()) {
            ch.folder_name = Some(n.to_owned());
        }
        // The account, separately from the name shown (a display name is not a key).
        if let Some(o) = owner_id.filter(|o| !o.is_empty()) {
            ch.owner_id = Some(o.to_owned());
        }
        let spawn = self.find_free_spawn_tile(spawn_at);
        ch.tile_col = spawn.col;
        ch.tile_row = spawn.row;
        (ch.x, ch.y) = tile_center(spawn.col, spawn.row);
        self.begin_warp(&mut ch, WarpPhase::Spawn);
        self.characters.insert(id, ch);
        // Their car straight away, not on the next tick.
        self.sync_player_karts();
        id
    }

    /// `playerSpot`: what a returning viewer resumes from — read off the character, never tracked.
    pub fn player_spot(&self, id: i32) -> Option<PlayerSpot> {
        let ch = self.human_pawn(id)?;
        let mut spot = PlayerSpot {
            col: ch.tile_col,
            row: ch.tile_row,
            dir: ch.dir,
            ..PlayerSpot::default()
        };
        if let Some(p) = &ch.at_point_id {
            spot.point_id = Some(p.clone());
        } else if ch.state == CharacterState::Sit {
            spot.sit = true;
        }
        spot.afk = ch.afk;
        Some(spot)
    }

    /// `resumePlayer`: put a player back as far as the world still allows.
    pub fn resume_player(&mut self, id: i32, spot: &PlayerSpot) {
        let Some(i) = self.human_index(id) else { return };
        {
            let ch = &mut self.characters[i];
            ch.dir = spot.dir;
            ch.afk = spot.afk;
        }
        let point = spot.point_id.as_deref().and_then(|p| self.points.get(p)).cloned();
        if let Some(point) = point
            && (point.occupant_id.is_none() || point.occupant_id == Some(id))
        {
            let ch = &mut self.characters[i];
            place_player_at(ch, point.col, point.row);
            ch.dir = point.facing_dir;
            claim_point(ch, &mut self.points, &point.uid);
            // Players hold a pose until they move — no countdown.
            ch.at_point_timer = 0.0;
            ch.state = if point.posture == Posture::Sit {
                CharacterState::Sit
            } else {
                CharacterState::Idle
            };
            return;
        }
        if self.tile_free_for_resume(id, spot.col, spot.row) {
            place_player_at(&mut self.characters[i], spot.col, spot.row);
        }
        if spot.sit {
            self.characters[i].state = CharacterState::Sit;
        }
    }

    /// `tileFreeForResume`: walkable now, nobody else standing there (meeting areas allowed).
    fn tile_free_for_resume(&self, id: i32, col: i32, row: i32) -> bool {
        if !is_walkable(col, row, &self.tile_map, &self.blocked_tiles) {
            return false;
        }
        if self
            .characters
            .values()
            .any(|o| o.id != id && o.tile_col == col && o.tile_row == row)
        {
            return false;
        }
        !self.pets.values().any(|p| p.tile_col == col && p.tile_row == row)
    }

    /// `findFreeSpawnTile`: the preferred tile if free, else rings around it, else random probes
    /// over the spawn pool, else the exhaustive filter — never inside a meeting area.
    #[doc(hidden)]
    pub fn find_free_spawn_tile(&mut self, preferred: Option<Tile>) -> Tile {
        let mut occupied: HashSet<(i32, i32)> = HashSet::new();
        for ch in self.characters.values() {
            occupied.insert((ch.tile_col, ch.tile_row));
        }
        for p in self.pets.values() {
            occupied.insert((p.tile_col, p.tile_row));
        }
        let is_free = |s: &Self, t: Tile| {
            is_walkable(t.col, t.row, &s.tile_map, &s.blocked_tiles)
                && !occupied.contains(&(t.col, t.row))
                && !s.footprint_uids.contains_key(&(t.col, t.row))
                && s.area_id_at(t.col, t.row).is_none()
        };
        if let Some(p) = preferred {
            if is_free(self, p) {
                return p;
            }
            // A busy arrival spreads into the cells around it, nearest ring first.
            let spread = SPAWN_SPREAD_TILES as i32;
            for r in 1..=spread {
                for dr in -r..=r {
                    for dc in -r..=r {
                        if dc.abs().max(dr.abs()) != r {
                            continue;
                        }
                        let near = Tile::new(p.col + dc, p.row + dr);
                        if is_free(self, near) {
                            return near;
                        }
                    }
                }
            }
        }
        let n = self.spawnable_pool.len();
        for _ in 0..SPAWN_PROBE_TRIES {
            if n == 0 {
                break;
            }
            let t = self.spawnable_pool[self.rng.index(n)];
            if is_free(self, t) {
                return t;
            }
        }
        let free: Vec<Tile> = self
            .spawnable_pool
            .iter()
            .copied()
            .filter(|t| is_free(self, *t))
            .collect();
        let pool: &[Tile] = if !free.is_empty() {
            &free
        } else if !self.spawnable_pool.is_empty() {
            &self.spawnable_pool
        } else {
            &self.walkable_tiles
        };
        if pool.is_empty() {
            return Tile::new(1, 1);
        }
        let i = self.rng.index(pool.len());
        pool[i]
    }

    /// `removePlayer`: immediate — and the claim released (a ghost id never releases it) and the
    /// car retired from the race with them.
    pub fn remove_player(&mut self, id: i32) {
        if self.selected_agent_id == Some(id) {
            self.selected_agent_id = None;
        }
        if self.camera_follow_id == Some(id) {
            self.camera_follow_id = None;
        }
        if let Some(mut ch) = self.characters.shift_remove(&id) {
            release_point(&mut ch, &mut self.points);
        }
        let gone: Vec<i32> = self
            .karts
            .values()
            .filter(|k| k.owner_id == Some(id) || k.driver_id == Some(id))
            .map(|k| k.id)
            .collect();
        for kid in gone {
            pa_race::race_state::retire_kart(&mut self.race, kid);
            self.racers.shift_remove(&id);
            self.karts.shift_remove(&kid);
        }
    }

    /// `cancelPendingIntents`: one place, because six commands cancel them.
    fn cancel_pending_intents(ch: &mut Character) {
        ch.pending_action = None;
        ch.pending_appliance = None;
        ch.pending_board = None;
    }

    /// `walkPlayer`: click-to-move. A click on an obstacle walks up to it; a click on no tile at
    /// all is a no-op. Routes around tile actions when a detour exists.
    pub fn walk_player(&mut self, id: i32, col: i32, row: i32) -> bool {
        let Some(i) = self.walking_index(id) else { return false };
        if !self.tile_map.in_bounds(col, row) || self.tile_map.get(col, row) == VOID {
            return false;
        }
        let Some(target) = nearest_walkable_tile(col, row, &self.tile_map, &self.blocked_tiles) else {
            return false;
        };
        let ch = &self.characters[i];
        let path = find_path(
            ch.tile_col,
            ch.tile_row,
            target.col,
            target.row,
            &self.tile_map,
            &self.blocked_tiles,
            Some(&self.action_tile_keys),
            self.layout.walls.as_ref(),
            None,
        );
        if path.is_empty() {
            return false;
        }
        let ch = &mut self.characters[i];
        ch.held_dir = None;
        ch.pending_sit_facing = None;
        Self::cancel_pending_intents(ch);
        ch.afk = false;
        ch.path = path;
        ch.move_progress = 0.0;
        ch.state = CharacterState::Walk;
        ch.frame = 0;
        ch.frame_timer = 0.0;
        true
    }

    /// `warpPlayer`: despawn → reposition → spawn, never deleted. Strictly walkable targets only.
    pub fn warp_player(&mut self, id: i32, col: i32, row: i32) -> bool {
        let Some(i) = self.walking_index(id) else { return false };
        if !is_walkable(col, row, &self.tile_map, &self.blocked_tiles) {
            return false;
        }
        let mut ch = std::mem::take(&mut self.characters[i]);
        if ch.at_point_id.is_some() {
            release_point(&mut ch, &mut self.points);
        }
        if let Some(h) = ch.home_point_id.take()
            && let Some(home) = self.points.get_mut(&h)
            && home.occupant_id == Some(ch.id)
        {
            home.occupant_id = None;
        }
        ch.held_dir = None;
        ch.pending_sit_facing = None;
        Self::cancel_pending_intents(&mut ch);
        ch.afk = false;
        ch.path.clear();
        ch.bubble_type = None;
        // You arrive on your feet, not sitting on thin air.
        ch.state = CharacterState::Idle;
        ch.pending_warp = Some(Tile::new(col, row));
        if ch.matrix_effect != Some(WarpPhase::Despawn) {
            self.begin_warp(&mut ch, WarpPhase::Despawn);
        }
        self.characters[i] = ch;
        true
    }

    /// `sitPlayerAt`: walk to a seat and sit, claiming it on ARRIVAL.
    pub fn sit_player_at(&mut self, id: i32, col: i32, row: i32) -> bool {
        let Some(i) = self.walking_index(id) else { return false };
        let Some(point) = self
            .points
            .values()
            .find(|p| p.posture == Posture::Sit && p.col == col && p.row == row)
            .cloned()
        else {
            return false;
        };
        if point.occupant_id.is_some() && point.occupant_id != Some(id) {
            return false;
        }
        {
            let ch = &mut self.characters[i];
            ch.held_dir = None;
            ch.afk = false;
            Self::cancel_pending_intents(ch);
        }
        if self.characters[i].tile_col == col && self.characters[i].tile_row == row {
            let ch = &mut self.characters[i];
            ch.path.clear();
            ch.move_progress = 0.0;
            snap_to_tile(ch);
            ch.dir = point.facing_dir;
            ch.state = CharacterState::Sit;
            ch.pending_sit_facing = None;
            claim_point(ch, &mut self.points, &point.uid);
            return true;
        }
        let had = self.unblock(Some((col, row)));
        let ch = &self.characters[i];
        let path = find_path(
            ch.tile_col,
            ch.tile_row,
            col,
            row,
            &self.tile_map,
            &self.blocked_tiles,
            None,
            self.layout.walls.as_ref(),
            None,
        );
        self.reblock(had);
        if path.is_empty() {
            return false;
        }
        let ch = &mut self.characters[i];
        ch.path = path;
        ch.move_progress = 0.0;
        ch.state = CharacterState::Walk;
        ch.pending_sit_facing = Some(point.facing_dir);
        ch.pending_sit_point_id = Some(point.uid);
        true
    }

    /// `setPlayerDir`: hold (or release, with None) a WASD direction.
    pub fn set_player_dir(&mut self, id: i32, dir: Option<Direction>) -> bool {
        let Some(i) = self.walking_index(id) else { return false };
        let ch = &mut self.characters[i];
        if dir.is_some() && ch.state == CharacterState::Sit {
            ch.state = CharacterState::Idle;
        }
        if dir.is_some() {
            ch.pending_sit_facing = None;
            Self::cancel_pending_intents(ch);
            ch.afk = false;
        }
        ch.held_dir = dir;
        // Keep the in-progress step so the avatar is not stranded mid-tile.
        if dir.is_some() && ch.path.len() > 1 {
            ch.path.truncate(1);
        }
        true
    }

    /// `setPlayerSit`: the sit-in-place toggle.
    pub fn set_player_sit(&mut self, id: i32, sit: bool) -> bool {
        let Some(i) = self.human_index(id) else { return false };
        let ch = &mut self.characters[i];
        if sit {
            ch.path.clear();
            ch.held_dir = None;
            ch.pending_sit_facing = None;
            Self::cancel_pending_intents(ch);
            ch.move_progress = 0.0;
            snap_to_tile(ch);
            ch.state = CharacterState::Sit;
            release_point(ch, &mut self.points);
        } else if ch.state == CharacterState::Sit {
            ch.state = CharacterState::Idle;
        }
        true
    }

    /// `setPlayerAfk`: toggle (None) or set; None when the id is not a player's.
    pub fn set_player_afk(&mut self, id: i32, on: Option<bool>) -> Option<bool> {
        let i = self.human_index(id)?;
        let ch = &mut self.characters[i];
        ch.afk = on.unwrap_or(!ch.afk);
        Some(ch.afk)
    }

    /// `tryStepHeldDir`: one step the held way if `can_step` allows (a wall is an EDGE, so
    /// `is_walkable` would let WASD walk through every wall), else just face it.
    fn try_step_held_dir(&self, ch: &mut Character) {
        let Some(d) = ch.held_dir else { return };
        let (dc, dr) = match d {
            Direction::Left => (-1, 0),
            Direction::Right => (1, 0),
            Direction::Up => (0, -1),
            Direction::Down => (0, 1),
        };
        let (col, row) = (ch.tile_col + dc, ch.tile_row + dr);
        if !can_step(
            ch.tile_col,
            ch.tile_row,
            col,
            row,
            &self.tile_map,
            &self.blocked_tiles,
            self.layout.walls.as_ref(),
        ) {
            ch.dir = d;
            return;
        }
        ch.path.clear();
        ch.path.push_back(Tile::new(col, row));
        ch.move_progress = 0.0;
    }

    /// `walkPlayerToKart`: walk over and get in on arrival (re-checked then).
    pub fn walk_player_to_kart(&mut self, id: i32, kart_id: i32) -> bool {
        let Some(i) = self.human_index(id) else { return false };
        let Some(kart) = self.karts.get(&kart_id) else {
            return false;
        };
        if kart.driver_id.is_some() || kart.owner_id != Some(id) {
            return false;
        }
        if self.kart_of(id).is_some() {
            return false;
        }
        let (kx, ky) = (kart.x, kart.y);
        if self.board_kart(id, None, Some(kart_id)) {
            return true;
        }
        let col = (kx / TILE_SIZE as f64).floor() as i32;
        let row = (ky / TILE_SIZE as f64).floor() as i32;
        let mut around: Vec<(i32, i32)> = Vec::with_capacity(24);
        for dr in -2..=2 {
            for dc in -2..=2 {
                if dc != 0 || dr != 0 {
                    around.push((col + dc, row + dr));
                }
            }
        }
        // A stable sort by distance, as Array.prototype.sort is.
        around.sort_by(|a, b| {
            let da = jsmath::hypot((a.0 - col) as f64, (a.1 - row) as f64);
            let db = jsmath::hypot((b.0 - col) as f64, (b.1 - row) as f64);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        });
        for (sc, sr) in around {
            if !is_walkable(sc, sr, &self.tile_map, &self.blocked_tiles) {
                continue;
            }
            let ch = &self.characters[i];
            if sc == ch.tile_col && sr == ch.tile_row {
                continue;
            }
            let path = find_path(
                ch.tile_col,
                ch.tile_row,
                sc,
                sr,
                &self.tile_map,
                &self.blocked_tiles,
                None,
                self.layout.walls.as_ref(),
                None,
            );
            if path.is_empty() {
                continue;
            }
            let ch = &mut self.characters[i];
            Self::cancel_pending_intents(ch);
            ch.path = path;
            ch.move_progress = 0.0;
            ch.state = CharacterState::Walk;
            ch.pending_board = Some(kart_id);
            return true;
        }
        false
    }

    /// `walkPlayerToAction`: to one of the approach tiles around a CLICK action at an anchor —
    /// topmost of the click candidates (zOffset, then later in the list); fire at once if there.
    pub fn walk_player_to_action(&mut self, id: i32, anchor_col: i32, anchor_row: i32) -> bool {
        let Some(i) = self.human_index(id) else { return false };
        let mut candidates: Vec<(usize, &PlacedFurniture)> = self
            .layout
            .furniture
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                f.col == anchor_col
                    && f.row == anchor_row
                    && is_click_action(effective_action(f, entry_for(&self.catalog, f).as_ref()))
            })
            .collect();
        candidates.sort_by(|(ia, a), (ib, b)| {
            let (ao, bo) = (a.z_offset.unwrap_or(0.0), b.z_offset.unwrap_or(0.0));
            if ao != bo {
                return bo.partial_cmp(&ao).unwrap_or(std::cmp::Ordering::Equal);
            }
            ib.cmp(ia)
        });
        let Some((_, item)) = candidates.first() else {
            return false;
        };
        let entry = entry_for(&self.catalog, item);
        let Some(action) = effective_action(item, entry.as_ref()).cloned() else {
            return false;
        };
        let (fw, fh) = entry.map_or((1, 1), |e| (e.footprint_w, e.footprint_h));
        let sides = item.approach_sides.clone();
        {
            let ch = &mut self.characters[i];
            ch.held_dir = None;
            ch.pending_sit_facing = None;
            Self::cancel_pending_intents(ch);
        }
        let approaches = self.compute_approach_tiles(anchor_col, anchor_row, fw, fh, sides.as_deref());
        let (cc, cr) = (self.characters[i].tile_col, self.characters[i].tile_row);
        if let Some(&(_, _, facing)) = approaches.iter().find(|a| a.0 == cc && a.1 == cr) {
            self.characters[i].dir = facing;
            self.pending_action_arrivals.push(ActionArrival {
                id,
                action,
                col: anchor_col,
                row: anchor_row,
            });
            return true;
        }
        if approaches.is_empty() {
            return false;
        }
        let reachable: Vec<((i32, i32, Direction), Path)> = approaches
            .iter()
            .map(|a| {
                (
                    *a,
                    find_path(
                        cc,
                        cr,
                        a.0,
                        a.1,
                        &self.tile_map,
                        &self.blocked_tiles,
                        None,
                        self.layout.walls.as_ref(),
                        None,
                    ),
                )
            })
            .filter(|(_, p)| !p.is_empty())
            .collect();
        if reachable.is_empty() {
            return false;
        }
        let k = self.rng.index(reachable.len());
        let (a, path) = reachable.into_iter().nth(k).expect("index in range");
        let ch = &mut self.characters[i];
        ch.path = path;
        ch.move_progress = 0.0;
        ch.state = CharacterState::Walk;
        ch.pending_action = Some(PendingAction {
            action,
            col: anchor_col,
            row: anchor_row,
            facing: a.2,
        });
        true
    }

    /// `useAppliance`: walk to one of an appliance's stand points and hold the pose (players hold
    /// it until they move — no timer).
    pub fn use_appliance(&mut self, id: i32, anchor_col: i32, anchor_row: i32) -> bool {
        let Some(i) = self.human_index(id) else { return false };
        let item = self.layout.furniture.iter().find(|f| {
            f.col == anchor_col
                && f.row == anchor_row
                && matches!(
                    effective_action(f, entry_for(&self.catalog, f).as_ref()),
                    Some(Action::Appliance { .. })
                )
        });
        let Some(item) = item else { return false };
        let prefix = format!("station:{}:", item.uid);
        let spots: Vec<(String, InteractionPoint)> = self
            .points
            .iter()
            .filter(|(uid, _)| uid.starts_with(&prefix))
            .map(|(u, p)| (u.clone(), p.clone()))
            .collect();
        if spots.is_empty() {
            return false;
        }
        {
            let ch = &mut self.characters[i];
            ch.held_dir = None;
            ch.pending_sit_facing = None;
            ch.pending_action = None;
            ch.pending_board = None;
        }
        let (cc, cr) = (self.characters[i].tile_col, self.characters[i].tile_row);
        if let Some((uid, s)) = spots.iter().find(|(_, s)| s.col == cc && s.row == cr) {
            let ch = &mut self.characters[i];
            ch.dir = s.facing_dir;
            ch.at_point_id = Some(uid.clone());
            ch.at_point_timer = 0.0;
            ch.pending_appliance = None;
            if let Some(p) = self.points.get_mut(uid) {
                p.occupant_id = Some(id);
            }
            return true;
        }
        let reachable: Vec<(String, InteractionPoint, Path)> = spots
            .into_iter()
            .map(|(uid, s)| {
                let p = find_path(
                    cc,
                    cr,
                    s.col,
                    s.row,
                    &self.tile_map,
                    &self.blocked_tiles,
                    None,
                    self.layout.walls.as_ref(),
                    None,
                );
                (uid, s, p)
            })
            .filter(|(_, _, p)| !p.is_empty())
            .collect();
        if reachable.is_empty() {
            return false;
        }
        let free: Vec<&(String, InteractionPoint, Path)> =
            reachable.iter().filter(|r| r.1.occupant_id.is_none()).collect();
        let pool: Vec<&(String, InteractionPoint, Path)> = if free.is_empty() {
            reachable.iter().collect()
        } else {
            free
        };
        let k = self.rng.index(pool.len());
        let (uid, s, path) = pool[k].clone();
        let ch = &mut self.characters[i];
        ch.path = path;
        ch.move_progress = 0.0;
        ch.state = CharacterState::Walk;
        ch.pending_appliance = Some(PendingAppliance {
            station_uid: uid,
            facing: s.facing_dir,
        });
        true
    }

    /// `updatePlayerMovement`: click-to-walk feeds a path, WASD a held direction; arrivals fire
    /// their intents. Returns a kart to board when the walk was aimed at one (boarding needs the
    /// character back in the map, so the caller does it).
    pub(super) fn update_player_movement(&mut self, ch: &mut Character, dt: f64) -> Option<i32> {
        if ch.state == CharacterState::Sit {
            return None;
        }
        // A new walk ends any appliance pose: players skip the agent FSM that would release it.
        if ch.at_point_id.is_some() && !ch.path.is_empty() {
            release_point(ch, &mut self.points);
        }
        if ch.path.is_empty() {
            self.try_step_held_dir(ch);
        }
        if ch.path.is_empty() {
            if ch.state != CharacterState::Idle {
                ch.state = CharacterState::Idle;
            }
            return None;
        }
        ch.state = CharacterState::Walk;
        ch.frame_timer += dt;
        step_along_path(ch, dt, WALK_SPEED_PX_PER_SEC);
        if !ch.path.is_empty() {
            return None;
        }
        snap_to_tile(ch);
        // Chain the next held step so continuous walking has no idle frame per tile.
        self.try_step_held_dir(ch);
        if !ch.path.is_empty() {
            return None;
        }
        if let Some(want) = ch.pending_board.take() {
            ch.state = CharacterState::Idle;
            return self.karts.get(&want).filter(|k| k.driver_id.is_none()).map(|_| want);
        }
        if let Some(pa) = ch.pending_action.take() {
            ch.dir = pa.facing;
            ch.state = CharacterState::Idle;
            self.pending_action_arrivals.push(ActionArrival {
                id: ch.id,
                action: pa.action,
                col: pa.col,
                row: pa.row,
            });
            return None;
        }
        if let Some(app) = ch.pending_appliance.take() {
            ch.dir = app.facing;
            ch.state = CharacterState::Idle;
            if let Some(p) = self.points.get_mut(&app.station_uid) {
                p.occupant_id = Some(ch.id);
            }
            ch.at_point_id = Some(app.station_uid);
            ch.at_point_timer = 0.0;
            return None;
        }
        if let Some(facing) = ch.pending_sit_facing {
            // Claimed HERE: somebody may have taken it meanwhile, and then we just stand.
            let target = ch.pending_sit_point_id.take();
            let free = target
                .as_deref()
                .and_then(|t| self.points.get(t))
                .is_none_or(|p| p.occupant_id.is_none() || p.occupant_id == Some(ch.id));
            if free {
                ch.dir = facing;
                ch.state = CharacterState::Sit;
                if let Some(t) = target.filter(|t| self.points.contains_key(t)) {
                    claim_point(ch, &mut self.points, &t);
                }
            } else {
                ch.state = CharacterState::Idle;
            }
            ch.pending_sit_facing = None;
            return None;
        }
        ch.state = CharacterState::Idle;
        // Came to rest on a portal or a tile action: fire once, on arrival only.
        if self.portal_tiles.contains(ch.tile_col, ch.tile_row) {
            self.pending_action_arrivals.push(ActionArrival {
                id: ch.id,
                action: Action::Portal,
                col: ch.tile_col,
                row: ch.tile_row,
            });
        }
        if let Some(a) = self.layout.tile_action(ch.tile_col, ch.tile_row)
            && !matches!(a, Action::MeetingRoom { .. })
        {
            self.pending_action_arrivals.push(ActionArrival {
                id: ch.id,
                action: a.clone(),
                col: ch.tile_col,
                row: ch.tile_row,
            });
        }
        None
    }
}

/// `placePlayerAt`: onto a tile outright — a resume, not movement.
fn place_player_at(ch: &mut Character, col: i32, row: i32) {
    ch.tile_col = col;
    ch.tile_row = row;
    ch.path.clear();
    ch.move_progress = 0.0;
    snap_to_tile(ch);
}
