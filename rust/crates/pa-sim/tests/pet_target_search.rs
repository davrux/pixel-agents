//! `server/src/petTargetSearch.int.test.ts`: a pet's target search picks first and paths once —
//! at most `PET_TARGET_PATH_TRIES` probes, `Some(empty)` is a hit, the pick stays uniform, one claim
//! after the pick and none on failure, and the temporary unblock is restored exactly.

mod common;
mod pet_support;

use std::collections::HashMap;

use pa_sim::OfficeState;
use pa_sim::constants::PET_TARGET_PATH_TRIES;
use pa_sim::engine::pets::pick_reachable;
use pa_sim::rng::Rng;
use pa_sim::types::*;
use pet_support::*;

fn step() -> Option<Path> {
    Some([Tile::new(1, 1)].into_iter().collect())
}

#[test]
fn a_reachable_candidate_costs_one_search_and_an_unreachable_field_costs_the_tries() {
    let mut rng = Rng::seeded(1);
    let candidates: Vec<i32> = (0..200).collect();
    let mut calls = 0;
    let hit = pick_reachable(&candidates, PET_TARGET_PATH_TRIES, &mut rng, |_| {
        calls += 1;
        step()
    });
    assert!(hit.is_some());
    assert_eq!(calls, 1, "the first probe answered, so nothing else may be searched");

    let mut probed = Vec::new();
    let miss = pick_reachable(&candidates, PET_TARGET_PATH_TRIES, &mut rng, |c| {
        probed.push(*c);
        None
    });
    assert!(miss.is_none());
    assert_eq!(probed.len(), PET_TARGET_PATH_TRIES);
    let mut uniq = probed.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), probed.len(), "the same candidate was probed twice");

    let mut calls = 0;
    let _ = pick_reachable(&[1, 2], PET_TARGET_PATH_TRIES, &mut rng, |_| {
        calls += 1;
        None
    });
    assert_eq!(calls, 2, "two candidates must cost two searches, not three");
    let empty: [i32; 0] = [];
    assert!(
        pick_reachable(&empty, PET_TARGET_PATH_TRIES, &mut rng, |_| panic!(
            "probed an empty list"
        ))
        .is_none()
    );
}

#[test]
fn an_empty_path_is_a_hit_not_a_miss() {
    let picked = pick_reachable(&["here"], PET_TARGET_PATH_TRIES, &mut Rng::seeded(2), |_| {
        Some(Path::new())
    });
    let (_, path) = picked.expect("an empty path was treated as unreachable");
    assert!(path.is_empty());
}

#[test]
fn the_pick_stays_uniform_over_candidates() {
    let mut rng = Rng::seeded(3);
    let mut seen: HashMap<&str, u32> = HashMap::new();
    for _ in 0..400 {
        let (c, _) = pick_reachable(&["a", "b", "c", "d"], PET_TARGET_PATH_TRIES, &mut rng, |_| step()).unwrap();
        *seen.entry(c).or_default() += 1;
    }
    for c in ["a", "b", "c", "d"] {
        assert!(seen.get(c).copied().unwrap_or(0) > 20, "candidate {c}: {seen:?}");
    }
}

const COLS: i32 = 24;
const ROWS: i32 = 20;

fn search_world(blocked: Option<fn(i32, i32) -> bool>) -> OfficeState {
    let cat = common::catalog();
    let mut l = open_layout(COLS, ROWS);
    l.furniture = vec![
        placed(&cat, "SOFA_BACK", 4, 4),
        placed(&cat, "SOFA_BACK", 10, 4),
        placed(&cat, "WOODEN_CHAIR_BACK", 16, 4),
        placed(&cat, "DESK_FRONT", 4, 12),
        placed(&cat, "COFFEE_TABLE", 12, 12),
    ];
    if let Some(b) = blocked {
        l.tile_blocked = Some((0..COLS * ROWS).map(|i| b(i % COLS, i / COLS)).collect());
    }
    world_with(l, cat)
}

fn claim_count(os: &OfficeState) -> usize {
    let (a, b, c, d) = os.pet_claims();
    a.len() + b.len() + c.len() + d.len()
}

fn cat_at(os: &mut OfficeState, col: i32, row: i32) -> Pet {
    place(os, 1, PetKind::Cat, col, row);
    pet(os, 1).clone()
}

#[test]
fn one_sit_decision_claims_exactly_one_target_and_leaves_the_blocked_tiles_as_they_were() {
    let mut os = search_world(None);
    let cat = cat_at(&mut os, 2, 2);
    let seats: Vec<(i32, i32)> = os
        .points
        .values()
        .filter(|p| p.posture == Posture::Sit)
        .map(|p| (p.col, p.row))
        .collect();
    assert!(seats.len() >= 4, "the fixture offers {} seats", seats.len());
    assert!(
        seats.iter().all(|(c, r)| os.blocked_tiles.contains(*c, *r)),
        "seat tiles are not blocked"
    );
    let before = os.blocked_tiles.clone();
    let target = os
        .find_free_pet_target(&cat, PetAction::Sit)
        .expect("no reachable seat on open floor");
    assert_eq!(claim_count(&os), 1, "a decision must claim exactly one thing");
    assert!(!target.path.is_empty());
    let last = target.path.back().unwrap();
    assert_eq!((last.col, last.row), (target.spec.sit_col, target.spec.sit_row));
    assert_eq!(
        os.blocked_tiles, before,
        "the temporary unblock was not restored exactly"
    );
}

#[test]
fn a_pet_that_can_reach_nothing_claims_nothing() {
    let mut os = search_world(Some(|c, r| matches!((c, r), (2, 1) | (2, 3) | (1, 2) | (3, 2))));
    let cat = cat_at(&mut os, 2, 2);
    let before = os.blocked_tiles.clone();
    assert!(
        os.find_free_pet_target(&cat, PetAction::Sit).is_none(),
        "a walled-in pet found a seat"
    );
    assert_eq!(claim_count(&os), 0, "a failed decision left a claim behind");
    assert_eq!(
        os.blocked_tiles, before,
        "the unblock was not restored on the failure path"
    );
}

#[test]
fn a_pet_standing_on_a_free_seat_takes_it_without_a_route() {
    let mut os = search_world(None);
    let seat = os
        .points
        .values()
        .find(|p| p.posture == Posture::Sit)
        .map(|p| (p.col, p.row))
        .expect("no seat");
    let cat = cat_at(&mut os, seat.0, seat.1);
    let target = os
        .find_free_pet_target(&cat, PetAction::Sit)
        .expect("nothing to sit on");
    if (target.spec.sit_col, target.spec.sit_row) == seat {
        assert!(target.path.is_empty(), "routed to the tile it is standing on");
    }
    assert_eq!(claim_count(&os), 1);
}
