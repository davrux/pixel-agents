//! layoutDerived.int.test.ts: what is derived from the layout is rebuilt WITH the layout. (The
//! Colyseus-encoder and SimRoom-source halves belong to the server.)

mod support;

use std::collections::HashSet;

use pa_sim::constants::SPAWN_PROBE_TRIES;
use pa_sim::engine::pets::create_pet;
use pa_sim::rng::Rng;
use pa_sim::types::*;
use support::{floor, place, world_of};

const COLS: i32 = 20;
const ROWS: i32 = 20;

fn pet(os: &mut pa_sim::OfficeState, col: i32, row: i32) {
    let mut p = create_pet(1, PetKind::Cat, 0, Tile::new(col, row), &mut Rng::constant(0.5));
    p.state = PetState::Idle;
    p.effect = None;
    p.wander_timer = 0.0;
    os.insert_pet(p);
}

fn offers(os: &pa_sim::OfficeState, uid: &str) -> bool {
    let p = &os.pets[&1];
    os.pet_target_specs(p, PetAction::Sit)
        .iter()
        .any(|s| s.furniture_uid.as_deref() == Some(uid))
}

/// A perch a pushed map removed stops being offered.
#[test]
fn a_perch_a_pushed_map_removed_stops_being_offered() {
    let mut os = world_of(floor(COLS, ROWS, vec![place("COFFEE_TABLE", 8, 8, None)]));
    pet(&mut os, 2, 2);
    let uid = "COFFEE_TABLE-8-8";
    assert!(offers(&os, uid), "the fixture does not offer the perch");
    let (f, s) = os.derived_cell_counts();
    assert!(f > 0 && s > 0);
    os.rebuild_from_layout(floor(COLS, ROWS, vec![]), None);
    pet(&mut os, 2, 2);
    assert!(!offers(&os, uid), "the derived tables went stale");
    assert_eq!(os.derived_cell_counts(), (0, 0));
}

/// The spawn pool follows the map, and never offers a cell furniture stands on.
#[test]
fn the_spawn_pool_follows_the_map_and_never_offers_a_cell_furniture_stands_on() {
    let mut os = world_of(floor(COLS, ROWS, vec![place("COFFEE_TABLE", 8, 8, None)]));
    assert_eq!(
        os.spawnable_pool().len(),
        (COLS * ROWS) as usize - os.derived_cell_counts().0
    );
    os.rebuild_from_layout(floor(8, 8, vec![]), None);
    assert!(os.spawnable_pool().iter().all(|t| t.col < 8 && t.row < 8));
    assert_eq!(os.spawnable_pool().len(), 64);
}

/// A rebuild replaces the layout wholesale (what SimRoom keys its cached frame on).
#[test]
fn rebuild_from_layout_replaces_the_layout_object() {
    let mut os = world_of(floor(COLS, ROWS, vec![]));
    let before = os.get_layout().clone();
    os.rebuild_from_layout(floor(COLS, ROWS, vec![place("COFFEE_TABLE", 4, 4, None)]), None);
    assert_ne!(*os.get_layout(), before);
}

/// A seat an active agent faces makes its perch unavailable.
#[test]
fn a_seat_an_active_agent_faces_makes_its_perch_unavailable() {
    let os0 = world_of(floor(COLS, ROWS, vec![place("WOODEN_CHAIR_BACK", 6, 6, None)]));
    let seat = os0
        .points
        .values()
        .find(|p| p.posture == Posture::Sit)
        .expect("a seat")
        .clone();
    let (dc, dr) = match seat.facing_dir {
        Direction::Right => (1, 0),
        Direction::Left => (-1, 0),
        Direction::Down => (0, 1),
        Direction::Up => (0, -1),
    };
    let (pc, pr) = (seat.col + dc, seat.row + dr);
    let mut os = os0;
    os.rebuild_from_layout(
        floor(
            COLS,
            ROWS,
            vec![
                place("WOODEN_CHAIR_BACK", 6, 6, None),
                place("COFFEE_TABLE", pc, pr, None),
            ],
        ),
        None,
    );
    let uid = format!("COFFEE_TABLE-{pc}-{pr}");
    assert!(
        !os.pet_unavailable_furniture().contains(uid.as_str()),
        "blocked with nobody sitting"
    );
    os.add_agent(1, Some("char_0"), None, false, None);
    let seat_id = os
        .points
        .iter()
        .find(|(_, p)| p.posture == Posture::Sit && p.col == seat.col && p.row == seat.row)
        .map(|(u, _)| u.clone())
        .expect("seat id");
    {
        let ch = os.characters.get_mut(&1).unwrap();
        ch.home_point_id = Some(seat_id);
        ch.is_active = true;
    }
    assert!(
        os.pet_unavailable_furniture().contains(uid.as_str()),
        "a working agent's perch is offered"
    );
    pet(&mut os, 2, 2);
    assert!(
        !offers(&os, &uid),
        "the target search offers a perch the agent is using"
    );
    os.characters.get_mut(&1).unwrap().is_active = false;
    assert!(
        !os.pet_unavailable_furniture().contains(uid.as_str()),
        "an inactive agent still blocks it"
    );
}

/// A spawn never lands on furniture or an occupant — crowded or not.
#[test]
fn a_spawn_never_lands_on_furniture_an_occupant_or_a_meeting_area_crowded_or_not() {
    let mut os = world_of(floor(8, 8, vec![place("COFFEE_TABLE", 3, 3, None)]));
    let furniture: HashSet<(i32, i32)> = (0..8)
        .flat_map(|c| (0..8).map(move |r| (c, r)))
        .filter(|(c, r)| !os.footprint_uids_at(*c, *r).is_empty())
        .collect();
    let mut taken: HashSet<(i32, i32)> = HashSet::new();
    for n in 1..=60 {
        let t = os.find_free_spawn_tile(None);
        let key = (t.col, t.row);
        let free = os.spawnable_pool().len() as i64 - taken.len() as i64;
        if free > 0 {
            assert!(!furniture.contains(&key), "spawn {n} landed on furniture at {key:?}");
            assert!(
                !taken.contains(&key),
                "spawn {n} landed on somebody at {key:?} with {free} free"
            );
        }
        taken.insert(key);
        os.add_agent(n, Some("char_0"), None, false, None);
        let ch = os.characters.get_mut(&n).unwrap();
        ch.tile_col = t.col;
        ch.tile_row = t.row;
    }
    assert!(taken.len() > SPAWN_PROBE_TRIES);
}

/// The spawn choice is still spread over the map.
#[test]
fn the_spawn_choice_is_still_spread_over_the_map() {
    let mut os = world_of(floor(COLS, ROWS, vec![]));
    let seen: HashSet<(i32, i32)> = (0..60)
        .map(|_| os.find_free_spawn_tile(None))
        .map(|t| (t.col, t.row))
        .collect();
    assert!(seen.len() > 30, "60 spawns landed on {} tiles", seen.len());
}
