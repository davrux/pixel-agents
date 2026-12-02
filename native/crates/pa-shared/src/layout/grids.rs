//! The sheet-grid registry and ground-cell resolution (SHAREDLOGIC-11, -12).
//! TS: `office/tiledSheetLayout.ts`, `client/src/net/tiledSheets.ts`, `office/floorTiles.ts`,
//! `layoutToTileMap`, `render/sprites.ts` (`sheetFrame`).

use std::collections::BTreeMap;

use serde_json::Value;

use super::OfficeLayout;
use crate::js;

/// `FLOOR_TILE_SPACING`.
pub const FLOOR_TILE_SPACING: u32 = 2;
/// `WALL_TILE_SPACING`.
pub const WALL_TILE_SPACING: u32 = 6;
/// `WALL_TILE_H`.
pub const WALL_TILE_H: u32 = 32;
/// `WALL_BITMASK_COUNT`.
pub const WALL_BITMASK_COUNT: u32 = 16;
/// `TILED_SHEET_COLUMNS` (64-colour palette plus natural).
pub const TILED_SHEET_COLUMNS: u32 = 65;
/// `CANVAS_ERROR_TILE_COLOR` as RGB: `#FF00FF`, the error tile of a ground cell whose sheet or
/// frame is missing.
pub const ERROR_TILE_RGB: [u8; 3] = [0xFF, 0x00, 0xFF];
/// The flat fill drawn while NO sheet is registered at all: `#808080`.
pub const FLAT_FILL_RGB: [u8; 3] = [0x80, 0x80, 0x80];

/// A cell of a sheet: `(sheet, row, col)`; nothing graphical (`SheetCellRef`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SheetCellRef {
    /// Sheet (tileset) name.
    pub sheet: String,
    /// Row in the sheet.
    pub row: u32,
    /// Column in the sheet.
    pub col: u32,
}

/// Grid of one tileset. `columns`, `rows`, `tile_w`, `tile_h` are what the TS registry keeps;
/// `spacing` and `margin` come from `sets.json` and are needed only for the pixel frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SheetGrid {
    /// Columns in the sheet.
    pub columns: u32,
    /// Rows in the sheet.
    pub rows: u32,
    /// Tile width px.
    pub tile_w: u32,
    /// Tile height px.
    pub tile_h: u32,
    /// Gap between tiles px (authoritative from `sets.json`).
    pub spacing: u32,
    /// Outer margin px (non-zero, 1, for the race sheets).
    pub margin: u32,
}

impl SheetGrid {
    /// `rows = Math.round((bitmap.height - 2*m + spacing) / (tileH + spacing))`: rounded, never
    /// floored, so a sheet whose height is not an exact multiple still gets a count.
    pub fn rows_for_height(bitmap_height: u32, margin: u32, spacing: u32, tile_h: u32) -> u32 {
        let v = (f64::from(bitmap_height) - 2.0 * f64::from(margin) + f64::from(spacing))
            / f64::from(tile_h + spacing).max(1.0);
        js::math_round(v).max(0.0) as u32
    }

    /// The pixel rect `(x, y, w, h)` of a cell in a sheet image of `sheet_w` x `sheet_h`, or
    /// `None` when the rect does not fit (the renderer then draws the error tile).
    pub fn frame(
        &self,
        row: u32,
        col: u32,
        sheet_w: u32,
        sheet_h: u32,
    ) -> Option<(u32, u32, u32, u32)> {
        let x = self.margin + col * (self.tile_w + self.spacing);
        let y = self.margin + row * (self.tile_h + self.spacing);
        (x + self.tile_w <= sheet_w && y + self.tile_h <= sheet_h).then_some((
            x,
            y,
            self.tile_w,
            self.tile_h,
        ))
    }
}

/// One `sheets[]` entry of `sets.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetsEntry {
    /// Tileset name.
    pub name: String,
    /// Columns.
    pub columns: u32,
    /// Spacing px.
    pub spacing: u32,
    /// Margin px (default 0).
    pub margin: u32,
    /// Image path relative to `/assets/tiled/`; default `png/baked/{name}.png`.
    pub img: String,
    /// Tile width, default 16.
    pub tile_w: u32,
    /// Tile height, default 16.
    pub tile_h: u32,
}

impl SetsEntry {
    /// The registered grid once the image height is known.
    pub fn grid(&self, bitmap_height: u32) -> SheetGrid {
        SheetGrid {
            columns: self.columns,
            rows: SheetGrid::rows_for_height(bitmap_height, self.margin, self.spacing, self.tile_h),
            tile_w: self.tile_w,
            tile_h: self.tile_h,
            spacing: self.spacing,
            margin: self.margin,
        }
    }
}

/// Parses `sets.json` (`{sheets?: [...], atlas?: string}`): `img = f.img || "png/baked/{name}.png"`,
/// `tileW = f.tileWidth || 16`, `tileH = f.tileHeight || 16`, `margin = f.margin ?? 0`. Entries
/// without a name are skipped; a missing `sheets` is empty.
pub fn sets_json_entries(v: &Value) -> Vec<SetsEntry> {
    let num = |f: &Value, k: &str| {
        f.get(k)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n >= 0.0)
    };
    v.get("sheets")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    let name = f.get("name")?.as_str()?.to_owned();
                    let img = f
                        .get("img")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| format!("png/baked/{name}.png"), str::to_owned);
                    Some(SetsEntry {
                        columns: num(f, "columns").unwrap_or(0.0) as u32,
                        spacing: num(f, "spacing").unwrap_or(0.0) as u32,
                        margin: num(f, "margin").unwrap_or(0.0) as u32,
                        tile_w: num(f, "tileWidth").filter(|n| *n != 0.0).unwrap_or(16.0) as u32,
                        tile_h: num(f, "tileHeight").filter(|n| *n != 0.0).unwrap_or(16.0) as u32,
                        img,
                        name,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The sheet-grid registry (module state in the TS, starting empty).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SheetGrids {
    /// Grids by sheet name.
    pub by_sheet: BTreeMap<String, SheetGrid>,
}

impl SheetGrids {
    /// `setSheetGrids(next)`: MERGES, later wins per name; never replaces the whole map.
    pub fn merge(&mut self, next: impl IntoIterator<Item = (String, SheetGrid)>) {
        self.by_sheet.extend(next);
    }

    /// `sheetGrid(name)`.
    pub fn get(&self, name: &str) -> Option<&SheetGrid> {
        self.by_sheet.get(name)
    }

    /// `hasSheets()`: whether any grid is registered. Global: a ground cell of an UNregistered
    /// set draws the error tile as soon as any other sheet is registered, and the flat grey fill
    /// only while none is.
    pub fn has_sheets(&self) -> bool {
        !self.by_sheet.is_empty()
    }

    /// Reads the recorded `inputs/sheetGrids.json` shape `{grids: {name: {columns, rows, tileW,
    /// tileH}}}` (or the bare map).
    pub fn from_json(v: &Value) -> SheetGrids {
        let map = v.get("grids").unwrap_or(v);
        let mut g = SheetGrids::default();
        if let Some(o) = map.as_object() {
            for (name, e) in o {
                let n = |k: &str| e.get(k).and_then(Value::as_f64).unwrap_or(0.0) as u32;
                g.by_sheet.insert(
                    name.clone(),
                    SheetGrid {
                        columns: n("columns"),
                        rows: n("rows"),
                        tile_w: n("tileW"),
                        tile_h: n("tileH"),
                        spacing: 0,
                        margin: 0,
                    },
                );
            }
        }
        g
    }

    /// `sheetFrame`: the pixel rect of a cell in its sheet image of `sheet_px = (w, h)`.
    pub fn frame(&self, cell: &SheetCellRef, sheet_px: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
        self.get(&cell.sheet)?
            .frame(cell.row, cell.col, sheet_px.0, sheet_px.1)
    }
}

/// `groundCellRef(setName, localId)` (`floorTiles.ts:39-54`): `None` for VOID (`localId < 0`),
/// for an undefined set and for a set that is not loaded; the cell otherwise. A `columns` of 0
/// or a row past the grid is `None`.
pub fn ground_cell_ref_for(
    grids: &SheetGrids,
    set: Option<&str>,
    local_id: i64,
) -> Option<SheetCellRef> {
    let set = set?;
    if local_id < 0 {
        return None;
    }
    let grid = grids.get(set)?;
    if grid.columns == 0 {
        return None;
    }
    let cols = i64::from(grid.columns);
    let (row, col) = (local_id / cols, local_id % cols);
    if row >= i64::from(grid.rows) {
        return None;
    }
    Some(SheetCellRef {
        sheet: set.to_owned(),
        row: row as u32,
        col: col as u32,
    })
}

/// The sheet cell the ground cell `index` of the layout resolves to: the layout's own
/// `floorSets[tileFloorSet[i] ?? 0]` and `tiles[i]` through [`ground_cell_ref_for`].
pub fn ground_cell_ref(
    layout: &OfficeLayout,
    grids: &SheetGrids,
    index: usize,
) -> Option<SheetCellRef> {
    let tile = *layout.tiles.get(index)?;
    ground_cell_ref_for(grids, layout.floor_set_of(index), i64::from(tile))
}

/// What to draw for one ground cell (`PhaserRenderer.ts:293-342`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroundDraw {
    /// `tile == -1`: no ground, nothing drawn, not walkable.
    None,
    /// No sheet registered at all: the flat `#808080` fill.
    Flat,
    /// The sheet or frame is missing: the `#FF00FF` error tile.
    Error,
    /// Draw this sheet cell (then apply the cell's orientation).
    Cell(SheetCellRef),
}

/// The per-cell draw decision. An unknown set name is never substituted with another sheet, and
/// a missing tile entry (a layout shorter than its grid, which the server never sends) is the
/// error tile rather than the TS's `undefined`.
pub fn ground_draw(layout: &OfficeLayout, grids: &SheetGrids, index: usize) -> GroundDraw {
    match layout.tiles.get(index) {
        Some(&-1) => GroundDraw::None,
        None => GroundDraw::Error,
        Some(_) if !grids.has_sheets() => GroundDraw::Flat,
        Some(_) => {
            ground_cell_ref(layout, grids, index).map_or(GroundDraw::Error, GroundDraw::Cell)
        }
    }
}

/// `layoutToTileMap(layout)`: `tiles` reshaped to `[rows][cols]`. A short `tiles` array is padded
/// with `None`.
pub fn layout_to_tile_map(layout: &OfficeLayout) -> Vec<Vec<Option<i32>>> {
    let cols = layout.cols as usize;
    (0..layout.rows as usize)
        .map(|r| {
            (0..cols)
                .map(|c| layout.tiles.get(r * cols + c).copied())
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn grids() -> SheetGrids {
        let mut g = SheetGrids::default();
        g.merge([(
            "floor".to_owned(),
            SheetGrid {
                columns: 65,
                rows: 7,
                tile_w: 16,
                tile_h: 16,
                spacing: 2,
                margin: 0,
            },
        )]);
        g
    }

    #[test]
    fn ground_ref_rules() {
        let g = grids();
        assert_eq!(
            ground_cell_ref_for(&g, Some("floor"), 66),
            Some(SheetCellRef {
                sheet: "floor".into(),
                row: 1,
                col: 1
            })
        );
        assert_eq!(ground_cell_ref_for(&g, Some("floor"), -1), None);
        assert_eq!(ground_cell_ref_for(&g, None, 0), None);
        assert_eq!(ground_cell_ref_for(&g, Some("nope"), 0), None);
        assert_eq!(ground_cell_ref_for(&g, Some("floor"), 65 * 7), None);
        assert_eq!(
            ground_cell_ref_for(&g, Some("floor"), 65 * 7 - 1).map(|c| (c.row, c.col)),
            Some((6, 64))
        );
        assert_eq!(ground_cell_ref_for(&g, Some("floor"), 1_000_000_000), None);
    }

    #[test]
    fn merge_never_replaces() {
        let mut g = grids();
        g.merge([(
            "wall".to_owned(),
            SheetGrid {
                columns: 65,
                rows: 36,
                tile_w: 16,
                tile_h: 32,
                spacing: 6,
                margin: 0,
            },
        )]);
        assert!(g.get("floor").is_some() && g.get("wall").is_some());
        g.merge([(
            "floor".to_owned(),
            SheetGrid {
                columns: 1,
                ..SheetGrid::default()
            },
        )]);
        assert_eq!(g.get("floor").unwrap().columns, 1);
        assert_eq!(g.by_sheet.len(), 2);
    }

    #[test]
    fn rows_are_rounded_and_margin_shifts_the_frame() {
        assert_eq!(SheetGrid::rows_for_height(196, 0, 2, 16), 11);
        assert_eq!(SheetGrid::rows_for_height(1362, 0, 6, 32), 36);
        // A sheet whose height is not an exact multiple is rounded, not floored.
        assert_eq!(SheetGrid::rows_for_height(130, 0, 2, 16), 7);
        let g = SheetGrid {
            columns: 12,
            rows: 1,
            tile_w: 16,
            tile_h: 16,
            spacing: 2,
            margin: 1,
        };
        assert_eq!(g.frame(0, 0, 216, 18), Some((1, 1, 16, 16)));
        assert_eq!(g.frame(0, 11, 216, 18), Some((199, 1, 16, 16)));
        assert_eq!(g.frame(0, 12, 216, 18), None);
        assert_eq!(g.frame(1, 0, 216, 18), None);
    }

    #[test]
    fn sets_json_defaults() {
        let v = json!({"sheets":[{"name":"a","columns":3,"spacing":2},{"name":"b","columns":1,"spacing":0,"margin":1,"img":"png/src/b.png","tileWidth":16,"tileHeight":32},{"columns":2}]});
        let e = sets_json_entries(&v);
        assert_eq!(e.len(), 2);
        assert_eq!(
            (e[0].img.as_str(), e[0].tile_w, e[0].tile_h, e[0].margin),
            ("png/baked/a.png", 16, 16, 0)
        );
        assert_eq!(
            (e[1].img.as_str(), e[1].tile_h, e[1].margin),
            ("png/src/b.png", 32, 1)
        );
        assert_eq!(e[1].grid(66).rows, 2);
    }

    #[test]
    fn ground_draw_decisions() {
        let mut l = super::super::default_layout();
        l.tiles[0] = -1;
        l.tiles[1] = 66;
        l.floor_sets = Some(vec!["floor".into()]);
        let none = SheetGrids::default();
        assert_eq!(ground_draw(&l, &none, 0), GroundDraw::None);
        assert_eq!(ground_draw(&l, &none, 1), GroundDraw::Flat);
        let g = grids();
        assert_eq!(
            ground_draw(&l, &g, 1),
            GroundDraw::Cell(SheetCellRef {
                sheet: "floor".into(),
                row: 1,
                col: 1
            })
        );
        assert_eq!(
            ground_draw(&l, &g, 2),
            GroundDraw::Cell(SheetCellRef {
                sheet: "floor".into(),
                row: 0,
                col: 0
            })
        );
        l.floor_sets = Some(vec!["other".into()]);
        assert_eq!(ground_draw(&l, &g, 2), GroundDraw::Error);
        assert_eq!(ground_draw(&l, &g, 9999), GroundDraw::Error);
    }
}
