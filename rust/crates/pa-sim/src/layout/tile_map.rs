//! `shared/src/office/layout/tileMap.ts`: walkability and the pathfinder — a BFS for the uniform
//! case and a Dijkstra (with the original's own binary heap, so ties break identically) when some
//! tiles should be routed around. Both honour `max_steps`, counted in STEPS.
//!
//! The searches reuse one thread-local scratch (generation-stamped), so a search allocates only
//! the path it returns; the TypeScript allocated a Set and a Map of string keys per call.

use std::cell::RefCell;

use pa_world::layout::Walls;

pub use pa_race::grid::{GroundMap, TileSet, can_step, is_walkable};

use crate::types::{Path, Tile};

/// `DIRS_4`: the AUTHORITY on the grid being 4-connected — up, down, left, right.
pub const DIRS_4: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

/// Extra cost for entering an avoided tile: any real detour wins, a dead end still resolves.
pub const AVOID_TILE_COST: u32 = 8;

/// `getWalkableTiles`, row-major.
pub fn get_walkable_tiles(tile_map: &GroundMap, blocked: &TileSet) -> Vec<Tile> {
    let mut out = Vec::new();
    for r in 0..tile_map.rows {
        for c in 0..tile_map.cols {
            if is_walkable(c, r, tile_map, blocked) {
                out.push(Tile::new(c, r));
            }
        }
    }
    out
}

/// `nearestWalkableTile`: ring by ring (Chebyshev), so a click on a wall resolves nearby.
pub fn nearest_walkable_tile(col: i32, row: i32, tile_map: &GroundMap, blocked: &TileSet) -> Option<Tile> {
    if is_walkable(col, row, tile_map, blocked) {
        return Some(Tile::new(col, row));
    }
    let max_radius = tile_map.rows.max(tile_map.cols);
    for radius in 1..=max_radius {
        for dr in -radius..=radius {
            for dc in -radius..=radius {
                if dc.abs().max(dr.abs()) != radius {
                    continue;
                }
                if is_walkable(col + dc, row + dr, tile_map, blocked) {
                    return Some(Tile::new(col + dc, row + dr));
                }
            }
        }
    }
    None
}

#[derive(Default)]
struct Scratch {
    stamp: u32,
    seen: Vec<u32>,
    parent: Vec<i32>,
    dist_gen: Vec<u32>,
    dist: Vec<u32>,
    queue: Vec<(i32, i32, u32)>,
    heap: Vec<(u32, i32, i32, u32)>,
}

/// The parent of a node reached straight from the start (the start may lie off the map).
const FROM_START: i32 = -1;

impl Scratch {
    fn begin(&mut self, cells: usize) {
        if self.seen.len() < cells {
            self.seen.resize(cells, 0);
            self.parent.resize(cells, 0);
            self.dist_gen.resize(cells, 0);
            self.dist.resize(cells, 0);
        }
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.seen.iter_mut().for_each(|v| *v = 0);
            self.dist_gen.iter_mut().for_each(|v| *v = 0);
            self.stamp = 1;
        }
        self.queue.clear();
        self.heap.clear();
    }
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::new(Scratch::default());
}

#[inline]
fn idx(cols: i32, c: i32, r: i32) -> i32 {
    r * cols + c
}

fn rebuild(cols: i32, parent: &[i32], end: i32) -> Path {
    let mut out = Path::new();
    let mut k = end;
    while k != FROM_START {
        out.push_front(Tile::new(k % cols, k / cols));
        k = parent[k as usize];
    }
    out
}

/// `bfsPath`.
#[allow(clippy::too_many_arguments)]
fn bfs_path(
    start: Tile,
    end: Tile,
    tile_map: &GroundMap,
    blocked: &TileSet,
    walls: Option<&Walls>,
    max_steps: Option<u32>,
) -> Path {
    let cols = tile_map.cols;
    let cells = (tile_map.cols.max(0) * tile_map.rows.max(0)) as usize;
    SCRATCH.with_borrow_mut(|s| {
        s.begin(cells);
        let stamp = s.stamp;
        let start_in = tile_map.in_bounds(start.col, start.row);
        if start_in {
            let i = idx(cols, start.col, start.row) as usize;
            s.seen[i] = stamp;
        }
        s.queue.push((start.col, start.row, 0));
        let mut head = 0;
        while head < s.queue.len() {
            let (c, r, steps) = s.queue[head];
            head += 1;
            if c == end.col && r == end.row {
                if c == start.col && r == start.row {
                    return Path::new();
                }
                return rebuild(cols, &s.parent, idx(cols, c, r));
            }
            if max_steps.is_some_and(|m| steps >= m) {
                continue;
            }
            let here = if c == start.col && r == start.row {
                FROM_START
            } else {
                idx(cols, c, r)
            };
            for (dc, dr) in DIRS_4 {
                let (nc, nr) = (c + dc, r + dr);
                if !can_step(c, r, nc, nr, tile_map, blocked, walls) {
                    continue; // also refuses anything off the map, so `ni` below is in range
                }
                let ni = idx(cols, nc, nr) as usize;
                if s.seen[ni] == stamp {
                    continue;
                }
                s.seen[ni] = stamp;
                s.parent[ni] = here;
                s.queue.push((nc, nr, steps + 1));
            }
        }
        Path::new()
    })
}

/// `dijkstraPath` — incomplete under a step cap by construction, as documented in the original.
#[allow(clippy::too_many_arguments)]
fn dijkstra_path(
    start: Tile,
    end: Tile,
    tile_map: &GroundMap,
    blocked: &TileSet,
    avoid: &TileSet,
    walls: Option<&Walls>,
    max_steps: Option<u32>,
) -> Path {
    let cols = tile_map.cols;
    let cells = (tile_map.cols.max(0) * tile_map.rows.max(0)) as usize;
    SCRATCH.with_borrow_mut(|s| {
        s.begin(cells);
        let stamp = s.stamp;
        // The start's distance is 0 and, being the minimum, no neighbour can improve on it, so it
        // needs no slot when it lies off the map.
        if tile_map.in_bounds(start.col, start.row) {
            let i = idx(cols, start.col, start.row) as usize;
            s.dist_gen[i] = stamp;
            s.dist[i] = 0;
        }
        let start_visited_slot = tile_map.in_bounds(start.col, start.row);
        let mut start_visited = false;
        heap_push(&mut s.heap, (0, start.col, start.row, 0));
        while let Some((cost, c, r, steps)) = heap_pop(&mut s.heap) {
            let is_start = c == start.col && r == start.row;
            if is_start && !start_visited_slot {
                if start_visited {
                    continue;
                }
                start_visited = true;
            } else {
                let i = idx(cols, c, r) as usize;
                if s.seen[i] == stamp {
                    continue;
                }
                s.seen[i] = stamp;
            }
            if c == end.col && r == end.row {
                if is_start {
                    return Path::new();
                }
                return rebuild(cols, &s.parent, idx(cols, c, r));
            }
            if max_steps.is_some_and(|m| steps >= m) {
                continue;
            }
            let here = if is_start { FROM_START } else { idx(cols, c, r) };
            for (dc, dr) in DIRS_4 {
                let (nc, nr) = (c + dc, r + dr);
                if !can_step(c, r, nc, nr, tile_map, blocked, walls) {
                    continue;
                }
                let ni = idx(cols, nc, nr) as usize;
                if s.seen[ni] == stamp {
                    continue;
                }
                let nd = cost + if avoid.contains(nc, nr) { AVOID_TILE_COST } else { 1 };
                if s.dist_gen[ni] == stamp && s.dist[ni] <= nd {
                    continue;
                }
                s.dist_gen[ni] = stamp;
                s.dist[ni] = nd;
                s.parent[ni] = here;
                heap_push(&mut s.heap, (nd, nc, nr, steps + 1));
            }
        }
        Path::new()
    })
}

/// The original's binary min-heap on cost, push half.
fn heap_push(heap: &mut Vec<(u32, i32, i32, u32)>, item: (u32, i32, i32, u32)) {
    heap.push(item);
    let mut i = heap.len() - 1;
    while i > 0 {
        let p = (i - 1) >> 1;
        if heap[p].0 <= heap[i].0 {
            break;
        }
        heap.swap(p, i);
        i = p;
    }
}

/// …and the pop half.
fn heap_pop(heap: &mut Vec<(u32, i32, i32, u32)>) -> Option<(u32, i32, i32, u32)> {
    if heap.is_empty() {
        return None;
    }
    let top = heap[0];
    let last = heap.pop().expect("non-empty");
    if !heap.is_empty() {
        heap[0] = last;
        let mut i = 0;
        loop {
            let l = 2 * i + 1;
            let r = 2 * i + 2;
            let mut smallest = i;
            if l < heap.len() && heap[l].0 < heap[smallest].0 {
                smallest = l;
            }
            if r < heap.len() && heap[r].0 < heap[smallest].0 {
                smallest = r;
            }
            if smallest == i {
                break;
            }
            heap.swap(i, smallest);
            i = smallest;
        }
    }
    Some(top)
}

/// `findPath`: start excluded, end included; empty when already there or unreachable. Avoided
/// tiles cost more instead of blocking. `max_steps` bounds both branches in STEPS, because a
/// search that cannot reach its target exhausts everything it can reach before saying no.
#[allow(clippy::too_many_arguments)]
pub fn find_path(
    start_col: i32,
    start_row: i32,
    end_col: i32,
    end_row: i32,
    tile_map: &GroundMap,
    blocked: &TileSet,
    avoid: Option<&TileSet>,
    walls: Option<&Walls>,
    max_steps: Option<u32>,
) -> Path {
    if start_col == end_col && start_row == end_row {
        return Path::new();
    }
    if !is_walkable(end_col, end_row, tile_map, blocked) {
        return Path::new();
    }
    // Manhattan distance is a lower bound on 4-connected steps — free, and not the fix for the
    // behind-a-wall case the bound exists for.
    if let Some(m) = max_steps
        && ((end_col - start_col).abs() + (end_row - start_row).abs()) as i64 > m as i64
    {
        return Path::new();
    }
    let (start, end) = (Tile::new(start_col, start_row), Tile::new(end_col, end_row));
    match avoid {
        Some(a) if !a.is_empty() => dijkstra_path(start, end, tile_map, blocked, a, walls, max_steps),
        _ => bfs_path(start, end, tile_map, blocked, walls, max_steps),
    }
}
