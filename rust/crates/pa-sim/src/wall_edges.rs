//! `shared/src/office/wallEdges.ts`: walls as EDGES between cells. `crossing_blocked` is what a
//! wall physically is (in `pa_race::grid`, which the kart model shares); the rest is indexing.

use pa_world::layout::Walls;

use pa_race::grid::TileSet;
pub use pa_race::grid::crossing_blocked;

/// `vIndex`: the vertical edge between cells (c-1, r) and (c, r).
pub fn v_index(cols: i32, c: i32, r: i32) -> i32 {
    r * (cols + 1) + c
}

/// `hIndex`: the horizontal edge between cells (c, r-1) and (c, r).
pub fn h_index(cols: i32, c: i32, r: i32) -> i32 {
    r * cols + c
}

/// `latticeIndex`.
pub fn lattice_index(cols: i32, c: i32, r: i32) -> i32 {
    r * (cols + 1) + c
}

/// `emptyWallEdges`.
pub fn empty_wall_edges(cols: i32, rows: i32) -> Walls {
    Walls {
        vertical: vec![false; ((cols + 1) * rows).max(0) as usize],
        horizontal: vec![false; (cols * (rows + 1)).max(0) as usize],
        ..Walls::default()
    }
}

/// `latticeMask`: N=1, E=2, S=4, W=8 of the edges meeting at lattice point (c, r).
pub fn lattice_mask(walls: &Walls, cols: i32, rows: i32, c: i32, r: i32) -> i32 {
    walls.lattice_mask(cols, rows, c, r)
}

/// `wallOnNorthEdge`: how wall-mounted furniture anchors.
pub fn wall_on_north_edge(walls: Option<&Walls>, cols: i32, col: i32, row: i32) -> bool {
    let Some(w) = walls else { return false };
    let i = h_index(cols, col, row);
    i >= 0 && w.horizontal.get(i as usize).copied().unwrap_or(false)
}

/// `faceBlockedTiles`: every cell carrying a wall-face piece is solid wall — derived rather than
/// painted, because forgetting the Collision brush gave a wall you could walk into from behind.
pub fn face_blocked_tiles(walls: Option<&Walls>, cols: i32, rows: i32) -> TileSet {
    let mut keys = TileSet::new(cols, rows);
    let Some(piece) = walls.and_then(|w| w.faces.as_ref()).map(|f| &f.piece) else {
        return keys;
    };
    if cols <= 0 {
        return keys;
    }
    for (i, p) in piece.iter().enumerate() {
        if p.is_some() {
            keys.insert(i as i32 % cols, i as i32 / cols);
        }
    }
    keys
}
