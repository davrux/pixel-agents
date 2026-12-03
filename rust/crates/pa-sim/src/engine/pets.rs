//! `shared/src/office/engine/pets.ts`: the pet FSM — the ACTUATOR. What to do comes from the brain
//! (`pet_brain`), where and with whom from `OfficeState` through [`PetCtx`]; this file only moves,
//! animates and times.

use super::entity::{snap_to_tile, step_along_path, tile_center};
use crate::constants::*;
use crate::rng::Rng;
use crate::types::{
    AffordanceKind, ApplianceKind, Direction, Path, Pet, PetAction, PetEffect, PetKind, PetState, Reaction, Tile,
};

/// `PetAffordances`: a cheap, pathfinding-free snapshot of what the world offers this pet now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PetAffordances {
    pub can_rest: bool,
    pub can_chase: bool,
    pub threatened: bool,
    pub can_drink: bool,
    pub can_talk: bool,
}

/// `PetTargetSpec`: a target as CHOSEN — everything but the route (see `pick_reachable`).
#[derive(Clone, Debug, PartialEq)]
pub struct PetTargetSpec {
    pub kind: AffordanceKind,
    pub action: PetAction,
    pub seat_id: Option<String>,
    pub furniture_uid: Option<String>,
    pub station_id: Option<String>,
    pub appliance: Option<ApplianceKind>,
    pub agent_id: Option<i32>,
    pub sit_col: i32,
    pub sit_row: i32,
    pub facing: Direction,
    pub rest_lift: f64,
}

/// `PetTarget`: a reachable, already-claimed target.
#[derive(Clone, Debug, PartialEq)]
pub struct PetTarget {
    pub spec: PetTargetSpec,
    pub path: Path,
}

/// `pickReachable`: a random candidate, pathed; on "cannot get there" (None — `Some(empty)` is
/// "already standing on it") another, up to `tries`. A partial Fisher-Yates, so nothing is probed
/// twice and nothing is preferred — sorting by distance would pile every animal on one chair.
pub fn pick_reachable<T: Clone>(
    candidates: &[T],
    tries: usize,
    rng: &mut Rng,
    mut path_to: impl FnMut(&T) -> Option<Path>,
) -> Option<(T, Path)> {
    let mut pool: Vec<usize> = (0..candidates.len()).collect();
    let attempts = tries.min(pool.len());
    for i in 0..attempts {
        let j = i + (rng.random() * (pool.len() - i) as f64).floor() as usize;
        let j = j.min(pool.len() - 1);
        pool.swap(i, j);
        let c = &candidates[pool[i]];
        if let Some(path) = path_to(c) {
            return Some((c.clone(), path));
        }
    }
    None
}

/// `PetUpdateContext`: what the FSM asks the world. `OfficeState` implements it.
pub trait PetCtx {
    fn rng(&mut self) -> &mut Rng;
    /// A wander: a uniformly random walkable tile and the path to it (`walkableTiles` + `findPath`).
    /// None when the map has no walkable tile; `Some(empty)` when unreachable.
    fn random_wander_path(&mut self, pet: &Pet) -> Option<Path>;
    /// Find + claim a reachable target for `action`.
    fn find_target(&mut self, pet: &Pet, action: PetAction) -> Option<PetTarget>;
    fn release_claim(&mut self, pet: &Pet);
    /// The injected brain's choice, or None when no brain is set (the built-in roll then runs).
    fn decide_action(&mut self, pet: &Pet) -> Option<PetAction>;
    /// Toward the quarry ('chase') or away from the hunter ('flee'); may set `flee_heading`.
    fn navigate_reaction(&mut self, pet: &mut Pet, action: PetAction) -> Option<Path>;
    /// Something worth dropping everything for while WALKING, with the path.
    fn notice_reaction(&mut self, pet: &mut Pet) -> Option<(Reaction, Path)>;
    /// A retreat away from ONE named pet (the one that just won).
    fn flee_from(&mut self, pet: &mut Pet, other_id: Option<i32>) -> Option<Path>;
    /// Playback length of the pet's current pose track; None → the static fallback.
    fn pose_playback_length(&self, pet: &Pet) -> Option<u32>;
}

/// `advancePetFrame`: cycle within the pose track's real length, spec-driven.
fn advance_pet_frame(pet: &mut Pet, ctx: &dyn PetCtxRead, cadence: f64, fallback_len: u32) {
    if pet.frame_timer < cadence {
        return;
    }
    pet.frame_timer -= cadence;
    let len = ctx.playback(pet).unwrap_or(fallback_len);
    pet.frame = (pet.frame + 1) % len.max(1);
}

/// The read-only slice of the context `advance_pet_frame` needs.
trait PetCtxRead {
    fn playback(&self, pet: &Pet) -> Option<u32>;
}

impl<C: PetCtx + ?Sized> PetCtxRead for C {
    fn playback(&self, pet: &Pet) -> Option<u32> {
        self.pose_playback_length(pet)
    }
}

/// `createPet`.
pub fn create_pet(id: i32, kind: PetKind, variant: u32, spawn: Tile, rng: &mut Rng) -> Pet {
    let (x, y) = tile_center(spawn.col, spawn.row);
    Pet {
        id,
        kind,
        variant,
        state: PetState::Spawn,
        dir: Direction::Down,
        x,
        y,
        tile_col: spawn.col,
        tile_row: spawn.row,
        path: Path::new(),
        move_progress: 0.0,
        reaction: None,
        reaction_timer: 0.0,
        flee_heading: None,
        scuffle_partner_id: None,
        scuffle_timer: 0.0,
        scuffle_won: false,
        chase_cooldown: 0.0,
        frame: 0,
        frame_timer: 0.0,
        wander_timer: rng.range(PET_WANDER_PAUSE_MIN_SEC, PET_WANDER_PAUSE_MAX_SEC),
        target_kind: None,
        target_action: None,
        target_seat_id: None,
        target_appliance: None,
        target_station_id: None,
        target_agent_id: None,
        target_furniture_uid: None,
        sit_tile_col: 0,
        sit_tile_row: 0,
        sit_facing_dir: Direction::Down,
        sit_timer: 0.0,
        rest_lift: 0.0,
        lifespan_timer: 0.0,
        effect: Some(PetEffect::Spawn),
        effect_timer: 0.0,
    }
}

/// One side of `beginScuffle`. `other` is (id, tile) of the partner.
pub fn begin_scuffle_side(pet: &mut Pet, other_id: i32, other_tile: (i32, i32), won: bool) {
    pet.path.clear();
    snap_to_tile(pet);
    pet.reaction = None;
    pet.flee_heading = None;
    pet.state = PetState::Scuffle;
    pet.scuffle_partner_id = Some(other_id);
    pet.scuffle_timer = PET_SCUFFLE_DURATION_SEC;
    pet.scuffle_won = won;
    pet.frame = 0;
    pet.frame_timer = 0.0;
    let dx = other_tile.0 - pet.tile_col;
    let dy = other_tile.1 - pet.tile_row;
    pet.dir = if dx.abs() >= dy.abs() {
        if dx >= 0 { Direction::Right } else { Direction::Left }
    } else if dy >= 0 {
        Direction::Down
    } else {
        Direction::Up
    };
}

/// `beginScuffle`: both sides in one call, so a half-formed pair cannot exist. The outcome is
/// rolled ONCE here (each animal ticks its own timer, so rolling at the end would let both win).
pub fn begin_scuffle(hunter: &mut Pet, quarry: &mut Pet, rng: &mut Rng) {
    let hunter_wins = rng.random() < PET_HUNTER_WIN_CHANCE;
    let (qid, qt) = (quarry.id, (quarry.tile_col, quarry.tile_row));
    let (hid, ht) = (hunter.id, (hunter.tile_col, hunter.tile_row));
    begin_scuffle_side(hunter, qid, qt, hunter_wins);
    begin_scuffle_side(quarry, hid, ht, !hunter_wins);
}

/// `endScuffleAlone`: the partner is gone; one animal left in a cloud would be invisible.
pub fn end_scuffle_alone(pet: &mut Pet) {
    pet.scuffle_partner_id = None;
    pet.scuffle_timer = 0.0;
    pet.state = PetState::Idle;
    pet.wander_timer = 0.0;
    pet.frame = 0;
    pet.frame_timer = 0.0;
}

/// `beginPetDespawn`.
pub fn begin_pet_despawn(pet: &mut Pet, release_claim: impl FnOnce(&Pet)) {
    if pet.state == PetState::Despawn {
        return;
    }
    release_claim(pet);
    pet.scuffle_partner_id = None;
    pet.scuffle_timer = 0.0;
    pet.reaction = None;
    pet.flee_heading = None;
    pet.state = PetState::Despawn;
    pet.effect = Some(PetEffect::Despawn);
    pet.effect_timer = 0.0;
}

fn clear_target(pet: &mut Pet) {
    pet.target_kind = None;
    pet.target_action = None;
    pet.target_seat_id = None;
    pet.target_station_id = None;
    pet.target_agent_id = None;
    pet.target_furniture_uid = None;
    pet.rest_lift = 0.0;
}

fn back_to_idle(pet: &mut Pet, ctx: &mut dyn PetCtxDyn) {
    ctx.release(pet);
    clear_target(pet);
    pet.state = PetState::Idle;
    pet.wander_timer = ctx.rng_mut().range(PET_WANDER_PAUSE_MIN_SEC, PET_WANDER_PAUSE_MAX_SEC);
    pet.frame = 0;
    pet.frame_timer = 0.0;
}

/// Object-safe forwarding for the helpers above.
trait PetCtxDyn {
    fn release(&mut self, pet: &Pet);
    fn rng_mut(&mut self) -> &mut Rng;
}

impl<C: PetCtx> PetCtxDyn for C {
    fn release(&mut self, pet: &Pet) {
        self.release_claim(pet);
    }
    fn rng_mut(&mut self) -> &mut Rng {
        self.rng()
    }
}

fn start_walking(pet: &mut Pet, path: Path) {
    pet.path = path;
    pet.move_progress = 0.0;
    pet.state = PetState::Wander;
    pet.frame = 0;
    pet.frame_timer = 0.0;
}

/// `updatePet`: one tick of one pet.
pub fn update_pet<C: PetCtx>(pet: &mut Pet, dt: f64, ctx: &mut C) {
    pet.frame_timer += dt;

    if pet.state == PetState::Spawn {
        pet.effect_timer += dt;
        if pet.effect_timer >= PET_EFFECT_DURATION_SEC {
            pet.effect = None;
            pet.effect_timer = 0.0;
            pet.state = PetState::Idle;
        }
        return;
    }
    if pet.state == PetState::Despawn {
        pet.effect_timer += dt;
        return; // OfficeState deletes the pet when the fade completes
    }

    if pet.chase_cooldown > 0.0 {
        pet.chase_cooldown = (pet.chase_cooldown - dt).max(0.0);
    }

    pet.lifespan_timer += dt;
    if pet.lifespan_timer >= PET_LIFESPAN_SEC {
        begin_pet_despawn(pet, |p| ctx.release_claim(p));
        return;
    }

    match pet.state {
        PetState::Idle => {
            advance_pet_frame(pet, ctx, PET_IDLE_FRAME_DURATION_SEC, 1);
            pet.wander_timer -= dt;
            if pet.wander_timer > 0.0 {
                return;
            }
            let action = match ctx.decide_action(pet) {
                Some(a) => a,
                None => {
                    if ctx.rng().random() < PET_SIT_CHANCE {
                        PetAction::Sit
                    } else {
                        PetAction::Wander
                    }
                }
            };
            match action {
                PetAction::Sit | PetAction::Drink | PetAction::Talk => {
                    if let Some(target) = ctx.find_target(pet, action) {
                        let t = target.spec;
                        pet.target_kind = Some(t.kind);
                        pet.target_action = Some(t.action);
                        pet.target_seat_id = t.seat_id;
                        pet.target_station_id = t.station_id;
                        pet.target_appliance = t.appliance;
                        pet.target_agent_id = t.agent_id;
                        pet.target_furniture_uid = t.furniture_uid;
                        pet.sit_tile_col = t.sit_col;
                        pet.sit_tile_row = t.sit_row;
                        pet.sit_facing_dir = t.facing;
                        pet.rest_lift = t.rest_lift;
                        if !target.path.is_empty() {
                            start_walking(pet, target.path);
                        } else {
                            begin_target_action(pet, ctx.rng());
                        }
                        return;
                    }
                }
                PetAction::Chase | PetAction::Flee => {
                    if let Some(path) = ctx.navigate_reaction(pet, action).filter(|p| !p.is_empty()) {
                        pet.reaction = Some(if action == PetAction::Chase {
                            Reaction::Chase
                        } else {
                            Reaction::Flee
                        });
                        pet.reaction_timer = PET_REACTION_REPATH_SEC;
                        start_walking(pet, path);
                        return;
                    }
                }
                PetAction::Wander => {}
            }
            // Wander: the fallback for every action that found nothing.
            if let Some(path) = ctx.random_wander_path(pet)
                && !path.is_empty()
            {
                start_walking(pet, path);
            }
            pet.wander_timer = ctx.rng().range(PET_WANDER_PAUSE_MIN_SEC, PET_WANDER_PAUSE_MAX_SEC);
        }

        PetState::Wander => {
            advance_pet_frame(pet, ctx, PET_WALK_FRAME_DURATION_SEC, 4);

            // A walking pet looks up, on the re-aim cadence, for something to hunt or flee.
            if pet.reaction.is_none() {
                pet.reaction_timer -= dt;
                if pet.reaction_timer <= 0.0 {
                    pet.reaction_timer = PET_REACTION_REPATH_SEC;
                    if let Some((r, path)) = ctx.notice_reaction(pet)
                        && !path.is_empty()
                    {
                        pet.reaction = Some(r);
                        pet.path = path;
                        pet.move_progress = 0.0;
                    }
                }
            }

            if let Some(r) = pet.reaction {
                pet.reaction_timer -= dt;
                if pet.reaction_timer <= 0.0 {
                    pet.reaction_timer = PET_REACTION_REPATH_SEC;
                    let action = if r == Reaction::Chase {
                        PetAction::Chase
                    } else {
                        PetAction::Flee
                    };
                    match ctx.navigate_reaction(pet, action).filter(|p| !p.is_empty()) {
                        Some(next) => {
                            pet.path = next;
                            pet.move_progress = 0.0;
                        }
                        None => {
                            pet.reaction = None;
                            pet.flee_heading = None;
                            pet.path.clear();
                        }
                    }
                }
            }

            if pet.path.is_empty() {
                snap_to_tile(pet);
                if pet.reaction.is_some() {
                    pet.reaction = None;
                    pet.flee_heading = None;
                    pet.state = PetState::Idle;
                    pet.wander_timer = 0.0;
                    pet.frame = 0;
                    pet.frame_timer = 0.0;
                    return;
                }
                if pet.target_kind.is_some() && pet.tile_col == pet.sit_tile_col && pet.tile_row == pet.sit_tile_row {
                    begin_target_action(pet, ctx.rng());
                } else {
                    if pet.target_kind.is_some() {
                        ctx.release_claim(pet);
                        clear_target(pet);
                    }
                    pet.state = PetState::Idle;
                    pet.wander_timer = ctx.rng().range(PET_WANDER_PAUSE_MIN_SEC, PET_WANDER_PAUSE_MAX_SEC);
                    pet.frame = 0;
                    pet.frame_timer = 0.0;
                }
                return;
            }

            step_along_path(pet, dt, PET_WALK_SPEED_PX_PER_SEC);
        }

        PetState::Scuffle => {
            pet.scuffle_timer -= dt;
            if pet.scuffle_timer <= 0.0 {
                pet.state = if pet.scuffle_won { PetState::Win } else { PetState::Lose };
                pet.scuffle_timer = PET_AFTERMATH_DURATION_SEC;
                pet.reaction = None;
                pet.flee_heading = None;
                pet.frame = 0;
                pet.frame_timer = 0.0;
            }
        }

        PetState::Win | PetState::Lose => {
            let won = pet.state == PetState::Win;
            advance_pet_frame(
                pet,
                ctx,
                if won {
                    PET_TALK_FRAME_DURATION_SEC
                } else {
                    PET_TAIL_WAG_DURATION_SEC
                },
                2,
            );
            pet.scuffle_timer -= dt;
            if pet.scuffle_timer > 0.0 {
                return;
            }
            pet.chase_cooldown = PET_SCUFFLE_COOLDOWN_SEC;
            pet.scuffle_timer = 0.0;
            pet.frame = 0;
            pet.frame_timer = 0.0;
            // The loser runs from the ANIMAL that won, not from what its species flees.
            let away = if won {
                None
            } else {
                ctx.flee_from(pet, pet.scuffle_partner_id)
            };
            pet.scuffle_partner_id = None;
            match away.filter(|p| !p.is_empty()) {
                Some(path) => {
                    pet.path = path;
                    pet.move_progress = 0.0;
                    pet.state = PetState::Wander;
                }
                None => {
                    pet.state = PetState::Idle;
                    pet.wander_timer = 0.0;
                }
            }
        }

        PetState::Sit => {
            advance_pet_frame(pet, ctx, PET_TAIL_WAG_DURATION_SEC, 2);
            pet.sit_timer -= dt;
            if pet.sit_timer <= 0.0 {
                back_to_idle(pet, ctx);
            }
        }

        PetState::Feed | PetState::Drink => {
            advance_pet_frame(pet, ctx, PET_DRINK_FRAME_DURATION_SEC, 1);
            pet.sit_timer -= dt;
            if pet.sit_timer <= 0.0 {
                back_to_idle(pet, ctx);
            }
        }

        PetState::Talk => {
            advance_pet_frame(pet, ctx, PET_TALK_FRAME_DURATION_SEC, 1);
            pet.sit_timer -= dt;
            if pet.sit_timer <= 0.0 {
                back_to_idle(pet, ctx);
            }
        }

        PetState::Spawn | PetState::Despawn => {}
    }
}

/// `beginTargetAction`.
fn begin_target_action(pet: &mut Pet, rng: &mut Rng) {
    match pet.target_action {
        Some(PetAction::Drink) => start_at_target(
            pet,
            if pet.target_appliance == Some(ApplianceKind::PetFeed) {
                PetState::Feed
            } else {
                PetState::Drink
            },
            rng.range(PET_DRINK_MIN_SEC, PET_DRINK_MAX_SEC),
        ),
        Some(PetAction::Talk) => start_at_target(pet, PetState::Talk, rng.range(PET_TALK_MIN_SEC, PET_TALK_MAX_SEC)),
        _ => start_at_target(pet, PetState::Sit, rng.range(PET_SIT_MIN_SEC, PET_SIT_MAX_SEC)),
    }
}

/// `startDrinking` / `startTalking` / `startSitting` — one shape, three states.
fn start_at_target(pet: &mut Pet, state: PetState, timer: f64) {
    let (x, y) = tile_center(pet.sit_tile_col, pet.sit_tile_row);
    pet.tile_col = pet.sit_tile_col;
    pet.tile_row = pet.sit_tile_row;
    pet.x = x;
    pet.y = y;
    pet.dir = pet.sit_facing_dir;
    pet.state = state;
    pet.sit_timer = timer;
    pet.frame = 0;
    pet.frame_timer = 0.0;
}

/// `petPose`: the FSM state as an animation track name.
pub fn pet_pose(pet: &Pet) -> &'static str {
    match pet.state {
        PetState::Wander => "walk",
        PetState::Sit => "sit",
        PetState::Drink => "drink",
        PetState::Feed => "feed",
        PetState::Talk => "talk",
        PetState::Scuffle => "idle",
        PetState::Win => "talk",
        PetState::Lose => "sit",
        _ => "idle",
    }
}
