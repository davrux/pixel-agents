//! server/src/raceway.int.test.ts — the committed raceway, as stored, run through OfficeState:
//! cars beside their owners, an autopilot lap, the bridge with no barrier, the ice, arrivals.

mod common;
mod race_support;

use std::collections::HashSet;
use std::f64::consts::PI;

use pa_race::constants::{
    KART_MAX_SPEED_PX_PER_SEC, KART_PARK_REACH_TILES, KART_RADIUS_PX, KART_RESPAWN_REACH_TILES, RACE_TICK_HZ,
};
use pa_race::jsmath::{atan2, cos, hypot, sin};
use pa_race::kart::{KartInput, KartState, KartWorld, park_near};
use pa_race::race_state::{RacePhase, RaceRecords};
use pa_race::racer_driver::{RacerSkill, racer_input};
use pa_race::track::{is_boost, is_ice, is_item_box, is_rough, race_track};
use pa_sim::OfficeState;
use pa_sim::engine::office_state::RaceSetupPatch;
use pa_sim::types::Tile;
use pa_world::layout::Action;
use race_support::*;

const TILE: f64 = 16.0;
const NO_RECORDS: RaceRecords = RaceRecords {
    lap_ms: 0.0,
    race_ms: 0.0,
};

fn kind(a: &Action) -> &'static str {
    match a {
        Action::RaceGate { .. } => "raceGate",
        Action::RaceStart { .. } => "raceStart",
        Action::SpawnPoint => "spawnPoint",
        Action::RaceRecords => "raceRecords",
        Action::Appliance { .. } => "appliance",
        Action::Portal => "portal",
        _ => "other",
    }
}

/// The committed map, as a push stores it, is a track: gates in order, twelve slots, its laps.
#[test]
fn the_committed_map_imports_as_a_track_and_survives_the_save_path() {
    let l = common::layout("raceway");
    let t = race_track(&l).expect("raceway.tmj is not recognised as a race track");
    assert!(t.gates.len() >= 8, "only {} gates", t.gates.len());
    assert!(
        t.gates.iter().enumerate().all(|(i, g)| g.index == i),
        "gates are not in lap order"
    );
    assert_eq!(Some(t.laps), l.laps, "the laps property did not survive");
    assert_eq!(t.grid.len(), 12);
    for g in &t.gates {
        assert!(
            g.tiles.len() >= 3,
            "gate {} is only {} tiles wide",
            g.index,
            g.tiles.len()
        );
    }
}

/// A car appears beside each person on the track and for nobody else.
#[test]
fn a_car_appears_beside_each_person_on_the_track_and_for_nobody_else() {
    let mut os = world("raceway");
    let track = os.race_track().unwrap().clone();
    assert_eq!(os.karts.len(), 0, "an empty track had cars parked on it");
    let ids: Vec<i32> = ["One", "Two", "Three"]
        .iter()
        .map(|n| os.add_player(Some("char_0"), Some(n), None, Some(&n.to_lowercase())))
        .collect();
    assert_eq!(os.karts.len(), ids.len());
    for &id in &ids {
        let mine: Vec<i32> = os
            .karts
            .values()
            .filter(|k| k.owner_id == Some(id))
            .map(|k| k.id)
            .collect();
        assert_eq!(mine.len(), 1, "a player owns {} cars", mine.len());
        let k = kart(&os, mine[0]);
        let ch = &os.characters[&id];
        assert_eq!(k.driver_id, None);
        assert_eq!(k.state, KartState::Idle);
        let away = hypot(k.x - ch.x, k.y - ch.y) / TILE;
        assert!(
            away > 0.0 && away <= KART_PARK_REACH_TILES,
            "a car parked {away} tiles from its owner"
        );
        assert!(
            !is_rough(&track, (k.x / TILE).floor() as i32, (k.y / TILE).floor() as i32),
            "a car parked on rough"
        );
        assert!(os.board_kart(id, None, None));
        assert_eq!(os.kart_of(id).map(|k| k.id), Some(mine[0]));
        assert!(os.board_kart(id, None, None), "could not get back out");
    }
    let cars: Vec<_> = os.karts.values().map(|k| (k.x, k.y, k.art)).collect();
    for a in 0..cars.len() {
        for b in a + 1..cars.len() {
            let gap = hypot(cars[a].0 - cars[b].0, cars[a].1 - cars[b].1);
            assert!(gap >= KART_RADIUS_PX * 2.0, "two parked cars are {gap} px apart");
        }
    }
    assert_eq!(
        cars.iter().map(|c| c.2).collect::<HashSet<_>>().len(),
        cars.len(),
        "two people got the same colour"
    );
    os.remove_player(ids[0]);
    assert_eq!(os.karts.len(), ids.len() - 1, "a car outlived its owner");
}

/// A person with no room beside them gets a grid slot.
#[test]
fn a_person_with_no_room_beside_them_gets_a_grid_slot() {
    let mut os = world("raceway");
    let track = os.race_track().unwrap().clone();
    let id = os.add_player(Some("char_0"), Some("Wanderer"), None, Some("wanderer"));
    let far = {
        let w = KartWorld {
            tile_map: &os.tile_map,
            blocked_tiles: &os.blocked_tiles,
            walls: os.walls(),
            track: &track,
        };
        os.walkable_tiles.iter().copied().find(|t| {
            is_rough(&track, t.col, t.row)
                && park_near(&w, t.col as f64 * TILE + 8.0, t.row as f64 * TILE + 8.0, &[]).is_none()
        })
    };
    let far: Tile = far.expect("this circuit has no cell without parking");
    {
        let ch = os.characters.get_mut(&id).unwrap();
        (ch.tile_col, ch.tile_row) = (far.col, far.row);
        (ch.x, ch.y) = (far.col as f64 * TILE + 8.0, far.row as f64 * TILE + 8.0);
    }
    os.karts.clear();
    tick(&mut os);
    let mine: Vec<_> = os.karts.values().filter(|k| k.owner_id == Some(id)).collect();
    assert_eq!(mine.len(), 1);
    assert!(
        track.grid.iter().any(|s| hypot(s.0 - mine[0].x, s.1 - mine[0].y) < 1.0),
        "not put on a grid slot"
    );
}

/// An autopilot drives three laps without falling off.
#[test]
fn an_autopilot_drives_three_laps_without_falling_off() {
    let mut os = world("raceway");
    let track = os.race_track().unwrap().clone();
    let (_, k) = driver(&mut os, "Autopilot");
    os.set_race_setup(&RaceSetupPatch {
        bots: Some(0.0),
        ..Default::default()
    });
    assert!(os.start_race(None, NO_RECORDS));
    let ok = |os: &OfficeState, x: f64, y: f64| {
        let (c, r) = ((x / TILE).floor() as i32, (y / TILE).floor() as i32);
        os.tile_map.in_bounds(c, r) && os.tile_map.get(c, r) != -1 && !os.blocked_tiles.contains(c, r)
    };
    // A corridor a kart wide, in half-tile steps: both details are corner cuts a centre ray missed.
    let room = |os: &OfficeState, heading: f64, max: f64| {
        let kt = &os.karts[&k];
        let (px, py) = (-sin(heading) * KART_RADIUS_PX, cos(heading) * KART_RADIUS_PX);
        for t in 1..=(max * 2.0) as i32 {
            let x = kt.x + cos(heading) * t as f64 * (TILE / 2.0);
            let y = kt.y + sin(heading) * t as f64 * (TILE / 2.0);
            if !ok(os, x, y) || !ok(os, x + px, y + py) || !ok(os, x - px, y - py) {
                return (t - 1) as f64 / 2.0;
            }
        }
        max
    };
    const LOOK: f64 = 7.0;
    let mut offsets = vec![0.0];
    for deg in (10..=120).step_by(10) {
        offsets.push(deg as f64 * PI / 180.0);
        offsets.push(-(deg as f64) * PI / 180.0);
    }
    let (mut falls, mut n) = (0, 0usize);
    let max_ticks = (180.0 / DT).round() as usize;
    let mut last_state = kart(&os, k).state;
    while !kart(&os, k).finished && n < max_ticks {
        if os.race_info().phase == RacePhase::Countdown {
            tick(&mut os);
            n += 1;
            continue;
        }
        let kt = kart(&os, k).clone();
        let target = &track.gates[(kt.gate + 1) % track.gates.len()];
        let to_gate = atan2(target.y - kt.y, target.x - kt.x);
        let (mut want, mut best) = (to_gate, -1.0);
        for off in &offsets {
            let r = room(&os, to_gate + off, LOOK);
            if r > best {
                best = r;
                want = to_gate + off;
                if r == LOOK {
                    break;
                }
            }
        }
        let mut diff = want - kt.heading;
        while diff > PI {
            diff -= PI * 2.0;
        }
        while diff < -PI {
            diff += PI * 2.0;
        }
        let speed = hypot(kt.vx, kt.vy);
        let course = if speed > 5.0 { atan2(kt.vy, kt.vx) } else { kt.heading };
        let ahead = room(&os, course, 8.0);
        let throttle = if ahead >= 5.0 || speed < 40.0 { 1 } else { 0 };
        let steer = if diff > 0.05 {
            1
        } else if diff < -0.05 {
            -1
        } else {
            0
        };
        kart_mut(&mut os, k).input = KartInput { throttle, steer };
        tick(&mut os);
        let s = kart(&os, k).state;
        if s == KartState::Fall && last_state != KartState::Fall {
            falls += 1;
        }
        last_state = s;
        n += 1;
    }
    let kt = kart(&os, k);
    assert!(
        kt.finished,
        "never finished: lap {}, gate {}, {n} ticks",
        kt.lap, kt.gate
    );
    assert_eq!(kt.lap, track.laps as i32);
    assert_eq!(
        os.race_info().entry(k).map(|e| e.place),
        Some(1),
        "the only finisher did not come first"
    );
    assert_eq!(falls, 0, "fell off {falls} time(s) while following the racing line");
    let seconds = n as f64 * DT;
    assert!(seconds > 20.0 && seconds < 170.0, "three laps took {seconds} s");
}

/// A road cell with a drop within three cells beside it (`bridgeCell`).
fn bridge_cell(os: &OfficeState) -> (i32, i32, i32, i32) {
    let track = os.race_track().unwrap();
    let ground = |c: i32, r: i32| os.tile_map.get(c, r) != -1;
    for row in 1..os.tile_map.rows - 1 {
        for col in 1..os.tile_map.cols - 1 {
            if !ground(col, row) || os.blocked_tiles.contains(col, row) || is_rough(track, col, row) {
                continue;
            }
            for (dc, dr) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let mut d = 1;
                while d <= 3
                    && ground(col + dc * d, row + dr * d)
                    && !os.blocked_tiles.contains(col + dc * d, row + dr * d)
                {
                    d += 1;
                }
                if d <= 3 && !ground(col + dc * d, row + dr * d) {
                    return (col, row, dc, dr);
                }
            }
        }
    }
    panic!("this circuit has no road with a drop beside it");
}

/// The bridge has no barrier: a shove there puts you in the air.
#[test]
fn the_bridge_has_no_barrier_a_shove_there_puts_you_in_the_air() {
    let mut os = world("raceway");
    let gate0 = {
        let g = &os.race_track().unwrap().gates[0];
        (g.x, g.y)
    };
    let (col, row, dc, dr) = bridge_cell(&os);
    const SHOVE: f64 = 620.0;
    let mut victim: Option<i32> = None;
    let mut shoved = |os: &mut OfficeState, col: i32, row: i32, vx: f64, vy: f64| -> bool {
        if victim.is_none() {
            victim = Some(driver(os, "Victim").1);
        }
        let k = victim.unwrap();
        {
            let kt = kart_mut(os, k);
            (kt.x, kt.y, kt.heading, kt.vx, kt.vy) = (col as f64 * TILE + 8.0, row as f64 * TILE + 8.0, 0.0, vx, vy);
            kt.state = KartState::Drive;
            kt.fall_timer = 0.0;
        }
        for _ in 0..(1.2 * RACE_TICK_HZ).round() as usize {
            kart_mut(os, k).input = KartInput { throttle: 0, steer: 0 };
            tick(os);
            if kart(os, k).state == KartState::Fall {
                return true;
            }
        }
        false
    };
    assert!(
        shoved(&mut os, col, row, dc as f64 * SHOVE, dr as f64 * SHOVE),
        "a kart shoved off the bridge stayed on it"
    );
    let (sc, sr) = ((gate0.0 / TILE).floor() as i32, (gate0.1 / TILE).floor() as i32);
    for (vx, vy) in [(0.0, SHOVE), (0.0, -SHOVE), (SHOVE, 0.0), (-SHOVE, 0.0)] {
        assert!(
            !shoved(&mut os, sc, sr, vx, vy),
            "the barrier let a kart through on the start-finish straight"
        );
    }
}

/// Falling off the bridge costs seconds, not the lap.
#[test]
fn falling_off_the_bridge_costs_seconds_not_the_lap() {
    let mut os = world("raceway");
    let track = os.race_track().unwrap().clone();
    let (col, row, dc, dr) = bridge_cell(&os);
    let (_, k) = driver(&mut os, "Faller");
    {
        let kt = kart_mut(&mut os, k);
        (kt.x, kt.y, kt.heading) = (col as f64 * TILE + 8.0, row as f64 * TILE + 8.0, 0.0);
        (kt.vx, kt.vy) = (dc as f64 * 620.0, dr as f64 * 620.0);
        kt.state = KartState::Drive;
    }
    let mut fell_at: Option<(f64, f64)> = None;
    for _ in 0..(6.0 / DT).round() as usize {
        kart_mut(&mut os, k).input = KartInput { throttle: 0, steer: 0 };
        tick(&mut os);
        let kt = kart(&os, k);
        if fell_at.is_none() && kt.state == KartState::Fall {
            fell_at = Some((kt.x, kt.y));
        }
    }
    let fell_at = fell_at.expect("the shove did not put it off the bridge");
    let kt = kart(&os, k);
    assert_ne!(kt.state, KartState::Fall, "never came back");
    let home = hypot(kt.x - fell_at.0, kt.y - fell_at.1) / TILE;
    assert!(
        home <= KART_RESPAWN_REACH_TILES,
        "put back {home} tiles from where it fell"
    );
    // Not the gate fallback, which puts a car on a gate's exact centre.
    for g in &track.gates {
        assert!(
            hypot(kt.x - g.x, kt.y - g.y) > 1.0,
            "put on gate {}'s own centre, which is the fallback",
            g.index
        );
    }
    let (c, r) = ((kt.x / TILE).floor() as i32, (kt.y / TILE).floor() as i32);
    assert!(!is_rough(&track, c, r), "put back on the grass rather than on the road");
    for dr in -1..=1 {
        for dc in -1..=1 {
            assert_ne!(os.tile_map.get(c + dc, r + dr), -1, "put back on the lip of the drop");
        }
    }
}

/// A kart cannot leave the map, barrier or no barrier.
#[test]
fn a_kart_cannot_leave_the_map_barrier_or_no_barrier() {
    let mut os = world("raceway");
    let d = os.add_player(Some("char_0"), Some("Wall"), None, Some("wall"));
    let k = kart_of_owner(&os, d);
    {
        let kt = kart_mut(&mut os, k);
        kt.driver_id = Some(d);
        kt.state = KartState::Drive;
        kt.heading = PI / 2.0;
    }
    for _ in 0..(RACE_TICK_HZ * 4.0) as usize {
        kart_mut(&mut os, k).input = KartInput { throttle: 1, steer: 0 };
        tick(&mut os);
    }
    let kt = kart(&os, k);
    assert!(kt.x >= 0.0 && kt.y >= 0.0, "left the map to the north or west");
    assert!(
        kt.x <= os.layout.cols as f64 * 16.0 && kt.y <= os.layout.rows as f64 * 16.0,
        "left the map"
    );
    assert!(
        hypot(kt.vx, kt.vy) < KART_MAX_SPEED_PX_PER_SEC,
        "gained speed by driving into a wall"
    );
}

/// The kind of a placement's EFFECTIVE action. The stored map (sanitized by the save path) carries
/// a fountain's `appliance` on its tile, not on the placement, where the raw import spelled it out.
fn placed_kind(os: &OfficeState, f: &pa_world::layout::PlacedFurniture) -> Option<&'static str> {
    let e = os.entry_for(f);
    pa_sim::layout::furniture_catalog::effective_action(f, e.as_ref()).map(kind)
}

fn spawn_points(os: &OfficeState) -> Vec<(i32, i32)> {
    let cols = os.layout.cols;
    os.layout
        .tile_actions()
        .iter()
        .enumerate()
        .filter(|(_, a)| matches!(a, Some(Action::SpawnPoint)))
        .map(|(i, _)| (i as i32 % cols, i as i32 / cols))
        .collect()
}

/// You can walk from the grid to the timing board and to the water.
#[test]
fn you_can_walk_from_the_grid_to_the_timing_board_and_to_the_water() {
    let mut os = world("raceway");
    let spawns = spawn_points(&os);
    assert_eq!(spawns.len(), 1, "the map marks {} arrival points", spawns.len());
    for want in ["raceRecords", "appliance", "portal"] {
        let item = os
            .layout
            .furniture
            .iter()
            .find(|f| placed_kind(&os, f) == Some(want))
            .cloned();
        let item = item.unwrap_or_else(|| panic!("nothing placed carries a \"{want}\" action"));
        let who = os.add_player(
            Some("char_0"),
            Some(&format!("W-{want}")),
            None,
            Some(&format!("w-{want}")),
        );
        {
            let ch = os.characters.get_mut(&who).unwrap();
            (ch.tile_col, ch.tile_row) = spawns[0];
            (ch.x, ch.y) = (spawns[0].0 as f64 * TILE + 8.0, spawns[0].1 as f64 * TILE + 8.0);
        }
        let reached = if want == "appliance" {
            os.use_appliance(who, item.col, item.row)
        } else {
            os.walk_player_to_action(who, item.col, item.row)
        };
        assert!(
            reached,
            "\"{want}\" at ({}, {}) cannot be walked to from the grid",
            item.col, item.row
        );
    }
}

/// A busy arrival point spreads into the cells beside it.
#[test]
fn a_busy_arrival_point_spreads_into_the_cells_beside_it() {
    let mut os = world("raceway");
    let at = spawn_points(&os)[0];
    let mut far = Vec::new();
    for n in 0..10 {
        let id = os.add_player(
            Some("char_0"),
            Some(&format!("P{n}")),
            Some(Tile::new(at.0, at.1)),
            Some(&format!("spread-{n}")),
        );
        let ch = &os.characters[&id];
        far.push((ch.tile_col - at.0).abs().max((ch.tile_row - at.1).abs()));
    }
    assert_eq!(far[0], 0, "the first arrival did not get the arrival tile");
    let worst = *far.iter().max().unwrap();
    assert!(worst <= 3, "the tenth arrival landed {worst} tiles away");
    let where_: HashSet<(i32, i32)> = os.characters.values().map(|c| (c.tile_col, c.tile_row)).collect();
    assert_eq!(where_.len(), 10, "ten arrivals ended up on {} tiles", where_.len());
}

/// A car brakes far worse on ice than on road.
#[test]
fn a_car_brakes_far_worse_on_ice_than_on_road() {
    let mut os = world("raceway");
    let track = os.race_track().unwrap().clone();
    assert!(!track.ice.is_empty(), "the raceway carries no ice");
    let (_, k) = driver(&mut os, "Skater");
    os.set_race_setup(&RaceSetupPatch {
        bots: Some(0.0),
        ..Default::default()
    });
    assert!(os.start_race(None, NO_RECORDS));
    until_lights_out(&mut os);
    let icy = |os: &OfficeState| {
        let kt = kart(os, k);
        is_ice(&track, (kt.x / TILE).floor() as i32, (kt.y / TILE).floor() as i32)
    };
    let brake_from = |os: &mut OfficeState, want_ice: bool| -> f64 {
        for _ in 0..(120.0 / DT).round() as usize {
            let input = {
                let w = KartWorld {
                    tile_map: &os.tile_map,
                    blocked_tiles: &os.blocked_tiles,
                    walls: os.walls(),
                    track: &track,
                };
                racer_input(kart(os, k), &w, RacerSkill { level: 1.0 })
            };
            kart_mut(os, k).input = input;
            tick(os);
            let kt = kart(os, k);
            if hypot(kt.vx, kt.vy) > KART_MAX_SPEED_PX_PER_SEC * 0.9 && icy(os) == want_ice {
                break;
            }
        }
        assert_eq!(
            icy(os),
            want_ice,
            "never got the car {} the ice at speed",
            if want_ice { "onto" } else { "off" }
        );
        let (x0, y0) = (kart(os, k).x, kart(os, k).y);
        for _ in 0..(12.0 / DT).round() as usize {
            if hypot(kart(os, k).vx, kart(os, k).vy) <= 15.0 {
                break;
            }
            kart_mut(os, k).input = KartInput { throttle: -1, steer: 0 };
            tick(os);
        }
        hypot(kart(os, k).x - x0, kart(os, k).y - y0) / TILE
    };
    let on_ice = brake_from(&mut os, true);
    let on_road = brake_from(&mut os, false);
    assert!(
        on_ice > on_road * 1.8,
        "ice stopped the car in {on_ice} tiles against {on_road} on road"
    );
}

/// The ice sits on the road and on nothing else.
#[test]
fn the_ice_sits_on_the_road_and_on_nothing_else() {
    let t = race_track(&common::layout("raceway")).unwrap();
    for (c, r) in t.ice.iter() {
        assert!(!is_rough(&t, c, r), "ice at {c},{r} is also rough");
        assert!(!is_boost(&t, c, r), "ice at {c},{r} is also a boost pad");
        assert!(!is_item_box(&t, c, r), "ice at {c},{r} is also an item box");
        assert!(
            t.grid
                .iter()
                .all(|g| hypot(g.0 / TILE - c as f64, g.1 / TILE - r as f64) > 2.0),
            "ice at {c},{r} is on the grid"
        );
    }
    let rows: HashSet<i32> = t.ice.iter().map(|(_, r)| r).collect();
    let cols: HashSet<i32> = t.ice.iter().map(|(c, _)| c).collect();
    assert!(
        rows.len().min(cols.len()) >= 6,
        "the ice is {}x{} cells",
        cols.len(),
        rows.len()
    );
}

/// The gorge has a drawn shoreline, on the land and nowhere else.
#[test]
fn the_gorge_has_a_drawn_shoreline_on_the_land_and_nowhere_else() {
    let l = common::layout("raceway");
    let decals = l.decals();
    let shore: Vec<_> = decals.iter().filter(|d| d.id.starts_with("TRACK_SHORE_")).collect();
    assert!(shore.len() > 20, "the map carries only {} shore cells", shore.len());
    let wet: HashSet<(i32, i32)> = decals
        .iter()
        .filter(|d| d.id.starts_with("OW_"))
        .map(|d| (d.col, d.row))
        .collect();
    assert!(wet.len() > 100, "the map carries only {} water cells", wet.len());
    let t = race_track(&l).unwrap();
    for d in shore {
        let at = (d.col, d.row);
        assert!(!wet.contains(&at), "a shore tile sits in the water at {at:?}");
        assert_ne!(
            l.tiles[(d.row * l.cols + d.col) as usize],
            -1,
            "a shore tile sits on a void cell at {at:?}"
        );
        assert!(
            is_rough(&t, d.col, d.row),
            "a shore tile sits on the racing surface at {at:?}"
        );
        let touches =
            (-1..=1).any(|dr| (-1..=1).any(|dc| (dc != 0 || dr != 0) && wet.contains(&(d.col + dc, d.row + dr))));
        assert!(touches, "a shore tile at {at:?} touches no water at all");
    }
}

/// The raceway carries one of every kind of content the format has.
#[test]
fn the_raceway_carries_one_of_every_kind_of_content_the_format_has() {
    let l = common::layout("raceway");
    assert!(l.furniture.len() >= 8);
    assert!(!l.images().is_empty(), "no picture on the map");
    assert!(l.texts().len() >= 2, "no text labels on the map");
    let rough = l
        .surfaces
        .as_ref()
        .and_then(|s| s.get(&pa_world::layout::SurfaceKind::Rough))
        .map_or(0, Vec::len);
    assert!(rough > 100, "nothing is marked as off the racing surface");
    assert!(
        l.decals().iter().any(|d| d.occludes != Some(true)),
        "nothing on the flat decal layer"
    );
    assert!(
        l.decals().iter().any(|d| d.occludes == Some(true)),
        "nothing on the standing decal layer"
    );
    let mut kinds: HashSet<&str> = l.tile_actions().iter().flatten().map(kind).collect();
    let os = world("raceway");
    kinds.extend(l.furniture.iter().filter_map(|f| placed_kind(&os, f)));
    for want in [
        "raceGate",
        "raceStart",
        "spawnPoint",
        "raceRecords",
        "appliance",
        "portal",
    ] {
        assert!(
            kinds.contains(want),
            "nothing on the raceway carries a \"{want}\" action"
        );
    }
}
