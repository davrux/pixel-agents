//! The grid primitives a kart and a pawn both stand on: the ground map, a per-cell set (what was a
//! `Set<string>` of `"col,row"` keys in TypeScript), and the walkability / wall-crossing tests of
//! `shared/src/office/layout/tileMap.ts` and `wallEdges.ts`.
//!
//! They live here rather than in `pa-sim` because `race/kart.ts` asks them too and `pa-sim`
//! depends on this crate, not the other way round. `pa-sim::layout::tile_map` re-exports them.

use pa_world::layout::Walls;

/// `TileType.VOID`: the only special ground value.
pub const VOID: i32 = -1;

/// `GroundMap` (`number[][]`, rows of columns), stored flat and row-major.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroundMap {
    pub cols: i32,
    pub rows: i32,
    pub tiles: Vec<i32>,
}

impl GroundMap {
    pub fn new(cols: i32, rows: i32, tiles: Vec<i32>) -> GroundMap {
        debug_assert_eq!(tiles.len(), (cols.max(0) * rows.max(0)) as usize);
        GroundMap { cols, rows, tiles }
    }

    /// A map of `cols × rows` cells all holding `value`.
    pub fn filled(cols: i32, rows: i32, value: i32) -> GroundMap {
        GroundMap {
            cols,
            rows,
            tiles: vec![value; (cols.max(0) * rows.max(0)) as usize],
        }
    }

    #[inline]
    pub fn in_bounds(&self, col: i32, row: i32) -> bool {
        col >= 0 && row >= 0 && col < self.cols && row < self.rows
    }

    /// `tileMap[row][col]`, or VOID out of bounds.
    #[inline]
    pub fn get(&self, col: i32, row: i32) -> i32 {
        if !self.in_bounds(col, row) {
            return VOID;
        }
        self.tiles[(row * self.cols + col) as usize]
    }

    pub fn set(&mut self, col: i32, row: i32, value: i32) {
        if self.in_bounds(col, row) {
            let i = (row * self.cols + col) as usize;
            self.tiles[i] = value;
        }
    }
}

/// A set of cells — the TypeScript `Set<string>` of `"col,row"` keys, as a bitmap. A key outside
/// the map is dropped on insert; every reader bounds-checks before asking, so nothing could have
/// told the difference.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TileSet {
    cols: i32,
    rows: i32,
    bits: Vec<bool>,
    len: usize,
}

impl TileSet {
    pub fn new(cols: i32, rows: i32) -> TileSet {
        TileSet {
            cols,
            rows,
            bits: vec![false; (cols.max(0) * rows.max(0)) as usize],
            len: 0,
        }
    }

    #[inline]
    fn index(&self, col: i32, row: i32) -> Option<usize> {
        (col >= 0 && row >= 0 && col < self.cols && row < self.rows).then(|| (row * self.cols + col) as usize)
    }

    #[inline]
    pub fn contains(&self, col: i32, row: i32) -> bool {
        self.index(col, row).is_some_and(|i| self.bits[i])
    }

    /// Returns whether the cell was newly added.
    pub fn insert(&mut self, col: i32, row: i32) -> bool {
        match self.index(col, row) {
            Some(i) if !self.bits[i] => {
                self.bits[i] = true;
                self.len += 1;
                true
            }
            _ => false,
        }
    }

    pub fn remove(&mut self, col: i32, row: i32) -> bool {
        match self.index(col, row) {
            Some(i) if self.bits[i] => {
                self.bits[i] = false;
                self.len -= 1;
                true
            }
            _ => false,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.bits.iter_mut().for_each(|b| *b = false);
        self.len = 0;
    }

    pub fn extend_from(&mut self, other: &TileSet) {
        for (i, b) in other.bits.iter().enumerate() {
            if *b {
                let (c, r) = (i as i32 % other.cols, i as i32 / other.cols);
                self.insert(c, r);
            }
        }
    }

    /// Every member in row-major order (the order a TypeScript Set built row by row iterates in).
    pub fn iter(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        let cols = self.cols;
        self.bits
            .iter()
            .enumerate()
            .filter(|(_, b)| **b)
            .map(move |(i, _)| (i as i32 % cols, i as i32 / cols))
    }
}

/// `isWalkable`: in bounds, not VOID, not blocked. Walls are edges and not asked here.
#[inline]
pub fn is_walkable(col: i32, row: i32, tile_map: &GroundMap, blocked: &TileSet) -> bool {
    if !tile_map.in_bounds(col, row) {
        return false;
    }
    if tile_map.get(col, row) == VOID {
        return false;
    }
    !blocked.contains(col, row)
}

/// `crossingBlocked`: is the step between two 4-adjacent cells walled off? A diagonal answers false.
#[inline]
pub fn crossing_blocked(walls: Option<&Walls>, cols: i32, fc: i32, fr: i32, tc: i32, tr: i32) -> bool {
    match walls {
        None => false,
        Some(w) => w.crossing_blocked(cols, fc, fr, tc, tr),
    }
}

/// `canStep`: the destination is walkable and no wall stands on the boundary.
#[inline]
pub fn can_step(
    fc: i32,
    fr: i32,
    tc: i32,
    tr: i32,
    tile_map: &GroundMap,
    blocked: &TileSet,
    walls: Option<&Walls>,
) -> bool {
    if !is_walkable(tc, tr, tile_map, blocked) {
        return false;
    }
    !crossing_blocked(walls, tile_map.cols, fc, fr, tc, tr)
}
