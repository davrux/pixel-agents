//! `server/src/petChase.int.test.ts`: who hunts whom is ONE species table, fleeing is that table
//! read backwards, a walking pet notices what it passes, and a chase is bounded in steps.

mod pet_support;

use std::sync::{Arc, Mutex};

use pa_sim::constants::{PET_CHASE_RANGE_TILES, PET_SHOO_RADIUS_TILES};
use pa_sim::engine::pets::PetAffordances;
use pa_sim::layout::tile_map::find_path;
use pa_sim::rng::Rng;
use pa_sim::sprites::character_spec::resolve_pet_config;
use pa_sim::types::*;
use pa_sim::wall_edges::{empty_wall_edges, v_index};
use pet_support::*;
use serde_json::json;

const MUTUAL: ChaseTable = [
    (PetKind::Dog, &[PetKind::Cat]),
    (PetKind::Cat, &[PetKind::Dog]),
    (PetKind::Bird, &[]),
];
const CHAIN: ChaseTable = [
    (PetKind::Dog, &[PetKind::Cat]),
    (PetKind::Cat, &[PetKind::Bird]),
    (PetKind::Bird, &[]),
];
const RING: ChaseTable = [
    (PetKind::Dog, &[PetKind::Cat]),
    (PetKind::Cat, &[PetKind::Bird]),
    (PetKind::Bird, &[PetKind::Dog]),
];

/// The relation is stated once; fleeing is derived, and the ring gives everyone one of each.
#[test]
fn the_table_states_the_relation_and_nothing_states_the_reverse() {
    assert_eq!(hunts(PetKind::Dog, &CHASES), &[PetKind::Cat]);
    assert_eq!(hunts(PetKind::Cat, &CHASES), &[PetKind::Bird]);
    assert_eq!(
        hunts(PetKind::Bird, &CHASES),
        &[PetKind::Dog],
        "a bird sees off dogs, which closes the ring"
    );
    assert_eq!(flees_from(PetKind::Cat, &CHASES), vec![PetKind::Dog]);
    assert_eq!(flees_from(PetKind::Bird, &CHASES), vec![PetKind::Cat]);
    assert_eq!(flees_from(PetKind::Dog, &CHASES), vec![PetKind::Bird]);
    for kind in PetKind::ALL {
        assert_eq!(hunts(kind, &CHASES).len(), 1, "{kind:?} does not hunt exactly one kind");
        assert_eq!(
            flees_from(kind, &CHASES).len(),
            1,
            "{kind:?} is not hunted by exactly one kind"
        );
    }
    assert!(chases(PetKind::Dog, PetKind::Cat, &CHASES));
    assert!(chases(PetKind::Cat, PetKind::Bird, &CHASES));
    assert!(chases(PetKind::Bird, PetKind::Dog, &CHASES));
    assert!(
        !chases(PetKind::Dog, PetKind::Bird, &CHASES),
        "the ring is not transitive"
    );
    assert!(
        !chases(PetKind::Cat, PetKind::Dog, &CHASES),
        "one-directional unless stated twice"
    );
    assert!(
        !chases(PetKind::Dog, PetKind::Dog, &CHASES),
        "nothing hunts its own kind"
    );
}

/// The subtraction in `flees_from` is what makes a mutual pairing come out as neither fleeing.
#[test]
fn a_mutual_pairing_leaves_nobody_fleeing() {
    assert!(flees_from(PetKind::Cat, &MUTUAL).is_empty());
    assert!(flees_from(PetKind::Dog, &MUTUAL).is_empty());
    assert!(chases(PetKind::Dog, PetKind::Cat, &MUTUAL) && chases(PetKind::Cat, PetKind::Dog, &MUTUAL));
    assert_eq!(flees_from(PetKind::Bird, &CHAIN), vec![PetKind::Cat]);
    assert!(
        flees_from(PetKind::Dog, &CHAIN).is_empty(),
        "the end of a chain flees nothing"
    );
    assert_eq!(
        flees_from(PetKind::Dog, &RING),
        vec![PetKind::Bird],
        "a ring is not mutual"
    );
    assert_eq!(flees_from(PetKind::Cat, &RING), vec![PetKind::Dog]);
    assert_eq!(flees_from(PetKind::Bird, &RING), vec![PetKind::Cat]);
}

/// No kind hunts itself, no quarry is named twice, and every kind has a row.
#[test]
fn the_table_is_well_formed_no_kind_hunts_itself_and_every_quarry_exists() {
    for (hunter, quarry) in CHASES {
        let mut seen = quarry.to_vec();
        seen.dedup();
        assert_eq!(seen.len(), quarry.len(), "{hunter:?} names a quarry twice");
        assert!(!quarry.contains(&hunter), "{hunter:?} hunts its own kind");
    }
    for kind in PetKind::ALL {
        assert!(CHASES.iter().any(|(k, _)| *k == kind), "{kind:?} has no row");
    }
}

/// The affordances handed to the brain come from the table and the shoo radius alone.
#[test]
fn the_engine_resolves_chase_and_flee_from_the_table_alone() {
    let seen = |kinds: &[(i32, PetKind)], apart: i32| -> Vec<PetAffordances> {
        let mut os = world(32, 8);
        for (i, (id, kind)) in kinds.iter().enumerate() {
            place(&mut os, *id, *kind, 2 + i as i32 * apart, 4);
        }
        let out: Arc<Mutex<Vec<(i32, PetAffordances)>>> = Arc::default();
        let sink = out.clone();
        os.set_pet_decider(Some(Box::new(move |p, aff, _: &mut Rng| {
            let mut o = sink.lock().unwrap();
            if !o.iter().any(|(id, _)| *id == p.id) {
                o.push((p.id, aff));
            }
            PetAction::Wander
        })));
        for _ in 0..200 {
            if out.lock().unwrap().len() >= kinds.len() {
                break;
            }
            os.update(1.0 / 20.0, 0.0);
        }
        let o = out.lock().unwrap();
        assert_eq!(o.len(), kinds.len(), "not every pet asked its brain for a decision");
        kinds
            .iter()
            .map(|(id, _)| o.iter().find(|(i, _)| i == id).unwrap().1)
            .collect()
    };
    let dc = seen(&[(1, PetKind::Dog), (2, PetKind::Cat)], 1);
    assert!(dc[0].can_chase, "a dog beside a cat is not offered the chase");
    assert!(!dc[0].threatened, "nothing hunts a dog here");
    assert!(dc[1].threatened, "a cat beside a dog does not know it is prey");
    assert!(!dc[1].can_chase, "with no bird around, the cat has nothing to hunt");

    let bd = seen(&[(1, PetKind::Bird), (2, PetKind::Dog)], 1);
    assert!(bd[0].can_chase);
    assert!(!bd[0].threatened);
    assert!(bd[1].threatened);
    assert!(!bd[1].can_chase);

    let far = seen(&[(1, PetKind::Dog), (2, PetKind::Cat)], 28);
    assert!(
        !far[0].can_chase,
        "a dog across the map is offered a chase it cannot see"
    );
    assert!(!far[1].threatened);
}

/// A walking pet looks up on the re-aim cadence; a sitting one is deliberately left alone.
#[test]
fn a_walking_pet_notices_what_it_passes_and_a_sitting_one_is_left_in_peace() {
    let start = |os: &mut pa_sim::OfficeState, id, kind, col, row| {
        place(os, id, kind, col, row);
        pet_mut(os, id).wander_timer = 999.0;
    };
    // Put a pet on a walk along its row without going through a (random) decision.
    let send_walking = |os: &mut pa_sim::OfficeState, id: i32, to_col: i32| {
        let p = pet_mut(os, id);
        p.state = PetState::Wander;
        p.path.clear();
        let step = (to_col - p.tile_col).signum();
        let mut c = p.tile_col + step;
        loop {
            p.path.push_back(Tile::new(c, p.tile_row));
            if c == to_col {
                break;
            }
            c += step;
        }
        p.move_progress = 0.0;
    };

    let mut os = world(40, 8);
    start(&mut os, 1, PetKind::Dog, 4, 4);
    start(&mut os, 2, PetKind::Cat, 7, 4);
    decide(&mut os, |_| PetAction::Wander);
    send_walking(&mut os, 1, 30);
    for _ in 0..40 {
        if pet(&os, 1).reaction.is_some() {
            break;
        }
        os.update(1.0 / 20.0, 0.0);
    }
    assert_eq!(
        pet(&os, 1).reaction,
        Some(Reaction::Chase),
        "a dog walking past a cat never looked up"
    );
    assert!(!pet(&os, 1).path.is_empty(), "it noticed the cat but has no path to it");

    let mut os2 = world(40, 8);
    start(&mut os2, 1, PetKind::Cat, 20, 4);
    start(&mut os2, 2, PetKind::Dog, 23, 4);
    decide(&mut os2, |_| PetAction::Wander);
    send_walking(&mut os2, 1, 2);
    for _ in 0..40 {
        if pet(&os2, 1).reaction.is_some() {
            break;
        }
        os2.update(1.0 / 20.0, 0.0);
    }
    assert_eq!(
        pet(&os2, 1).reaction,
        Some(Reaction::Flee),
        "a cat walking past a dog did not bolt"
    );
    assert_eq!(pet(&os2, 2).reaction, None, "the pinned dog should not have moved");

    let mut os3 = world(40, 8);
    start(&mut os3, 1, PetKind::Dog, 4, 4);
    pet_mut(&mut os3, 1).state = PetState::Sit;
    pet_mut(&mut os3, 1).sit_timer = 60.0;
    start(&mut os3, 2, PetKind::Cat, 6, 4);
    decide(&mut os3, |_| PetAction::Wander);
    tick(&mut os3, 3.0);
    assert_eq!(pet(&os3, 1).state, PetState::Sit, "the napping dog got up");
    assert_eq!(pet(&os3, 1).reaction, None, "a sitting pet must not take up a chase");
}

/// `chaseCats`/`fleeDogs`/`drink` are read as fallbacks, so a stored animal keeps its switches.
#[test]
fn a_pet_saved_before_the_rename_keeps_its_switches() {
    let legacy = resolve_pet_config(Some(&json!({
        "active": true, "minSec": 60, "maxSec": 180, "maxConcurrent": 1,
        "behaviors": { "rest": false, "chaseCats": false, "fleeDogs": false, "drink": false, "talk": false }
    })));
    let b = legacy.behaviors;
    assert_eq!([b.rest, b.chase, b.flee, b.feed_drink, b.talk], [false; 5]);
    let both = resolve_pet_config(Some(
        &json!({ "behaviors": { "chase": true, "chaseCats": false, "drink": false } }),
    ));
    assert!(both.behaviors.chase, "the current name decides");
    assert!(!both.behaviors.feed_drink, "the old one is honoured where it is alone");
    assert!(both.behaviors.talk, "an absent switch defaults on");
    assert!(resolve_pet_config(Some(&json!({}))).behaviors.chase);
    assert!(
        !chases(PetKind::Bird, PetKind::Cat, &CHASES),
        "no switch can add a quarry the table does not name"
    );
    assert!(resolve_pet_config(Some(&json!({}))).behaviors.flee);
}

const COLS: i32 = 32;
const ROWS: i32 = 14;

/// A wall down column boundary 16 except at `open_rows`.
fn walled_world(open_rows: &[i32]) -> pa_sim::OfficeState {
    let mut walls = empty_wall_edges(COLS, ROWS);
    for row in 0..ROWS {
        if !open_rows.contains(&row) {
            walls.vertical[v_index(COLS, 16, row) as usize] = true;
        }
    }
    let mut l = open_layout(COLS, ROWS);
    l.walls = Some(walls);
    world_from(l, 7)
}

fn chase_route(os: &mut pa_sim::OfficeState, id: i32) -> Option<Path> {
    let mut p = os.pets[&id].clone();
    os.navigate_pet_reaction(&mut p, PetAction::Chase)
}

/// The step bound must exceed the ten steps a diagonal Chebyshev 5 already costs.
#[test]
fn the_bound_is_wider_than_the_open_floor_worst_case_whatever_the_radius_becomes() {
    const { assert!(PET_CHASE_RANGE_TILES > 2 * PET_SHOO_RADIUS_TILES) };
}

/// The farthest legal quarry, diagonally on open floor, is ten steps — and is chased.
#[test]
fn the_open_floor_worst_case_still_chases_a_diagonal_quarry_is_ten_steps_away() {
    let mut os = walled_world(&(0..ROWS).collect::<Vec<_>>());
    place(&mut os, 1, PetKind::Dog, 6, 3);
    place(&mut os, 2, PetKind::Cat, 11, 8);
    let route = chase_route(&mut os, 1).expect("the farthest legal quarry was refused");
    assert_eq!(route.len(), 10);
    decide(&mut os, |p| {
        if p.kind == PetKind::Dog {
            PetAction::Chase
        } else {
            PetAction::Wander
        }
    });
    os.update(1.0 / 20.0, 0.0);
    assert_eq!(
        pet(&os, 1).reaction,
        Some(Reaction::Chase),
        "the dog was handed a route and did not take it"
    );
}

/// A doorway inside the bound is still walked round; only a wall is refused.
#[test]
fn a_detour_is_still_walked_only_a_wall_is_not() {
    let mut os = walled_world(&[5]);
    place(&mut os, 1, PetKind::Dog, 14, 3);
    place(&mut os, 2, PetKind::Cat, 19, 3);
    let route = chase_route(&mut os, 1).expect("a doorway inside the bound must still be chased through");
    assert!(route.len() > 5, "the fixture is not making the dog go round anything");
    assert!(route.len() as i32 <= PET_CHASE_RANGE_TILES);
    assert_eq!(route.back().unwrap().col, 19);
}

/// Behind a wall: the affordance still sees the cat, but no chase starts and the dog does not stall.
#[test]
fn a_quarry_five_tiles_away_behind_a_wall_starts_no_chase_and_the_hunter_does_not_stall() {
    let mut os = walled_world(&[12, 13]);
    place(&mut os, 1, PetKind::Dog, 14, 3);
    place(&mut os, 2, PetKind::Cat, 19, 3);
    pet_mut(&mut os, 2).wander_timer = 999.0;
    let unbounded = find_path(14, 3, 19, 3, &os.tile_map, &os.blocked_tiles, None, os.walls(), None);
    assert!(
        unbounded.len() as i32 > PET_CHASE_RANGE_TILES,
        "the fixture must leave a route longer than the bound"
    );
    assert!(
        chase_route(&mut os, 1).is_none(),
        "the hunter took a route longer than the bound"
    );

    let offered: Arc<Mutex<Vec<PetAffordances>>> = Arc::default();
    let sink = offered.clone();
    os.set_pet_decider(Some(Box::new(move |p, aff, _: &mut Rng| {
        let mut o = sink.lock().unwrap();
        if p.id == 1 && o.is_empty() {
            o.push(aff);
        }
        if p.kind == PetKind::Dog {
            PetAction::Chase
        } else {
            PetAction::Wander
        }
    })));
    os.update(1.0 / 20.0, 0.0);
    {
        let o = offered.lock().unwrap();
        assert_eq!(o.len(), 1, "the dog never asked its brain");
        assert!(o[0].can_chase, "reachability is not the affordance's question");
    }
    assert_eq!(pet(&os, 1).reaction, None, "a chase started anyway");
    for _ in 0..40 {
        os.update(1.0 / 20.0, 0.0);
        assert_eq!(pet(&os, 1).reaction, None, "a chase started on a later tick");
    }
    let d = pet(&os, 1);
    assert!(
        d.state == PetState::Wander || d.wander_timer > 0.0,
        "the refusal left the dog stalled"
    );
}
