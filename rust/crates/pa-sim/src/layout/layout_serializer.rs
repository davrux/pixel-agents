//! The engine half of `shared/src/office/layout/layoutSerializer.ts`: the ground map, the cells
//! furniture blocks, reach-through cells, painted blocks, and the sit points. (Draw lists are the
//! client's — `pa_world::draw`.)

use indexmap::IndexMap;
use pa_world::layout::{Layout, PlacedFurniture, Walls};

use super::furniture_catalog::{
    FurnitureCatalog, entry_for, resolve_background_tiles, resolve_can_sit_on, resolve_can_walk_over,
    resolve_sit_facing,
};
use crate::constants::{DEFAULT_COLS, DEFAULT_ROWS};
use crate::types::{InteractionPoint, Posture};
use crate::wall_edges::{empty_wall_edges, h_index, v_index};
use pa_race::grid::{GroundMap, TileSet};

/// `layoutToTileMap`. A short `tiles` array reads as VOID past its end (`undefined` in TS is
/// not VOID, but nothing can stand on it either way).
pub fn layout_to_tile_map(layout: &Layout) -> GroundMap {
    let n = (layout.cols.max(0) * layout.rows.max(0)) as usize;
    let mut tiles = Vec::with_capacity(n);
    for i in 0..n {
        tiles.push(layout.tiles.get(i).copied().unwrap_or(crate::types::VOID));
    }
    GroundMap::new(layout.cols, layout.rows, tiles)
}

/// `getBlockedTiles`: footprints minus background rows; walk-over items block nothing.
pub fn get_blocked_tiles(
    furniture: &[PlacedFurniture],
    cat: &FurnitureCatalog,
    cols: i32,
    rows: i32,
    exclude: Option<&TileSet>,
) -> TileSet {
    let mut tiles = TileSet::new(cols, rows);
    for item in furniture {
        let Some(entry) = entry_for(cat, item) else { continue };
        if resolve_can_walk_over(item, Some(&entry)) {
            continue;
        }
        let bg = resolve_background_tiles(item, Some(&entry));
        for dr in 0..entry.footprint_h {
            if dr < bg {
                continue;
            }
            for dc in 0..entry.footprint_w {
                let (c, r) = (item.col + dc, item.row + dr);
                if exclude.is_some_and(|e| e.contains(c, r)) {
                    continue;
                }
                tiles.insert(c, r);
            }
        }
    }
    tiles
}

/// `getReachThroughTiles`: cells of `approachThrough` items, which the approach search steps past.
pub fn get_reach_through_tiles(furniture: &[PlacedFurniture], cat: &FurnitureCatalog, cols: i32, rows: i32) -> TileSet {
    let mut tiles = TileSet::new(cols, rows);
    for item in furniture {
        if item.approach_through != Some(true) {
            continue;
        }
        let Some(entry) = entry_for(cat, item) else { continue };
        for dr in 0..entry.footprint_h {
            for dc in 0..entry.footprint_w {
                tiles.insert(item.col + dc, item.row + dr);
            }
        }
    }
    tiles
}

/// `getBlockedFloorTiles`: `layout.tileBlocked`.
pub fn get_blocked_floor_tiles(layout: &Layout) -> TileSet {
    let mut tiles = TileSet::new(layout.cols, layout.rows);
    if layout.cols <= 0 {
        return tiles;
    }
    for (i, b) in layout.tile_blocked().iter().enumerate() {
        if *b {
            tiles.insert(i as i32 % layout.cols, i as i32 / layout.cols);
        }
    }
    tiles
}

/// `layoutToSitPoints`: every sittable item's non-background cells, `uid`, `uid:1`, `uid:2`…
pub fn layout_to_sit_points(
    furniture: &[PlacedFurniture],
    cat: &FurnitureCatalog,
) -> IndexMap<String, InteractionPoint> {
    let mut points = IndexMap::new();
    for item in furniture {
        let Some(entry) = entry_for(cat, item) else { continue };
        if !resolve_can_sit_on(item, Some(&entry)) {
            continue;
        }
        let facing_dir = resolve_sit_facing(item, Some(&entry));
        let mut seat_count = 0;
        let bg = resolve_background_tiles(item, Some(&entry));
        for dr in bg..entry.footprint_h {
            for dc in 0..entry.footprint_w {
                let uid = if seat_count == 0 {
                    item.uid.clone()
                } else {
                    format!("{}:{seat_count}", item.uid)
                };
                points.insert(
                    uid.clone(),
                    InteractionPoint {
                        uid,
                        col: item.col + dc,
                        row: item.row + dr,
                        facing_dir,
                        posture: Posture::Sit,
                        occupant_id: None,
                        appliance: None,
                    },
                );
                seat_count += 1;
            }
        }
    }
    points
}

/// `getPointTiles`.
pub fn get_point_tiles(points: &IndexMap<String, InteractionPoint>, cols: i32, rows: i32) -> TileSet {
    let mut tiles = TileSet::new(cols, rows);
    for p in points.values() {
        tiles.insert(p.col, p.row);
    }
    tiles
}

/// `borderWalls`: the four outer boundaries as wall edges.
fn border_walls(cols: i32, rows: i32) -> Walls {
    let mut w = empty_wall_edges(cols, rows);
    for r in 0..rows {
        w.vertical[v_index(cols, 0, r) as usize] = true;
        w.vertical[v_index(cols, cols, r) as usize] = true;
    }
    for c in 0..cols {
        w.horizontal[h_index(cols, c, 0) as usize] = true;
        w.horizontal[h_index(cols, c, rows) as usize] = true;
    }
    w
}

/// `createDefaultLayout`: a minimal fallback field.
pub fn create_default_layout() -> Layout {
    empty_zone_map(DEFAULT_COLS, DEFAULT_ROWS)
}

/// `emptyZoneMap`: a wall-bordered empty field — a fallback, not content.
pub fn empty_zone_map(cols: i32, rows: i32) -> Layout {
    Layout {
        version: 3,
        cols,
        rows,
        tiles: vec![0; (cols * rows).max(0) as usize],
        walls: Some(border_walls(cols, rows)),
        ..Layout::default()
    }
}
