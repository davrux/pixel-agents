//! The map side of `shared/` (the former `pa-layout`, amendment A3): `OfficeLayout` v3 and its
//! acceptance gate, sheet grids, ground cells, the orientation algebra, decal and wall instances,
//! the furniture catalog, `entryFor`, the placement resolvers, the on-state overlay, furniture
//! instance stacking, `animationFrameAt` and the client's tile queries.
//! TS: `shared/src/office/{types,tileOrientation,wallEdges,wallTiles,tiledSheetLayout,
//! furnitureCatalog,floorTiles}.ts`, `office/layout/layoutSerializer.ts`.
//!
//! Everything is pure and I/O-free. The client holds NO pixels: a layout names art, and art is
//! fetched elsewhere (pa-assets).

mod catalog;
mod furniture;
mod grids;
mod instances;
mod orient;
mod queries;
mod resolvers_impl;

pub use catalog::{
    AnimFrame, Catalog, CatalogEntry, CatalogError, SpriteRef, entry_for, entry_for_parts,
};
pub use furniture::{
    FurnitureBuild, FurnitureInstance, animation_frame_at, animation_next_change_ms,
    furniture_instances, overlay_on_state, rebuild_furniture,
};
pub use grids::{
    ERROR_TILE_RGB, FLAT_FILL_RGB, FLOOR_TILE_SPACING, GroundDraw, SetsEntry, SheetCellRef,
    SheetGrid, SheetGrids, TILED_SHEET_COLUMNS, WALL_BITMASK_COUNT, WALL_TILE_H, WALL_TILE_SPACING,
    ground_cell_ref, ground_cell_ref_for, ground_draw, layout_to_tile_map, sets_json_entries,
};
pub use instances::{
    SheetInstance, decal_instances, lattice_mask, wall_edge_instances, wall_face_instances,
    wall_instances,
};
pub use orient::{
    Orientation, cell_orientation, mirror_facing, orientation_of, quarter_turns_of, turn_facing,
    turned_extent,
};
pub use queries::tile_queries;
pub use resolvers_impl::resolve_on_state;

/// Resolvers with per-placement overrides (`resolveCanSitOn`, ... `isClickAction`).
pub mod resolvers {
    pub use super::resolvers_impl::*;
}

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::consts::LAYOUT_VERSION;

/// `TileType.VOID`: a ground cell that is neither drawn nor walkable.
pub const VOID: i32 = -1;
/// `DEFAULT_COLS`.
pub const DEFAULT_COLS: u32 = 20;
/// `DEFAULT_ROWS`.
pub const DEFAULT_ROWS: u32 = 11;
/// `DECAL_DEPTH`: flat decals sit just above the floor.
pub const DECAL_DEPTH: f64 = -99998.5;
/// `WALK_OVER_DEPTH`: a walk-over piece does not take part in stacking.
pub const WALK_OVER_DEPTH: f64 = -99998.0;

/// Tolerant bool array: anything that is not `true` reads as `false` (a `null` entry is falsy in
/// the TS tests that read these).
fn lenient_bools<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<bool>, D::Error> {
    let v: Vec<Value> = Vec::deserialize(d)?;
    Ok(v.into_iter().map(|x| x == Value::Bool(true)).collect())
}

fn lenient_opt_bools<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<bool>>, D::Error> {
    let v: Option<Vec<Value>> = Option::deserialize(d)?;
    Ok(v.map(|v| v.into_iter().map(|x| x == Value::Bool(true)).collect()))
}

/// An `Action` (`types.ts:472-492`), discriminated by `kind`. An unknown `kind` from a newer map
/// is tolerated: it is simply an action the client does not know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    /// `meetingRoom`, `meetingManager`, `iframe`, `appliance`, `arcade`, `timeClock`, `petScores`,
    /// `portal`, `toggle`, `spawnPoint`, `raceFinish`, `raceRecords`, `talkingObject`,
    /// `raceGate`, `raceStart`, `tvScreen`, or a kind from a newer server.
    pub kind: String,
    /// The payload fields (`video`, `meetingRoomName`, `url`, `pose`, `gate`, `slot`, `dir`,
    /// `screen`).
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Action {
    /// `meetingRoomName` of a `meetingRoom` action.
    pub fn meeting_room_name(&self) -> Option<&str> {
        self.rest.get("meetingRoomName").and_then(Value::as_str)
    }

    /// `pose` (an `ApplianceKind`) of an `appliance` action.
    pub fn appliance_pose(&self) -> Option<crate::enums::ApplianceKind> {
        self.rest
            .get("pose")
            .and_then(Value::as_str)
            .and_then(crate::enums::ApplianceKind::parse)
    }
}

/// One placed furniture piece (`PlacedFurniture`). Every behaviour field is an OVERRIDE
/// (`None` = the catalog's default applies); unknown fields of a newer server are ignored.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlacedFurniture {
    /// Placement uid.
    pub uid: String,
    /// Catalog id.
    pub id: String,
    /// Top-left column.
    pub col: i32,
    /// Top-left row.
    pub row: i32,
    /// Free-text name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Seat override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_sit_on: Option<bool>,
    /// Literal sit facing (a `Direction` number), NOT turned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sit_facing: Option<f64>,
    /// Pet perch override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_can_sit_on: Option<bool>,
    /// Walk-over override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_walk_over: Option<bool>,
    /// Air rows at the top.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_tiles: Option<f64>,
    /// ON-variant art id override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_state: Option<String>,
    /// Resize: drawn width in px.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Resize: drawn height in px.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Opacity 0..1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Stacking order among overlapping pieces.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z_offset: Option<f64>,
    /// Action override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// Mirror horizontally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flipped_horizontally: Option<bool>,
    /// Mirror vertically.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flipped_vertically: Option<bool>,
    /// Tiled object rotation in degrees, clockwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
}

/// One decal cell (`PlacedDecal`): a catalog id painted on a cell.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlacedDecal {
    /// Catalog id.
    pub id: String,
    /// Column.
    pub col: i32,
    /// Row.
    pub row: i32,
    /// Sorts against pawns (`true`) rather than lying under them, from the layer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occludes: Option<bool>,
    /// Mirror horizontally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flipped_horizontally: Option<bool>,
    /// Mirror vertically.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flipped_vertically: Option<bool>,
    /// Diagonal flip (square art only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flipped_diagonally: Option<bool>,
}

/// One map text label (`PlacedText`): `x`,`y` is the bottom-centre anchor in px.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlacedText {
    /// Uid.
    pub uid: String,
    /// X px.
    pub x: f64,
    /// Y px.
    pub y: f64,
    /// Text (a map-author string: rasterised through pa-text).
    pub text: String,
    /// Font size px (default 8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// One of four family names (default the pixel font).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    /// Degrees 0-359.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// `#rrggbb`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// One placed image (`PlacedImage`, v3: `src` is a path under `assets/tiled`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlacedImage {
    /// Uid.
    pub uid: String,
    /// Top-left X px.
    pub x: f64,
    /// Top-left Y px.
    pub y: f64,
    /// Width px.
    pub width: f64,
    /// Height px.
    pub height: f64,
    /// Image id.
    pub image_id: String,
    /// Path under `/assets/tiled/`; a placement with none is skipped by the renderer.
    pub src: String,
    /// Mirror horizontally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flipped_horizontally: Option<bool>,
    /// Mirror vertically.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flipped_vertically: Option<bool>,
    /// Degrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Opacity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
}

/// `walls.faces`: a piece per cell, `null` for none.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WallFaces {
    /// Piece (row of the wall sheet) per cell, `cols*rows` long.
    pub piece: Vec<Option<i32>>,
    /// Index into `wallSets` per cell, missing = 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set: Option<Vec<Option<u32>>>,
    /// Swatch per cell, `null` = natural.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec<Option<u32>>>,
}

/// `WallEdges`: edges between cells. `vertical` has `(cols+1)*rows` entries, `horizontal`
/// `cols*(rows+1)`; the lattice arrays have `(cols+1)*(rows+1)`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WallEdges {
    /// Column-boundary edges.
    #[serde(deserialize_with = "lenient_bools")]
    pub vertical: Vec<bool>,
    /// Row-boundary edges.
    #[serde(deserialize_with = "lenient_bools")]
    pub horizontal: Vec<bool>,
    /// Index into `wallSets` per lattice point, missing = 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lattice_set: Option<Vec<Option<u32>>>,
    /// Swatch per lattice point, `null` = natural.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lattice_color: Option<Vec<Option<u32>>>,
    /// Painted piece per lattice point (when ANY is set, only painted points draw).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lattice_piece: Option<Vec<Option<i32>>>,
    /// Wall faces.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<WallFaces>,
}

/// `OfficeLayout`, version 3 only. Optional arrays are absent when a map uses none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeLayout {
    /// Always 3 once accepted.
    pub version: u32,
    /// Columns.
    pub cols: u32,
    /// Rows.
    pub rows: u32,
    /// Laps, when the map is a race track (server concern).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laps: Option<u32>,
    /// Per cell, row-major: local tile id inside `floor_sets[tile_floor_set[i] ?? 0]`, or [`VOID`].
    pub tiles: Vec<i32>,
    /// Sparse surfaces by kind (physics only, ignored by the client).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surfaces: Option<std::collections::BTreeMap<String, Vec<u32>>>,
    /// Furniture placements.
    #[serde(default)]
    pub furniture: Vec<PlacedFurniture>,
    /// Per cell: index into `floor_sets`; a missing entry means 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_floor_set: Option<Vec<Option<u32>>>,
    /// Per cell orientation mask (bit 1 = H, 2 = V, 4 = D), omitted unless something is turned;
    /// masked with `& 7` through `ToInt32` before use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_flip: Option<Vec<Option<f64>>>,
    /// Ground tileset names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_sets: Option<Vec<String>>,
    /// Wall tileset names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_sets: Option<Vec<String>>,
    /// Wall edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walls: Option<WallEdges>,
    /// Per cell: blocked by the collision layer (server concern, not drawn).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_opt_bools"
    )]
    pub tile_blocked: Option<Vec<bool>>,
    /// Per cell action or null; the client reads it for the meeting-room name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_actions: Option<Vec<Option<Action>>>,
    /// Painted map art, in paint order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decals: Option<Vec<PlacedDecal>>,
    /// Free text labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texts: Option<Vec<PlacedText>>,
    /// Background pictures (files under `assets/tiled`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<PlacedImage>>,
}

impl OfficeLayout {
    /// Number of cells, `cols * rows`.
    pub fn cell_count(&self) -> usize {
        self.cols as usize * self.rows as usize
    }

    /// Cell index of `(col, row)`, `None` outside the map.
    pub fn cell_index(&self, col: i32, row: i32) -> Option<usize> {
        tile_queries::index(self, col, row)
    }

    /// The tileset name of cell `i`: `floorSets[tileFloorSet[i] ?? 0]`.
    pub fn floor_set_of(&self, i: usize) -> Option<&str> {
        let k = self
            .tile_floor_set
            .as_ref()
            .and_then(|v| v.get(i).copied().flatten())
            .unwrap_or(0);
        self.floor_sets
            .as_ref()?
            .get(k as usize)
            .map(String::as_str)
    }
}

/// The version-3-or-ignore gate (WIRE-20, `net/bridge.ts:121-135`): only `version === 3` is
/// accepted. Any other version, a missing layout, or a layout that does not have the documented
/// shape is `None`, and the caller keeps the layout it had and does NOT resolve the loading
/// phase's "map" wait (state machine 4.2). The server migrates older formats before sending.
pub fn accept_layout(v: &Value) -> Option<OfficeLayout> {
    if v.get("version").and_then(Value::as_f64) != Some(f64::from(LAYOUT_VERSION)) {
        return None;
    }
    let layout: OfficeLayout = serde_json::from_value(v.clone()).ok()?;
    // A cell array shorter than the grid is repaired by the readers (a missing tile is an error
    // tile); a grid that cannot be addressed at all is not a map.
    (layout.cols > 0 && layout.rows > 0 && layout.cols <= 4096 && layout.rows <= 4096)
        .then_some(layout)
}

/// `createDefaultLayout()`: the 20x11 layout `new OfficeState()` builds before any message
/// arrives: version 3, 220 zero tiles (cell 0, not VOID, no set), border walls only, no
/// furniture. It is drawn in exactly one case: when the loading phase hits its deadline with no
/// version-3 layout (a flat grey field).
pub fn default_layout() -> OfficeLayout {
    empty_zone_map(DEFAULT_COLS, DEFAULT_ROWS)
}

/// `emptyZoneMap(cols, rows)`: the default layout at a chosen size.
pub fn empty_zone_map(cols: u32, rows: u32) -> OfficeLayout {
    let (c, r) = (cols as usize, rows as usize);
    let mut vertical = vec![false; (c + 1) * r];
    let mut horizontal = vec![false; c * (r + 1)];
    for row in 0..r {
        vertical[row * (c + 1)] = true;
        vertical[row * (c + 1) + c] = true;
    }
    for col in 0..c {
        horizontal[col] = true;
        horizontal[r * c + col] = true;
    }
    OfficeLayout {
        version: LAYOUT_VERSION,
        cols,
        rows,
        laps: None,
        tiles: vec![0; c * r],
        surfaces: None,
        furniture: Vec::new(),
        tile_floor_set: None,
        tile_flip: None,
        floor_sets: None,
        wall_sets: None,
        walls: Some(WallEdges {
            vertical,
            horizontal,
            ..WallEdges::default()
        }),
        tile_blocked: None,
        tile_actions: None,
        decals: None,
        texts: None,
        images: None,
    }
}

/// Edge-array index helpers (`wallEdges.ts:16-30`).
pub mod wall_index {
    /// Column-boundary edge `c` in `0..=cols`, row `r` in `0..rows`.
    pub fn v_index(cols: usize, c: usize, r: usize) -> usize {
        r * (cols + 1) + c
    }
    /// Row-boundary edge, column `c` in `0..cols`, `r` in `0..=rows`.
    pub fn h_index(cols: usize, c: usize, r: usize) -> usize {
        r * cols + c
    }
    /// Lattice point.
    pub fn lattice_index(cols: usize, c: usize, r: usize) -> usize {
        r * (cols + 1) + c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_20_only_version_3_is_accepted() {
        for v in [
            json!(1),
            json!(2),
            json!(4),
            json!(3.5),
            Value::Null,
            json!("3"),
        ] {
            let l = json!({"version": v, "cols": 1, "rows": 1, "tiles": [0], "furniture": []});
            assert!(accept_layout(&l).is_none(), "version {v}");
        }
        let l = json!({"version": 3, "cols": 1, "rows": 1, "tiles": [0], "furniture": []});
        assert!(accept_layout(&l).is_some());
        assert!(accept_layout(&Value::Null).is_none());
        assert!(accept_layout(&json!({"cols": 1})).is_none());
        // Version 3 but unreadable: also refused, never a panic.
        assert!(
            accept_layout(&json!({"version": 3, "cols": "x", "rows": 1, "tiles": []})).is_none()
        );
    }

    #[test]
    fn default_layout_has_border_walls_only() {
        let l = default_layout();
        assert_eq!((l.cols, l.rows, l.tiles.len()), (20, 11, 220));
        let w = l.walls.unwrap();
        assert_eq!((w.vertical.len(), w.horizontal.len()), (231, 240));
        assert_eq!(w.vertical.iter().filter(|b| **b).count(), 22);
        assert_eq!(w.horizontal.iter().filter(|b| **b).count(), 40);
    }

    #[test]
    fn unknown_action_kinds_survive() {
        let a: Action = serde_json::from_value(json!({"kind":"hologram","x":1})).unwrap();
        assert_eq!(a.kind, "hologram");
        assert_eq!(a.rest.get("x"), Some(&json!(1)));
    }
}
