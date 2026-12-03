//! The race half of `officeState.ts`: one kart per person on a track, boarding, items, computer
//! drivers, and the race episode. The kart physics and the race machine are `pa_race`'s.

use std::sync::Arc;

use pa_race::constants::{
    ITEM_BOOST_SEC, ITEM_OIL_SEC, ITEM_SHIELD_SEC, ITEM_SPIN_SEC, KART_BOARD_REACH_TILES, KART_RADIUS_PX,
    RACE_COUNTDOWN_CHOICES, RACE_DEFAULT_BOTS, RACE_DEFAULT_COUNTDOWN_SEC, RACE_MAX_LAPS, RACE_MIN_LAPS,
};
use pa_race::items::{ALL_KART_ITEMS, KartItem, draw_item};
use pa_race::jsmath;
use pa_race::kart::{
    Kart, KartInput, KartState, KartWorld, bump_karts, create_kart, facing_from_heading, park_near, update_kart,
    update_lost,
};
use pa_race::kart_art::VEHICLE_ART;
use pa_race::kart_spec::{DEFAULT_KART_SPEC, KART_SPECS};
use pa_race::race_state::{
    Entrant, RACE_GREEN_MS, Race, RaceNotice, RacePhase, RaceRecords, RaceSetup, StartOpts, complete_lap,
    mark_final_lap, retire_kart, standings, start_race, stop_race, take_notices, tick_race,
};
use pa_race::racer_driver::{RacerSkill, racer_input, racer_uses_item};
use pa_race::racer_names::{DEFAULT_DIFFICULTY, RACER_NAMES, RACER_SKILLS, RaceDifficulty};
use pa_race::track::{RaceTrack, gate_behind, heading_from, is_item_box, lap_fraction, race_progress, race_track};

use super::OfficeState;
use crate::constants::TILE_SIZE;
use crate::engine::characters::create_character;
use crate::layout::tile_map::{GroundMap, TileSet, is_walkable};
use crate::rng::Rng;
use crate::types::{CharacterState, ControllerKind, Direction};
use pa_world::layout::Action;

const TILE: f64 = TILE_SIZE as f64;

/// The setup a world starts with, before a track has said anything.
pub(super) fn default_setup() -> RaceSetup {
    RaceSetup {
        laps: 3,
        bots: 0,
        countdown_sec: RACE_DEFAULT_COUNTDOWN_SEC,
        difficulty: RaceDifficulty::Medium,
        gadgets: ALL_KART_ITEMS.to_vec(),
    }
}

/// A partial `RaceSetup` as it arrives from a client — every value untrusted, clamped here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RaceSetupPatch {
    pub laps: Option<f64>,
    pub bots: Option<f64>,
    pub countdown_sec: Option<f64>,
    pub difficulty: Option<String>,
    /// Item kinds as numbers; unknown kinds, order and duplicates are dropped.
    pub gadgets: Option<Vec<f64>>,
}

/// `Math.floor(Number(v) || d)`.
fn floor_or(v: f64, d: f64) -> f64 {
    if v.is_nan() || v == 0.0 { d.floor() } else { v.floor() }
}

/// `useKartItem`'s effect, on one kart: everything resolved from the car, never from a client.
fn use_item(
    kart: &mut Kart,
    phase: RacePhase,
    slicks: &mut indexmap::IndexMap<(i32, i32), f64>,
    tile_map: &GroundMap,
    blocked: &TileSet,
) -> bool {
    if kart.state != KartState::Drive || kart.finished {
        return false;
    }
    if phase == RacePhase::Countdown {
        return false; // the lights are still red
    }
    match kart.item {
        KartItem::Boost => kart.boost_ms = ITEM_BOOST_SEC * 1000.0,
        KartItem::Shield => kart.shield_ms = ITEM_SHIELD_SEC * 1000.0,
        KartItem::Oil => {
            // BEHIND the car, far enough back not to land on its own bonnet at a standstill.
            let back = KART_RADIUS_PX * 2.0;
            let col = ((kart.x - jsmath::cos(kart.heading) * back) / TILE).floor() as i32;
            let row = ((kart.y - jsmath::sin(kart.heading) * back) / TILE).floor() as i32;
            if !is_walkable(col, row, tile_map, blocked) {
                return false;
            }
            slicks.insert((col, row), ITEM_OIL_SEC * 1000.0);
        }
        KartItem::None => return false,
    }
    kart.item = KartItem::None;
    true
}

/// `pickUpAndSpin`: a box hands an item only to empty hands; a slick spins one victim and is gone.
fn pick_up_and_spin(
    kart: &mut Kart,
    track: &RaceTrack,
    gadgets: &[KartItem],
    slicks: &mut indexmap::IndexMap<(i32, i32), f64>,
    rng: &mut Rng,
) {
    if kart.driver_id.is_none() || kart.state != KartState::Drive || kart.finished {
        return;
    }
    let col = (kart.x / TILE).floor() as i32;
    let row = (kart.y / TILE).floor() as i32;
    if kart.item == KartItem::None && is_item_box(track, col, row) {
        kart.item = draw_item(rng.random(), gadgets);
    }
    if slicks.contains_key(&(col, row)) && kart.shield_ms <= 0.0 && kart.spin_ms <= 0.0 {
        kart.spin_ms = ITEM_SPIN_SEC * 1000.0;
        slicks.shift_remove(&(col, row));
    }
}

impl OfficeState {
    /// `kartOf`: the kart names its driver, never the other way round.
    pub fn kart_of(&self, character_id: i32) -> Option<&Kart> {
        self.karts.values().find(|k| k.driver_id == Some(character_id))
    }

    fn kart_index_of(&self, character_id: i32) -> Option<usize> {
        self.karts.values().position(|k| k.driver_id == Some(character_id))
    }

    /// `boardKart`: into the nearest free kart that is YOURS (or `want`), or out of the one you
    /// are in. Default reach is `KART_BOARD_REACH_TILES`.
    pub fn board_kart(&mut self, character_id: i32, reach_px: Option<f64>, want: Option<i32>) -> bool {
        let reach_px = reach_px.unwrap_or(TILE * KART_BOARD_REACH_TILES);
        if self.human_pawn(character_id).is_none() {
            return false;
        }
        if let Some(ki) = self.kart_index_of(character_id) {
            let kart = &mut self.karts[ki];
            kart.driver_id = None;
            // Whatever they held stays in the car, which is to say it is gone.
            kart.item = KartItem::None;
            kart.shield_ms = 0.0;
            kart.spin_ms = 0.0;
            kart.state = KartState::Idle;
            kart.input = KartInput { throttle: 0, steer: 0 };
            let (kx, ky) = (kart.x, kart.y);
            let ch = self.characters.get_mut(&character_id).expect("human pawn");
            ch.helmet.clear();
            ch.x = kx + TILE;
            ch.y = ky;
            ch.tile_col = (ch.x / TILE).floor() as i32;
            ch.tile_row = (ch.y / TILE).floor() as i32;
            return true;
        }
        let (cx, cy, owner) = {
            let ch = self.characters.get_mut(&character_id).expect("human pawn");
            ch.held_dir = None;
            (ch.x, ch.y, ch.owner_id.clone())
        };
        let mut best: Option<usize> = None;
        let mut best_dist = reach_px;
        for (i, kart) in self.karts.values().enumerate() {
            if kart.driver_id.is_some() || kart.owner_id != Some(character_id) {
                continue;
            }
            if want.is_some_and(|w| w != kart.id) {
                continue;
            }
            let d = jsmath::hypot(kart.x - cx, kart.y - cy);
            if d <= best_dist {
                best = Some(i);
                best_dist = d;
            }
        }
        let Some(bi) = best else { return false };
        let helmet = owner
            .as_deref()
            .and_then(|o| self.helmet_prefs.get(o))
            .cloned()
            .unwrap_or_default();
        let spec = owner
            .as_deref()
            .and_then(|o| self.kart_prefs.get(o))
            .cloned()
            .unwrap_or_else(|| DEFAULT_KART_SPEC.id.to_owned());
        let kart = &mut self.karts[bi];
        kart.driver_id = Some(character_id);
        kart.spec = spec;
        kart.state = KartState::Drive;
        let ch = self.characters.get_mut(&character_id).expect("human pawn");
        ch.helmet = helmet;
        ch.path.clear();
        ch.held_dir = None;
        true
    }

    /// `setKartInput`: clamped here, because it arrives from a client.
    pub fn set_kart_input(&mut self, character_id: i32, throttle: &serde_json::Value, steer: &serde_json::Value) {
        let trit = |v: &serde_json::Value| -> i8 {
            match v {
                serde_json::Value::Number(n) if n.as_f64() == Some(1.0) => 1,
                serde_json::Value::Number(n) if n.as_f64() == Some(-1.0) => -1,
                serde_json::Value::String(s) if s == "1" => 1,
                serde_json::Value::String(s) if s == "-1" => -1,
                _ => 0,
            }
        };
        let Some(ki) = self.kart_index_of(character_id) else {
            return;
        };
        self.karts[ki].input = KartInput {
            throttle: trit(throttle),
            steer: trit(steer),
        };
    }

    /// `raceInfo`.
    pub fn race_info(&self) -> &Race {
        &self.race
    }

    /// `takeRaceNotices`: drained.
    pub fn take_race_notices(&mut self) -> Vec<RaceNotice> {
        take_notices(&mut self.race)
    }

    /// `kartProgress`: laps round the race, 0 where there is no track.
    pub fn kart_progress(&self, kart_id: i32) -> f64 {
        match (self.track.as_deref(), self.karts.get(&kart_id)) {
            (Some(t), Some(k)) => race_progress(t, k.lap, k.gate, k.x, k.y) / t.gates.len() as f64,
            _ => 0.0,
        }
    }

    /// `kartDriverName`.
    pub fn kart_driver_name(&self, kart_id: i32) -> String {
        self.karts
            .get(&kart_id)
            .and_then(|k| k.driver_id)
            .and_then(|d| self.characters.get(&d))
            .and_then(|c| c.folder_name.clone())
            .unwrap_or_default()
    }

    /// `raceSetup`: a copy.
    pub fn race_setup(&self) -> RaceSetup {
        self.setup.clone()
    }

    /// `setRaceSetup`: a partial patch, clamped — this is where a value from outside lands.
    pub fn set_race_setup(&mut self, patch: &RaceSetupPatch) -> RaceSetup {
        if self.race.phase != RacePhase::Idle {
            return self.race_setup();
        }
        let slots = self.track.as_ref().map_or(1, |t| t.grid.len()) as f64;
        if let Some(l) = patch.laps {
            self.setup.laps = floor_or(l, 1.0).clamp(RACE_MIN_LAPS, RACE_MAX_LAPS) as u32;
        }
        if let Some(b) = patch.bots {
            self.setup.bots = floor_or(b, 0.0).clamp(0.0, slots) as u32;
        }
        if let Some(c) = patch.countdown_sec {
            let want = floor_or(c, 0.0);
            // A choice, not a free number: an unknown one is not clamped into the nearest.
            self.setup.countdown_sec = if RACE_COUNTDOWN_CHOICES.contains(&want) {
                want
            } else {
                RACE_DEFAULT_COUNTDOWN_SEC
            };
        }
        if let Some(d) = &patch.difficulty {
            self.setup.difficulty = RaceDifficulty::parse(d).unwrap_or(DEFAULT_DIFFICULTY);
        }
        if let Some(g) = &patch.gadgets {
            self.setup.gadgets = ALL_KART_ITEMS
                .iter()
                .copied()
                .filter(|k| g.contains(&(*k as u8 as f64)))
                .collect();
        }
        self.race_setup()
    }

    /// `startRace`: computer drivers fill the grid up to the setting, owners' parked cars go away
    /// for the duration, and everybody lines up.
    pub fn start_race(&mut self, difficulty: Option<RaceDifficulty>, records: RaceRecords) -> bool {
        let Some(track) = self.track.clone() else { return false };
        let mut driven: Vec<i32> = self
            .karts
            .values()
            .filter(|k| k.driver_id.is_some())
            .map(|k| k.id)
            .collect();
        if driven.is_empty() {
            return false;
        }
        self.difficulty = difficulty.unwrap_or(self.setup.difficulty);
        let room = track.grid.len().saturating_sub(driven.len());
        let wanted = (self.setup.bots as usize).min(room);
        for b in 0..wanted {
            let Some(id) = self.add_racer() else { break };
            let i = driven.len();
            let kart_id = self.next_kart_id;
            self.next_kart_id += 1;
            let (gx, gy) = track.grid[i];
            let mut kart = create_kart(kart_id, gx, gy, heading_from(&track, &track.gates[0]), Some(id));
            kart.art = (i % VEHICLE_ART.len()) as u32;
            kart.driver_id = Some(id);
            // Round-robin through the table: a grid that differs every time is one nobody learns.
            kart.spec = KART_SPECS[b % KART_SPECS.len()].id.to_owned();
            kart.state = KartState::Drive;
            self.karts.insert(kart_id, kart);
            driven.push(kart_id);
        }
        self.karts.retain(|_, k| k.driver_id.is_some());
        let entrants: Vec<Entrant> = driven
            .iter()
            .map(|id| {
                let d = self.karts[id].driver_id;
                Entrant {
                    kart_id: *id,
                    human: d.is_some_and(|d| !self.racers.contains(&d)),
                }
            })
            .collect();
        let opts = StartOpts {
            laps: Some(self.setup.laps as f64),
            countdown_ms: Some(self.setup.countdown_sec * 1000.0 + RACE_GREEN_MS),
        };
        if !start_race(&mut self.race, &track, &entrants, records, opts) {
            return false;
        }
        let heading = heading_from(&track, &track.gates[0]);
        for (i, id) in driven.iter().enumerate() {
            let (sx, sy) = track.grid[i % track.grid.len()];
            let kart = self.karts.get_mut(id).expect("driven");
            kart.x = sx;
            kart.y = sy;
            kart.heading = heading;
            kart.vx = 0.0;
            kart.vy = 0.0;
            kart.lap = 0;
            kart.gate = 0;
            kart.finished = false;
            kart.sliding = false;
            kart.lap_ms = 0.0;
            kart.state = KartState::Drive;
            kart.input = KartInput { throttle: 0, steer: 0 };
        }
        true
    }

    /// `abandonRace`.
    pub fn abandon_race(&mut self) {
        stop_race(&mut self.race);
        for k in self.karts.values_mut() {
            k.finished = false;
        }
        self.clear_racers();
    }

    /// `addRacer`: a RACER-controlled character pawn with a skill spread over the field.
    fn add_racer(&mut self) -> Option<i32> {
        let name = RACER_NAMES[self.next_racer_name % RACER_NAMES.len()];
        self.next_racer_name += 1;
        let id = self.next_player_id;
        self.next_player_id += 1;
        let skin = self.pick_diverse_skin();
        let mut ch = create_character(id, &skin, None, None, &mut self.rng);
        ch.controller = ControllerKind::Racer;
        ch.held_dir = None;
        ch.is_active = false;
        ch.state = CharacterState::Idle;
        ch.folder_name = Some(name.to_owned());
        ch.racer_skill =
            Some((RACER_SKILLS[self.racers.len() % RACER_SKILLS.len()] * self.difficulty.factor()).clamp(0.15, 1.0));
        self.characters.insert(id, ch);
        self.racers.insert(id);
        Some(id)
    }

    /// `clearRacers`: they cannot outlive a race — a pawn nobody removes is decoded for ever.
    fn clear_racers(&mut self) {
        for id in std::mem::take(&mut self.racers) {
            for kart in self.karts.values_mut() {
                if kart.driver_id == Some(id) {
                    kart.driver_id = None;
                    kart.state = KartState::Idle;
                    kart.input = KartInput { throttle: 0, steer: 0 };
                }
            }
            self.characters.shift_remove(&id);
        }
    }

    /// `updateKarts`: move everybody, then resolve contacts, then carry the drivers.
    pub(super) fn update_karts(&mut self, dt: f64) {
        let Some(track) = self.track.clone() else { return };
        let dt_ms = dt * 1000.0;
        // Oil dries, and is deleted rather than left at zero.
        self.slicks.retain(|_, left| {
            if *left <= dt_ms {
                false
            } else {
                *left -= dt_ms;
                true
            }
        });
        let tick = tick_race(&mut self.race, dt_ms);
        if tick.ended {
            for k in self.karts.values_mut() {
                k.input = KartInput { throttle: 0, steer: 0 };
            }
        }
        if self.race.phase == RacePhase::Idle && !self.racers.is_empty() {
            self.clear_racers();
        }
        self.sync_player_karts();
        if self.karts.is_empty() {
            return;
        }
        let held = self.race.phase == RacePhase::Countdown;
        let Self {
            karts,
            characters,
            racers,
            tile_map,
            blocked_tiles,
            layout,
            slicks,
            race,
            setup,
            rng,
            finish_tiles,
            ..
        } = self;
        let world = KartWorld {
            tile_map,
            blocked_tiles,
            walls: layout.walls.as_ref(),
            track: &track,
        };
        for kart in karts.values_mut() {
            if held {
                kart.vx = 0.0;
                kart.vy = 0.0;
                kart.sliding = false;
                continue;
            }
            // A computer driver decides from the track alone — even after the flag.
            if let Some(d) = kart.driver_id
                && racers.contains(&d)
            {
                let level = characters.get(&d).and_then(|c| c.racer_skill).unwrap_or(0.6);
                kart.input = racer_input(kart, &world, RacerSkill { level });
                if racer_uses_item(kart, &world) {
                    use_item(kart, race.phase, slicks, tile_map, blocked_tiles);
                }
            }
            let t = update_kart(kart, dt, &world);
            pick_up_and_spin(kart, &track, &setup.gadgets, slicks, rng);
            // A lap counts on the ring, but never on a STAGE: there the line is the only finish.
            if t.lapped && !track.sprint && complete_lap(race, kart.id, kart.lap) {
                kart.finished = true;
            }
            if track.sprint && !kart.finished && race.phase == RacePhase::Racing && kart.gate == track.gates.len() - 1 {
                let (c, r) = ((kart.x / TILE).floor() as i32, (kart.y / TILE).floor() as i32);
                let laps = race.laps as i32;
                if finish_tiles.contains(c, r) && complete_lap(race, kart.id, laps) {
                    kart.finished = true;
                }
            }
        }
        if race.phase == RacePhase::Racing {
            let progress_of = |id: i32| {
                karts
                    .get(&id)
                    .map_or(0.0, |k| race_progress(&track, k.lap, k.gate, k.x, k.y))
            };
            standings(race, progress_of);
            let mut lead: Option<&Kart> = None;
            let mut best = -1.0;
            for e in &race.entries {
                let p = progress_of(e.kart_id);
                if p > best {
                    best = p;
                    lead = karts.get(&e.kart_id);
                }
            }
            if let Some(l) = lead {
                let (lap, frac) = (l.lap, lap_fraction(&track, l.gate, l.x, l.y));
                mark_final_lap(race, lap, frac);
            }
        }
        // Never while HELD: a driver leaning on the throttle at the lights looks exactly lost.
        if !held {
            for kart in karts.values_mut() {
                update_lost(kart, &world, dt);
            }
        }
        // Pairwise in the original's order — (0,1), (0,2), … (1,2), … — since a kart shoved twice
        // in one tick ends up somewhere that depends on which shove came first.
        let slice = karts.as_mut_slice();
        for i in 0..slice.len() {
            for j in i + 1..slice.len() {
                let (left, right) = slice.split_at_mut(j);
                let a = left.get_index_mut(i).expect("i < j").1;
                let b = right.get_index_mut(0).expect("j < len").1;
                bump_karts(a, b);
            }
        }
        // The driver rides along: the body follows the kart.
        for kart in karts.values_mut() {
            let Some(d) = kart.driver_id else { continue };
            match characters.get_mut(&d) {
                None => {
                    retire_kart(race, kart.id);
                    racers.shift_remove(&d);
                    kart.driver_id = None;
                    kart.state = KartState::Idle;
                    kart.finished = false;
                }
                Some(ch) => {
                    ch.x = kart.x;
                    ch.y = kart.y;
                    ch.tile_col = (kart.x / TILE).floor() as i32;
                    ch.tile_row = (kart.y / TILE).floor() as i32;
                    ch.dir = Direction::from_u8(facing_from_heading(kart.heading));
                }
            }
        }
    }

    /// `setHelmetPref`: read when they next get in.
    pub fn set_helmet_pref(&mut self, folder_name: &str, id: &str) {
        self.helmet_prefs.insert(folder_name.to_owned(), id.to_owned());
    }

    /// `setKartPref`: applies AT ONCE to the car they are in — except during a race.
    pub fn set_kart_pref(&mut self, folder_name: &str, id: &str) {
        self.kart_prefs.insert(folder_name.to_owned(), id.to_owned());
        if self.race.phase != RacePhase::Idle {
            return;
        }
        for kart in self.karts.values_mut() {
            let owner = kart.owner_id.and_then(|o| self.characters.get(&o));
            if owner.and_then(|o| o.owner_id.as_deref()) == Some(folder_name) {
                kart.spec = id.to_owned();
            }
        }
    }

    /// `oilSlicks`: the cells with oil, as (col, row).
    pub fn oil_slicks(&self) -> Vec<(i32, i32)> {
        self.slicks.keys().copied().collect()
    }

    /// `useKartItem`: the only thing a viewer may say is "now".
    pub fn use_kart_item(&mut self, character_id: i32) -> bool {
        let Some(ki) = self.kart_index_of(character_id) else {
            return false;
        };
        let phase = self.race.phase;
        let Self {
            karts,
            slicks,
            tile_map,
            blocked_tiles,
            ..
        } = self;
        use_item(&mut karts[ki], phase, slicks, tile_map, blocked_tiles)
    }

    /// `buildTrack`: the track and its defaults, rebuilt with the layout; a race under a pushed
    /// map ends, and its computer drivers go with it.
    pub(super) fn build_track(&mut self) {
        self.track = race_track(&self.layout).map(Arc::new);
        let grid = self.track.as_ref().map_or(1, |t| t.grid.len()) as f64;
        self.setup = RaceSetup {
            laps: self.track.as_ref().map_or(3, |t| t.laps),
            bots: (grid - 1.0).clamp(0.0, RACE_DEFAULT_BOTS) as u32,
            countdown_sec: RACE_DEFAULT_COUNTDOWN_SEC,
            difficulty: DEFAULT_DIFFICULTY,
            gadgets: ALL_KART_ITEMS.to_vec(),
        };
        let mut finish = TileSet::new(self.layout.cols, self.layout.rows);
        if self.layout.cols > 0 {
            for (i, a) in self.layout.tile_actions().iter().enumerate() {
                if matches!(a, Some(Action::RaceFinish)) {
                    finish.insert(i as i32 % self.layout.cols, i as i32 / self.layout.cols);
                }
            }
        }
        self.finish_tiles = finish;
        stop_race(&mut self.race);
        self.clear_racers();
        self.karts.clear();
        self.sync_player_karts();
    }

    /// `syncPlayerKarts`: one car per person on the track, beside them; added only while IDLE,
    /// removed whenever its owner is gone.
    pub(super) fn sync_player_karts(&mut self) {
        let Some(track) = self.track.clone() else { return };
        let characters = &self.characters;
        self.karts
            .retain(|_, k| k.owner_id.and_then(|o| characters.get(&o)).is_some() || k.driver_id.is_some());
        if self.race.phase != RacePhase::Idle {
            return;
        }
        let owned: std::collections::HashSet<i32> = self.karts.values().filter_map(|k| k.owner_id).collect();
        let people: Vec<(i32, f64, f64)> = self
            .characters
            .values()
            .filter(|c| c.controller == ControllerKind::Human && !owned.contains(&c.id))
            .map(|c| (c.id, c.x, c.y))
            .collect();
        for (cid, cx, cy) in people {
            let cars: Vec<(f64, f64)> = self.karts.values().map(|k| (k.x, k.y)).collect();
            let world = KartWorld {
                tile_map: &self.tile_map,
                blocked_tiles: &self.blocked_tiles,
                walls: self.layout.walls.as_ref(),
                track: &track,
            };
            let spot = park_near(&world, cx, cy, &cars);
            let at = match spot {
                Some((x, y, _)) => Some((x, y)),
                None => track
                    .grid
                    .iter()
                    .copied()
                    .find(|g| !cars.iter().any(|k| jsmath::hypot(g.0 - k.0, g.1 - k.1) < TILE)),
            };
            let Some((ax, ay)) = at else { continue };
            let id = self.next_kart_id;
            self.next_kart_id += 1;
            let heading = spot.map_or_else(|| heading_from(&track, &track.gates[0]), |s| s.2);
            let mut kart = create_kart(id, ax, ay, heading, Some(cid));
            // Where on the lap it is, from where it stands.
            kart.gate = gate_behind(&track, kart.x, kart.y);
            kart.art = cid.rem_euclid(VEHICLE_ART.len() as i32) as u32;
            self.karts.insert(id, kart);
        }
    }

    /// `raceTrack`: null in a zone that is not one.
    pub fn race_track(&self) -> Option<&RaceTrack> {
        self.track.as_deref()
    }

    /// The difficulty of the RUNNING race.
    pub fn race_difficulty(&self) -> RaceDifficulty {
        self.difficulty
    }
}
