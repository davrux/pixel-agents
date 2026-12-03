//! pathBounds.int.test.ts: `max_steps` bounds both branches of `find_path`, in STEPS, inclusively,
//! and never changes an answer that fits inside it.

use std::collections::HashMap;

use pa_sim::layout::tile_map::{GroundMap, TileSet, can_step, find_path};
use pa_sim::types::{Path, VOID};
use pa_sim::wall_edges::{empty_wall_edges, v_index};
use pa_world::layout::Walls;

const COLS: i32 = 24;
const ROWS: i32 = 16;

fn open_floor() -> GroundMap {
    GroundMap::filled(COLS, ROWS, 1)
}

fn corridor(gaps: &[i32]) -> GroundMap {
    let mut m = open_floor();
    for col in 0..COLS {
        if !gaps.contains(&col) {
            m.set(col, 5, VOID);
        }
    }
    m
}

fn none() -> TileSet {
    TileSet::new(COLS, ROWS)
}

fn avoid(cells: &[(i32, i32)]) -> TileSet {
    let mut s = none();
    for (c, r) in cells {
        s.insert(*c, *r);
    }
    s
}

fn steps(p: &Path) -> Vec<(i32, i32)> {
    p.iter().map(|t| (t.col, t.row)).collect()
}

fn assert_legal(path: &Path, from: (i32, i32), to: (i32, i32), map: &GroundMap, walls: Option<&Walls>) {
    let blocks = none();
    let mut cur = from;
    for s in path {
        assert_eq!(
            (s.col - cur.0).abs() + (s.row - cur.1).abs(),
            1,
            "not 4-connected at {s:?}"
        );
        assert!(
            can_step(cur.0, cur.1, s.col, s.row, map, &blocks, walls),
            "illegal step onto {s:?}"
        );
        cur = (s.col, s.row);
    }
    assert_eq!(cur, to, "the path does not end at the target");
}

fn depths(map: &GroundMap, from: (i32, i32), walls: Option<&Walls>) -> HashMap<(i32, i32), usize> {
    let blocks = none();
    let mut out = HashMap::from([(from, 0)]);
    let mut queue = vec![from];
    let mut head = 0;
    while head < queue.len() {
        let cur = queue[head];
        head += 1;
        let d = out[&cur];
        for (dc, dr) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
            let next = (cur.0 + dc, cur.1 + dr);
            if out.contains_key(&next) || !can_step(cur.0, cur.1, next.0, next.1, map, &blocks, walls) {
                continue;
            }
            out.insert(next, d + 1);
            queue.push(next);
        }
    }
    out
}

/// The bound is inclusive, and one step tighter refuses.
#[test]
fn the_bound_is_inclusive_and_one_step_tighter_refuses() {
    let map = open_floor();
    let b = none();
    let unbounded = find_path(2, 2, 8, 8, &map, &b, None, None, None);
    assert_eq!(unbounded.len(), 12);
    let exact = find_path(2, 2, 8, 8, &map, &b, None, None, Some(12));
    assert_eq!(exact, unbounded);
    assert_legal(&exact, (2, 2), (8, 8), &map, None);
    assert!(find_path(2, 2, 8, 8, &map, &b, None, None, Some(11)).is_empty());
    assert!(find_path(2, 2, 8, 8, &map, &b, None, None, Some(5)).is_empty());
}

/// The avoid-cost branch bounds steps, not cost.
#[test]
fn the_avoid_cost_branch_bounds_steps_not_cost() {
    let map = corridor(&[4]);
    let b = none();
    let av = avoid(&[(4, 5)]);
    let unbounded = find_path(2, 2, 2, 9, &map, &b, Some(&av), None, None);
    assert_eq!(unbounded.len(), 11);
    assert!(
        steps(&unbounded).contains(&(4, 5)),
        "the gap is meant to be unavoidable"
    );
    let bounded = find_path(2, 2, 2, 9, &map, &b, Some(&av), None, Some(11));
    assert_eq!(
        bounded.len(),
        11,
        "a step bound of 11 must accept an 11-step path whatever it cost"
    );
    assert_legal(&bounded, (2, 2), (2, 9), &map, None);
    assert!(find_path(2, 2, 2, 9, &map, &b, Some(&av), None, Some(10)).is_empty());
}

/// A bounded avoid-cost search still routes around what it is told to avoid.
#[test]
fn a_bounded_avoid_cost_search_still_routes_around_what_it_is_told_to_avoid() {
    let map = corridor(&[4, 6]);
    let b = none();
    let av = avoid(&[(4, 5)]);
    let bfs = find_path(2, 2, 2, 9, &map, &b, None, None, Some(20));
    assert_eq!(bfs.len(), 11);
    assert!(steps(&bfs).contains(&(4, 5)));
    let dij = find_path(2, 2, 2, 9, &map, &b, Some(&av), None, Some(20));
    assert_eq!(dij.len(), 15, "the detour through the far gap is 15 steps");
    assert!(
        !steps(&dij).contains(&(4, 5)),
        "the avoided tile was walked over anyway"
    );
    assert!(steps(&dij).contains(&(6, 5)));
    assert_legal(&dij, (2, 2), (2, 9), &map, None);
}

/// A bound never changes an answer that fits inside it.
#[test]
fn a_bound_never_changes_an_answer_that_fits_inside_it() {
    let mut walls = empty_wall_edges(COLS, ROWS);
    for row in 0..ROWS - 2 {
        walls.vertical[v_index(COLS, 11, row) as usize] = true;
    }
    let mut map = open_floor();
    for (c, r) in [(6, 5), (15, 9), (8, 11)] {
        map.set(c, r, VOID);
    }
    let b = none();
    const BOUND: u32 = 15;
    let (mut fitted, mut refused) = (0, 0);
    for from in [(2, 2), (9, 7), (13, 3), (5, 13)] {
        let reference = depths(&map, from, Some(&walls));
        for row in 0..ROWS {
            for col in 0..COLS {
                if map.get(col, row) == VOID || (col, row) == from {
                    continue;
                }
                let unbounded = find_path(from.0, from.1, col, row, &map, &b, None, Some(&walls), None);
                let bounded = find_path(from.0, from.1, col, row, &map, &b, None, Some(&walls), Some(BOUND));
                let d = reference.get(&(col, row)).copied();
                assert_eq!(
                    unbounded.len(),
                    d.unwrap_or(0),
                    "{from:?} → {col},{row}: not the shortest route"
                );
                if d.is_some_and(|d| d <= BOUND as usize) {
                    assert_eq!(bounded, unbounded, "{from:?} → {col},{row} fits and changed");
                    assert_legal(&bounded, from, (col, row), &map, Some(&walls));
                    fitted += 1;
                } else {
                    assert!(
                        bounded.is_empty(),
                        "{from:?} → {col},{row} is beyond the bound and answered anyway"
                    );
                    refused += 1;
                }
                assert!(bounded.len() <= BOUND as usize);
            }
        }
    }
    assert!(fitted > 100 && refused > 100, "fitted {fitted}, refused {refused}");
}
