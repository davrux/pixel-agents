//! `server/src/petFleePath.int.test.ts`: `path_away_from` has two answers — a dash and a bounded
//! flood fill — and both must give what the pathfinder used to give for free: 4-connected,
//! `can_step`-legal, strictly farther, within range. Swept over every position on a map with a
//! wall and pillars, and asserting BOTH branches answered.

mod pet_support;

use pa_sim::OfficeState;
use pa_sim::constants::PET_FLEE_RANGE_TILES;
use pa_sim::layout::tile_map::can_step;
use pa_sim::types::*;
use pa_sim::wall_edges::{empty_wall_edges, v_index};
use pet_support::*;

const COLS: i32 = 20;
const ROWS: i32 = 14;

/// A wall between columns 10 and 11, a 3×3 block and three pillars.
fn flee_world() -> OfficeState {
    let mut walls = empty_wall_edges(COLS, ROWS);
    for row in 0..ROWS {
        walls.vertical[v_index(COLS, 11, row) as usize] = true;
    }
    let mut l = open_layout(COLS, ROWS);
    l.walls = Some(walls);
    l.tile_blocked = Some(
        (0..COLS * ROWS)
            .map(|i| {
                let (col, row) = (i % COLS, i / COLS);
                let block = (2..=4).contains(&col) && (2..=4).contains(&row);
                let pillar = (col, row) == (6, 5) || (col, row) == (15, 9) || (col, row) == (8, 11);
                block || pillar
            })
            .collect(),
    );
    world_from(l, 7)
}

fn step_ok(os: &OfficeState, fc: i32, fr: i32, tc: i32, tr: i32) -> bool {
    can_step(fc, fr, tc, tr, &os.tile_map, &os.blocked_tiles, os.walls())
}

#[test]
fn every_flee_path_is_legal_movement_from_every_position_on_the_map() {
    let (mut flights, mut dashes, mut detours) = (0, 0, 0);
    for row in 1..ROWS - 1 {
        for col in 1..COLS - 1 {
            for (hc, hr) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let mut os = flee_world();
                place(&mut os, 1, PetKind::Cat, col, row);
                place(&mut os, 2, PetKind::Dog, col + hc, row + hr);
                if !step_ok(&os, col, row, col + hc, row + hr) {
                    continue; // the hunter could not be standing there
                }
                let dog = (col + hc, row + hr);
                let before = chebyshev((col, row), dog);
                decide(&mut os, |p| {
                    if p.kind == PetKind::Cat {
                        PetAction::Flee
                    } else {
                        PetAction::Sit
                    }
                });
                os.update(1.0 / 20.0, 0.0);
                let cat = pet(&os, 1).clone();
                let dog = tile_of(pet(&os, 2));
                if cat.path.is_empty() {
                    continue; // cornered: a legal answer
                }
                flights += 1;
                let away_col = cat.tile_col
                    + if cat.tile_col - dog.0 != 0 {
                        (cat.tile_col - dog.0).signum()
                    } else {
                        1
                    };
                let away_row = cat.tile_row
                    + if cat.tile_row - dog.1 != 0 {
                        (cat.tile_row - dog.1).signum()
                    } else {
                        1
                    };
                let col_axis = (cat.tile_col - dog.0).abs() == before;
                let row_axis = (cat.tile_row - dog.1).abs() == before;
                let dash_could = (col_axis && step_ok(&os, cat.tile_col, cat.tile_row, away_col, cat.tile_row))
                    || (row_axis && step_ok(&os, cat.tile_col, cat.tile_row, cat.tile_col, away_row));
                if dash_could {
                    dashes += 1;
                } else {
                    detours += 1;
                }
                assert!(
                    cat.path.len() as i32 <= PET_FLEE_RANGE_TILES,
                    "flight from {col},{row} exceeds the range"
                );
                let (mut pc, mut pr) = (cat.tile_col, cat.tile_row);
                for s in &cat.path {
                    assert_eq!(
                        (s.col - pc).abs() + (s.row - pr).abs(),
                        1,
                        "step {pc},{pr} -> {},{} not 4-connected",
                        s.col,
                        s.row
                    );
                    assert!(
                        step_ok(&os, pc, pr, s.col, s.row),
                        "step {pc},{pr} -> {},{} crosses a wall",
                        s.col,
                        s.row
                    );
                    (pc, pr) = (s.col, s.row);
                }
                assert!(
                    chebyshev((pc, pr), dog) > before,
                    "the flight from {col},{row} got no farther"
                );
            }
        }
    }
    assert!(flights > 200, "only {flights} flights");
    assert!(dashes > 0, "the dash branch never answered");
    assert!(detours > 0, "the flood-fill branch never answered");
}

#[test]
fn a_pet_with_the_wall_in_its_face_still_gets_away_around_it() {
    let mut os = flee_world();
    place(&mut os, 1, PetKind::Cat, 10, 7);
    place(&mut os, 2, PetKind::Dog, 9, 7);
    let before = chebyshev((10, 7), (9, 7));
    decide(&mut os, |p| {
        if p.kind == PetKind::Cat {
            PetAction::Flee
        } else {
            PetAction::Sit
        }
    });
    os.update(1.0 / 20.0, 0.0);
    let cat = pet(&os, 1);
    let dog = tile_of(pet(&os, 2));
    assert!(!cat.path.is_empty(), "the cat stood still with a whole map to run into");
    let last = cat.path.back().unwrap();
    assert!(chebyshev((last.col, last.row), dog) > before, "it moved, but not away");
    assert!(
        cat.path.iter().all(|t| t.col <= 10),
        "the path crossed the wall: {:?}",
        cat.path
    );
}
