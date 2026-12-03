//! What the pet FSM asks of the world (`officeState.ts`'s pet half): affordances, targets,
//! claims, the chase/flee geometry, the scuffle pairing, and spawning. Here because these
//! questions need every pet's position and the occupancy model, which only OfficeState has.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use pa_world::layout::PlacedFurniture;

use super::{OfficeState, PetDecider, PetSpawnFilter};
use crate::constants::*;
use crate::engine::pets::{
    PetAffordances, PetCtx, PetTarget, PetTargetSpec, begin_pet_despawn, begin_scuffle_side, create_pet,
    end_scuffle_alone, pet_pose, pick_reachable, update_pet,
};
use crate::layout::furniture_catalog::{Resolved, entry_for, resolve_pet_can_sit_on};
use crate::layout::tile_map::{DIRS_4, can_step, find_path, is_walkable};
use crate::pet_brain::{PetBlackboard, PetBrain};
use crate::rng::Rng;
use crate::types::*;

/// A finished fight, by pet SLOT (`dog_0`) — a slot has a name, an instance lives ten minutes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScuffleResult {
    pub winner: String,
    pub loser: String,
}

/// `fleesFrom(kind)` for the live table, derived once.
fn flee_kinds(kind: PetKind) -> &'static [PetKind] {
    static TABLE: OnceLock<[Vec<PetKind>; 3]> = OnceLock::new();
    let t = TABLE.get_or_init(|| PetKind::ALL.map(|k| flees_from(k, &CHASES)));
    &t[kind as usize]
}

impl OfficeState {
    /// `setPetDecider`: inject the brain (None clears it; the built-in sit roll then runs).
    pub fn set_pet_decider(&mut self, f: Option<PetDecider>) {
        self.pet_decide = f;
    }

    /// The server's standard decider (SimRoom): wants rolled from the engine's random source,
    /// then the behaviour tree over them and the affordances.
    pub fn use_pet_brain(&mut self) {
        let mut brain = PetBrain::new();
        self.pet_decide = Some(Box::new(move |_pet, aff, rng: &mut Rng| {
            brain.decide(PetBlackboard {
                wants_to_rest: rng.random() < PET_SIT_CHANCE,
                wants_coffee: rng.random() < PET_DRINK_CHANCE,
                wants_talk: rng.random() < PET_TALK_CHANCE,
                can_rest: aff.can_rest,
                can_chase: aff.can_chase,
                threatened: aff.threatened,
                can_drink: aff.can_drink,
                can_talk: aff.can_talk,
            })
        }));
    }

    /// `computePetAffordances`: existence checks only — reachability is the target search's.
    pub fn compute_pet_affordances(&self, pet: &Pet) -> PetAffordances {
        let b = self.sprites.pet_config(pet.kind, pet.variant).behaviors;
        PetAffordances {
            can_rest: b.rest && self.has_rest_affordance(),
            can_chase: self.chase_quarry_for(pet).is_some(),
            threatened: self.hunter_near(pet).is_some(),
            can_drink: b.feed_drink && self.has_free_appliance(&APPLIANCES_FOR_PET),
            can_talk: b.talk && self.has_talkable_agent(),
        }
    }

    /// `hasTalkableAgent`.
    fn has_talkable_agent(&self) -> bool {
        self.characters.values().any(|c| {
            !c.is_subagent && c.matrix_effect != Some(WarpPhase::Despawn) && !self.pet_talk_claims.contains(&c.id)
        })
    }

    /// `adjacentApproach`: the first walkable tile beside (col, row), facing back.
    fn adjacent_approach(&self, col: i32, row: i32) -> Option<(i32, i32, Direction)> {
        [
            (col, row - 1, Direction::Down),
            (col, row + 1, Direction::Up),
            (col - 1, row, Direction::Right),
            (col + 1, row, Direction::Left),
        ]
        .into_iter()
        .find(|(c, r, _)| is_walkable(*c, *r, &self.tile_map, &self.blocked_tiles))
    }

    /// `hasRestAffordance`: a free seat, or a perch with a free column.
    fn has_rest_affordance(&self) -> bool {
        if self
            .points
            .values()
            .any(|p| p.posture == Posture::Sit && p.occupant_id.is_none())
        {
            return true;
        }
        let unavailable = self.pet_unavailable_furniture();
        self.layout.furniture.iter().any(|item| {
            let Some(entry) = entry_for(&self.catalog, item) else {
                return false;
            };
            resolve_pet_can_sit_on(item, Some(&entry))
                && !unavailable.contains(item.uid.as_str())
                && self.free_desk_rest_column(item, &entry).is_some()
        })
    }

    /// `freeDeskRestColumn`: the first column with nothing ELSE standing on it, anchored on the
    /// bottom row, with the lift onto the surface.
    fn free_desk_rest_column(&self, item: &PlacedFurniture, entry: &Resolved) -> Option<(i32, i32, f64)> {
        let bottom = item.row + entry.footprint_h - 1;
        'cols: for dc in 0..entry.footprint_w {
            for dr in 0..entry.footprint_h {
                if let Some(v) = self.surface_uids.get(&(item.col + dc, item.row + dr))
                    && v.iter().any(|&j| self.layout.furniture[j].uid != item.uid)
                {
                    continue 'cols;
                }
            }
            return Some((item.col + dc, bottom, entry.height - TILE_SIZE as f64));
        }
        None
    }

    /// `chaseQuarryFor`: switch on, cooldown spent, a catchable quarry in shoo range. One place,
    /// because the affordance and the walking interrupt both ask.
    fn chase_quarry_for(&self, pet: &Pet) -> Option<&Pet> {
        let b = self.sprites.pet_config(pet.kind, pet.variant).behaviors;
        if !b.chase || pet.chase_cooldown > 0.0 {
            return None;
        }
        let quarry = self.nearest_living_pet_of_kinds(pet, hunts(pet.kind, &CHASES), PET_SHOO_RADIUS_TILES)?;
        // Hidden from the hunter's INTENT, not merely from the catch.
        Self::catchable(quarry).then_some(quarry)
    }

    /// `catchable`: not in a cloud, not in the beat after one, not cooling down.
    fn catchable(pet: &Pet) -> bool {
        if matches!(pet.state, PetState::Scuffle | PetState::Win | PetState::Lose) {
            return false;
        }
        pet.chase_cooldown <= 0.0
    }

    /// `hunterNear`: fleeing is NOT gated by the cooldown — unavailable for a brawl is not safe.
    fn hunter_near(&self, pet: &Pet) -> Option<&Pet> {
        let b = self.sprites.pet_config(pet.kind, pet.variant).behaviors;
        if !b.flee {
            return None;
        }
        self.nearest_living_pet_of_kinds(pet, flee_kinds(pet.kind), PET_SHOO_RADIUS_TILES)
    }

    /// `reactionOpportunity`: running beats hunting, the brain's own order.
    fn reaction_opportunity(&mut self, pet: &mut Pet) -> Option<(Reaction, Path)> {
        let action = if self.hunter_near(pet).is_some() {
            Reaction::Flee
        } else if self.chase_quarry_for(pet).is_some() {
            Reaction::Chase
        } else {
            return None;
        };
        let a = if action == Reaction::Chase {
            PetAction::Chase
        } else {
            PetAction::Flee
        };
        let path = self.navigate_pet_reaction(pet, a)?;
        (!path.is_empty()).then_some((action, path))
    }

    /// `resolveScuffles`: unpair orphans, then let actively-chasing hunters catch. Once per tick.
    fn resolve_scuffles(&mut self) {
        let paired = |p: &Pet| matches!(p.state, PetState::Scuffle | PetState::Win | PetState::Lose);
        for i in 0..self.pets.len() {
            let pet = &self.pets[i];
            if !paired(pet) {
                continue;
            }
            let ok = pet
                .scuffle_partner_id
                .and_then(|pid| self.pets.get(&pid))
                .is_some_and(|partner| paired(partner) && partner.scuffle_partner_id == Some(pet.id));
            if !ok {
                end_scuffle_alone(&mut self.pets[i]);
            }
        }
        for i in 0..self.pets.len() {
            let hunter = &self.pets[i];
            if hunter.reaction != Some(Reaction::Chase) || hunter.state == PetState::Scuffle {
                continue;
            }
            // Checked here as well as in the affordance: the affordance only ADVISES.
            if hunter.chase_cooldown > 0.0 {
                continue;
            }
            let Some(quarry) =
                self.nearest_living_pet_of_kinds(hunter, hunts(hunter.kind, &CHASES), PET_CATCH_RADIUS_TILES)
            else {
                continue;
            };
            if !Self::catchable(quarry) {
                continue;
            }
            let (qi, qid, qt) = (
                self.pets.get_index_of(&quarry.id).expect("live"),
                quarry.id,
                (quarry.tile_col, quarry.tile_row),
            );
            let (hid, ht) = (hunter.id, (hunter.tile_col, hunter.tile_row));
            let hunter_wins = self.rng.random() < PET_HUNTER_WIN_CHANCE;
            begin_scuffle_side(&mut self.pets[i], qid, qt, hunter_wins);
            begin_scuffle_side(&mut self.pets[qi], hid, ht, !hunter_wins);
        }
    }

    /// `nearestLivingPetOfKinds`: Chebyshev, within `radius`, not spawning or despawning.
    fn nearest_living_pet_of_kinds(&self, pet: &Pet, kinds: &[PetKind], radius: i32) -> Option<&Pet> {
        if kinds.is_empty() {
            return None;
        }
        let mut best = None;
        let mut best_dist = radius + 1;
        for other in self.pets.values() {
            if other.id == pet.id || !kinds.contains(&other.kind) {
                continue;
            }
            if matches!(other.state, PetState::Spawn | PetState::Despawn) {
                continue;
            }
            let d = (other.tile_col - pet.tile_col)
                .abs()
                .max((other.tile_row - pet.tile_row).abs());
            if d <= radius && d < best_dist {
                best = Some(other);
                best_dist = d;
            }
        }
        best
    }

    /// `fleePathFrom`: away from ONE named pet.
    fn flee_path_from(&mut self, pet: &mut Pet, other_id: Option<i32>) -> Option<Path> {
        let other = other_id.and_then(|o| self.pets.get(&o))?;
        let from = (other.tile_col, other.tile_row);
        self.path_away_from(pet, from)
    }

    /// `navigatePetReaction`: through the intent's own two questions, so a chase ENDS the moment
    /// its quarry becomes protected. The chase is bounded to `PET_CHASE_RANGE_TILES` steps.
    #[doc(hidden)]
    pub fn navigate_pet_reaction(&mut self, pet: &mut Pet, action: PetAction) -> Option<Path> {
        match action {
            PetAction::Chase => {
                let q = self.chase_quarry_for(pet)?;
                let path = find_path(
                    pet.tile_col,
                    pet.tile_row,
                    q.tile_col,
                    q.tile_row,
                    &self.tile_map,
                    &self.blocked_tiles,
                    None,
                    self.layout.walls.as_ref(),
                    Some(PET_CHASE_RANGE_TILES as u32),
                );
                (!path.is_empty()).then_some(path)
            }
            PetAction::Flee => {
                let h = self.hunter_near(pet)?;
                let from = (h.tile_col, h.tile_row);
                self.path_away_from(pet, from)
            }
            _ => None,
        }
    }

    /// `pathAwayFrom`: a DASH along an axis that increases the Chebyshev distance (the held
    /// heading first, never its reverse), else ONE flood fill bounded by the flee range in steps.
    /// `can_step` is the arbiter — a wall is an edge, not a tile.
    #[doc(hidden)]
    pub fn path_away_from(&mut self, pet: &mut Pet, from: (i32, i32)) -> Option<Path> {
        let dist = |c: i32, r: i32| (c - from.0).abs().max((r - from.1).abs());
        let cur = dist(pet.tile_col, pet.tile_row);
        let sgn = |v: i32| {
            if v > 0 {
                1
            } else if v < 0 {
                -1
            } else {
                0
            }
        };
        let dc = match sgn(pet.tile_col - from.0) {
            0 => 1,
            s => s,
        };
        let dr = match sgn(pet.tile_row - from.1) {
            0 => 1,
            s => s,
        };
        let walls = self.layout.walls.as_ref();
        let mut axes: [(i32, i32); 3] = [(0, 0); 3];
        let mut n_axes = 0;
        let held = pet.flee_heading;
        if let Some((hc, hr)) = held
            && dist(pet.tile_col + hc, pet.tile_row + hr) > cur
        {
            axes[n_axes] = (hc, hr);
            n_axes += 1;
        }
        let reverse = held.map(|(hc, hr)| (-hc, -hr));
        let allowed = |sc: i32, sr: i32| reverse.is_none_or(|rv| rv != (sc, sr));
        if (pet.tile_col - from.0).abs() == cur && allowed(dc, 0) {
            axes[n_axes] = (dc, 0);
            n_axes += 1;
        }
        if (pet.tile_row - from.1).abs() == cur && allowed(0, dr) {
            axes[n_axes] = (0, dr);
            n_axes += 1;
        }
        for &(sc, sr) in &axes[..n_axes] {
            let mut dash = Path::new();
            let (mut col, mut row) = (pet.tile_col, pet.tile_row);
            for _ in 0..PET_FLEE_RANGE_TILES {
                let (nc, nr) = (col + sc, row + sr);
                if !can_step(col, row, nc, nr, &self.tile_map, &self.blocked_tiles, walls) {
                    break;
                }
                dash.push_back(Tile::new(nc, nr));
                col = nc;
                row = nr;
            }
            if !dash.is_empty() {
                pet.flee_heading = Some((sc, sr));
                return Some(dash);
            }
        }

        // Cornered: one bounded flood fill gives reachability and the route together.
        let cols = self.layout.cols;
        let start = pet.tile_row * cols + pet.tile_col;
        let mut prev: HashMap<i32, (i32, i32)> = HashMap::new(); // idx → (parent, depth)
        prev.insert(start, (-1, 0));
        let mut queue: Vec<i32> = vec![start];
        let mut best_idx = -1;
        let mut best_d = cur;
        let mut head = 0;
        while head < queue.len() {
            let idx = queue[head];
            head += 1;
            let col = idx.rem_euclid(cols);
            let row = (idx - col) / cols;
            let d = dist(col, row);
            // Farther than the start; the closest such tile wins ties.
            if d > best_d {
                best_d = d;
                best_idx = idx;
            }
            let steps = prev[&idx].1;
            if steps >= PET_FLEE_RANGE_TILES {
                continue;
            }
            for (ddc, ddr) in DIRS_4 {
                // The detour may not START by doubling back either.
                if steps == 0 && !allowed(ddc, ddr) {
                    continue;
                }
                let (nc, nr) = (col + ddc, row + ddr);
                let ni = nr * cols + nc;
                if prev.contains_key(&ni) {
                    continue;
                }
                if !can_step(col, row, nc, nr, &self.tile_map, &self.blocked_tiles, walls) {
                    continue;
                }
                prev.insert(ni, (idx, steps + 1));
                queue.push(ni);
            }
        }
        if best_idx < 0 {
            return None;
        }
        let mut path = Path::new();
        let mut idx = best_idx;
        while idx != start {
            let col = idx.rem_euclid(cols);
            path.push_front(Tile::new(col, (idx - col) / cols));
            idx = prev[&idx].0;
        }
        let first = *path.front()?;
        pet.flee_heading = Some((sgn(first.col - pet.tile_col), sgn(first.row - pet.tile_row)));
        Some(path)
    }

    /// `updatePets`: pair the clouds, tick every pet (lifted out of the map for its own tick, so
    /// the world it asks about is everyone else), record results, delete finished despawns, spawn.
    pub(super) fn update_pets(&mut self, dt: f64) {
        self.resolve_scuffles();
        let mut to_delete: Vec<i32> = Vec::new();
        for i in 0..self.pets.len() {
            let mut pet = std::mem::take(&mut self.pets[i]);
            let was_fighting = pet.state == PetState::Scuffle;
            update_pet(&mut pet, dt, self);
            // SCUFFLE → WIN happens once per fight and only for the winner: counted here.
            if was_fighting
                && pet.state == PetState::Win
                && let Some(loser) = pet.scuffle_partner_id.and_then(|l| self.pets.get(&l))
            {
                self.pending_scuffle_results.push(ScuffleResult {
                    winner: format!("{}_{}", pet.kind.as_str(), pet.variant),
                    loser: format!("{}_{}", loser.kind.as_str(), loser.variant),
                });
            }
            if pet.state == PetState::Despawn && pet.effect_timer >= PET_EFFECT_DURATION_SEC {
                to_delete.push(pet.id);
            }
            self.pets[i] = pet;
        }
        for id in to_delete {
            if let Some(pet) = self.pets.get(&id).cloned() {
                self.release_pet_claim(&pet);
            }
            self.pets.shift_remove(&id);
        }
        self.tick_pet_spawns(dt);
    }

    /// `tickPetSpawns`: each active, allowed variant on its own random interval up to its cap.
    fn tick_pet_spawns(&mut self, dt: f64) {
        if self.walkable_tiles.is_empty() {
            return;
        }
        // A scratch map kept on the world: this runs every tick, and a fresh map per tick is an
        // allocation per tick for an answer bounded by the roster.
        let mut living = std::mem::take(&mut self.pet_living_scratch);
        living.clear();
        for p in self.pets.values() {
            if p.state != PetState::Despawn {
                *living.entry((p.kind, p.variant)).or_default() += 1;
            }
        }
        for kind in PetKind::ALL {
            for v in 0..self.sprites.pet_variant_count(kind) {
                let key = (kind, v);
                let cfg = self.sprites.pet_config(kind, v);
                if !cfg.active || !(self.pet_spawn_filter)(kind, v) {
                    self.pet_spawn_timers.remove(&key); // re-staggers when reactivated
                    continue;
                }
                let mut t = match self.pet_spawn_timers.get(&key) {
                    Some(t) => *t,
                    None => self.rng.range(0.0, cfg.max_sec),
                };
                t -= dt;
                if t <= 0.0 {
                    if living.get(&key).copied().unwrap_or(0) < cfg.max_concurrent {
                        self.spawn_pet_variant(kind, v);
                        *living.entry(key).or_default() += 1;
                    }
                    t = self.rng.range(cfg.min_sec, cfg.max_sec);
                }
                self.pet_spawn_timers.insert(key, t);
            }
        }
        self.pet_living_scratch = living;
    }

    /// `spawnPetVariant`: on a free walkable tile.
    pub fn spawn_pet_variant(&mut self, kind: PetKind, variant: u32) -> Option<i32> {
        if self.walkable_tiles.is_empty() {
            return None;
        }
        let mut occupied: HashSet<(i32, i32)> = HashSet::new();
        for c in self.characters.values() {
            occupied.insert((c.tile_col, c.tile_row));
        }
        for p in self.pets.values() {
            occupied.insert((p.tile_col, p.tile_row));
        }
        let free: Vec<Tile> = self
            .walkable_tiles
            .iter()
            .copied()
            .filter(|t| !occupied.contains(&(t.col, t.row)))
            .collect();
        let pool: &[Tile] = if free.is_empty() { &self.walkable_tiles } else { &free };
        let spawn = pool[self.rng.index(pool.len())];
        let id = self.next_pet_id;
        self.next_pet_id += 1;
        let pet = create_pet(id, kind, variant, spawn, &mut self.rng);
        self.pets.insert(id, pet);
        Some(id)
    }

    /// Place a pet directly (the tests' `createPet` + `pets.set`).
    pub fn insert_pet(&mut self, pet: Pet) {
        self.pets.insert(pet.id, pet);
    }

    /// `despawnPet`.
    pub fn despawn_pet(&mut self, id: i32) {
        let Some(mut pet) = self.pets.get(&id).cloned() else {
            return;
        };
        begin_pet_despawn(&mut pet, |p| self.release_pet_claim(p));
        self.pets.insert(id, pet);
    }

    /// `setPetSpawnFilter`: also despawns the living pets the new filter disallows.
    pub fn set_pet_spawn_filter(&mut self, f: PetSpawnFilter) {
        self.pet_spawn_filter = f;
        let ids: Vec<i32> = self
            .pets
            .values()
            .filter(|p| p.state != PetState::Despawn && !(self.pet_spawn_filter)(p.kind, p.variant))
            .map(|p| p.id)
            .collect();
        for id in ids {
            self.despawn_pet(id);
        }
    }

    /// `releasePetClaim`.
    fn release_pet_claim(&mut self, pet: &Pet) {
        if let Some(s) = &pet.target_seat_id {
            self.pet_seat_claims.remove(s);
        }
        if let Some(f) = &pet.target_furniture_uid {
            self.pet_furniture_claims.remove(f);
        }
        if let Some(s) = &pet.target_station_id {
            self.pet_station_claims.remove(s);
        }
        if let Some(a) = pet.target_agent_id {
            self.pet_talk_claims.remove(&a);
        }
    }

    /// `petUnavailableFurniture`: claimed by a pet, or in use by an active agent facing it —
    /// one pass over the characters, asked once per decision.
    #[doc(hidden)]
    pub fn pet_unavailable_furniture(&self) -> HashSet<&str> {
        let mut out: HashSet<&str> = self.pet_furniture_claims.iter().map(String::as_str).collect();
        for ch in self.characters.values() {
            if !ch.is_active {
                continue;
            }
            let Some(point) = ch.home_point_id.as_deref().and_then(|h| self.points.get(h)) else {
                continue;
            };
            let (dcol, drow) = super::facing_delta(point.facing_dir);
            for d in 1..=AUTO_ON_FACING_DEPTH {
                if let Some(v) = self.footprint_uids.get(&(point.col + dcol * d, point.row + drow * d)) {
                    for &j in v {
                        out.insert(self.layout.furniture[j].uid.as_str());
                    }
                }
            }
        }
        out
    }

    /// `findFreePetTarget`: pick first, path once (`pick_reachable`), claim only the chosen one.
    #[doc(hidden)]
    pub fn find_free_pet_target(&mut self, pet: &Pet, action: PetAction) -> Option<PetTarget> {
        let specs = self.pet_target_specs(pet, action);
        if specs.is_empty() {
            return None;
        }
        let mut rng = std::mem::take(&mut self.rng);
        let picked = pick_reachable(&specs, PET_TARGET_PATH_TRIES, &mut rng, |s| {
            self.path_to_pet_target_tile(pet, s)
        });
        self.rng = rng;
        let (spec, path) = picked?;
        self.claim_pet_target(&spec);
        Some(PetTarget { spec, path })
    }

    /// `petTargetSpecs`: every candidate by the cheap tests alone — never reachability.
    #[doc(hidden)]
    pub fn pet_target_specs(&self, pet: &Pet, action: PetAction) -> Vec<PetTargetSpec> {
        let _ = pet;
        let mut specs = Vec::new();
        if action == PetAction::Drink {
            for (uid, s) in &self.points {
                let Some(app) = s.appliance.filter(|a| APPLIANCES_FOR_PET.contains(a)) else {
                    continue;
                };
                if s.occupant_id.is_some() || self.pet_station_claims.contains(uid) {
                    continue;
                }
                specs.push(PetTargetSpec {
                    kind: AffordanceKind::Station,
                    action: PetAction::Drink,
                    seat_id: None,
                    furniture_uid: None,
                    station_id: Some(uid.clone()),
                    appliance: Some(app),
                    agent_id: None,
                    sit_col: s.col,
                    sit_row: s.row,
                    facing: s.facing_dir,
                    rest_lift: 0.0,
                });
            }
        }
        if action == PetAction::Talk {
            for ch in self.characters.values() {
                if ch.is_subagent
                    || ch.matrix_effect == Some(WarpPhase::Despawn)
                    || self.pet_talk_claims.contains(&ch.id)
                {
                    continue;
                }
                let Some((c, r, facing)) = self.adjacent_approach(ch.tile_col, ch.tile_row) else {
                    continue;
                };
                specs.push(PetTargetSpec {
                    kind: AffordanceKind::Agent,
                    action: PetAction::Talk,
                    seat_id: None,
                    furniture_uid: None,
                    station_id: None,
                    appliance: None,
                    agent_id: Some(ch.id),
                    sit_col: c,
                    sit_row: r,
                    facing,
                    rest_lift: 0.0,
                });
            }
        }
        if action == PetAction::Sit {
            for (uid, p) in &self.points {
                if p.posture != Posture::Sit || p.occupant_id.is_some() || self.pet_seat_claims.contains(uid) {
                    continue;
                }
                specs.push(PetTargetSpec {
                    kind: AffordanceKind::Seat,
                    action: PetAction::Sit,
                    seat_id: Some(uid.clone()),
                    furniture_uid: None,
                    station_id: None,
                    appliance: None,
                    agent_id: None,
                    sit_col: p.col,
                    sit_row: p.row,
                    facing: p.facing_dir,
                    rest_lift: 0.0,
                });
            }
            let unavailable = self.pet_unavailable_furniture();
            for item in &self.layout.furniture {
                let Some(entry) = entry_for(&self.catalog, item) else {
                    continue;
                };
                if !resolve_pet_can_sit_on(item, Some(&entry)) || unavailable.contains(item.uid.as_str()) {
                    continue;
                }
                let Some((c, r, lift)) = self.free_desk_rest_column(item, &entry) else {
                    continue;
                };
                specs.push(PetTargetSpec {
                    kind: AffordanceKind::Furniture,
                    action: PetAction::Sit,
                    seat_id: None,
                    furniture_uid: Some(item.uid.clone()),
                    station_id: None,
                    appliance: None,
                    agent_id: None,
                    sit_col: c,
                    sit_row: r,
                    // Face the viewer while lounging on the desk top.
                    facing: Direction::Down,
                    rest_lift: lift,
                });
            }
        }
        specs
    }

    /// `pathToPetTargetTile`: `Some(empty)` when already there, None when unreachable; the
    /// destination is unblocked for the search (a seat or a perch is blocked for WALKING).
    fn path_to_pet_target_tile(&mut self, pet: &Pet, spec: &PetTargetSpec) -> Option<Path> {
        if pet.tile_col == spec.sit_col && pet.tile_row == spec.sit_row {
            return Some(Path::new());
        }
        let had = self.unblock(Some((spec.sit_col, spec.sit_row)));
        let path = find_path(
            pet.tile_col,
            pet.tile_row,
            spec.sit_col,
            spec.sit_row,
            &self.tile_map,
            &self.blocked_tiles,
            None,
            self.layout.walls.as_ref(),
            None,
        );
        self.reblock(had);
        (!path.is_empty()).then_some(path)
    }

    /// `claimPetTarget`.
    fn claim_pet_target(&mut self, spec: &PetTargetSpec) {
        match spec.kind {
            AffordanceKind::Seat if spec.seat_id.is_some() => {
                self.pet_seat_claims.insert(spec.seat_id.clone().expect("checked"));
            }
            AffordanceKind::Station if spec.station_id.is_some() => {
                self.pet_station_claims
                    .insert(spec.station_id.clone().expect("checked"));
            }
            AffordanceKind::Agent if spec.agent_id.is_some() => {
                self.pet_talk_claims.insert(spec.agent_id.expect("checked"));
            }
            _ => {
                if let Some(f) = &spec.furniture_uid {
                    self.pet_furniture_claims.insert(f.clone());
                }
            }
        }
    }

    /// `takeScuffleResults`: drained once per tick by the room.
    pub fn take_scuffle_results(&mut self) -> Vec<ScuffleResult> {
        std::mem::take(&mut self.pending_scuffle_results)
    }

    #[doc(hidden)]
    pub fn pet_claims(&self) -> (&HashSet<String>, &HashSet<String>, &HashSet<String>, &HashSet<i32>) {
        (
            &self.pet_seat_claims,
            &self.pet_furniture_claims,
            &self.pet_station_claims,
            &self.pet_talk_claims,
        )
    }
}

impl PetCtx for OfficeState {
    fn rng(&mut self) -> &mut Rng {
        &mut self.rng
    }

    fn random_wander_path(&mut self, pet: &Pet) -> Option<Path> {
        if self.walkable_tiles.is_empty() {
            return None;
        }
        let t = self.walkable_tiles[self.rng.index(self.walkable_tiles.len())];
        Some(find_path(
            pet.tile_col,
            pet.tile_row,
            t.col,
            t.row,
            &self.tile_map,
            &self.blocked_tiles,
            None,
            self.layout.walls.as_ref(),
            None,
        ))
    }

    fn find_target(&mut self, pet: &Pet, action: PetAction) -> Option<PetTarget> {
        self.find_free_pet_target(pet, action)
    }

    fn release_claim(&mut self, pet: &Pet) {
        self.release_pet_claim(pet);
    }

    fn decide_action(&mut self, pet: &Pet) -> Option<PetAction> {
        self.pet_decide.as_ref()?;
        let aff = self.compute_pet_affordances(pet);
        let f = self.pet_decide.as_mut()?;
        Some(f(pet, aff, &mut self.rng))
    }

    fn navigate_reaction(&mut self, pet: &mut Pet, action: PetAction) -> Option<Path> {
        self.navigate_pet_reaction(pet, action)
    }

    fn notice_reaction(&mut self, pet: &mut Pet) -> Option<(Reaction, Path)> {
        self.reaction_opportunity(pet)
    }

    fn flee_from(&mut self, pet: &mut Pet, other_id: Option<i32>) -> Option<Path> {
        self.flee_path_from(pet, other_id)
    }

    fn pose_playback_length(&self, pet: &Pet) -> Option<u32> {
        Some(
            self.sprites
                .pet_pose_playback_length(pet.kind, pet.variant, pet_pose(pet)),
        )
    }
}
