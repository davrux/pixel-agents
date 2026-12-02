//! Decal and wall instances (SHAREDLOGIC-14, -15).
//! TS: `layoutSerializer.ts` (`layoutToDecalInstances`), `wallTiles.ts`, `wallEdges.ts`.

use super::grids::{SheetCellRef, SheetGrids};
use super::wall_index::{h_index, lattice_index, v_index};
use super::{
    Catalog, DECAL_DEPTH, FurnitureInstance, OfficeLayout, PlacedDecal, WallEdges, WallFaces,
};
use crate::consts::TILE_SIZE;

/// A sheet cell placed in the world (a wall piece).
#[derive(Debug, Clone, PartialEq)]
pub struct SheetInstance {
    /// What to draw.
    pub cell: SheetCellRef,
    /// World x of the top-left, px.
    pub x: f64,
    /// World y of the top-left, px.
    pub y: f64,
    /// Depth key (`zY`); the draw depth is `zY - 0.5`, so a wall sorts just behind furniture with
    /// the same `zY`.
    pub z_y: f64,
}

/// `layoutToDecalInstances(decals)`: a decal is a sprite at a position with a depth. Paint order
/// is preserved (it is the stacking order of flat decals: equal depths must keep array order). A
/// decal whose id the catalog does not know is skipped silently, so the catalog must be loaded
/// first.
pub fn decal_instances(layout: &OfficeLayout, catalog: &Catalog) -> Vec<FurnitureInstance> {
    layout
        .decals
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter_map(|d| decal_instance(d, catalog))
        .collect()
}

fn decal_instance(d: &PlacedDecal, catalog: &Catalog) -> Option<FurnitureInstance> {
    let entry = catalog.get(&d.id)?;
    let ts = TILE_SIZE as f64;
    let y = f64::from(d.row) * ts;
    Some(FurnitureInstance {
        sprite_id: d.id.clone(),
        width: entry.width,
        height: entry.height,
        x: f64::from(d.col) * ts,
        y,
        z_y: if d.occludes == Some(true) {
            y + entry.height
        } else {
            DECAL_DEPTH
        },
        mirrored: d.flipped_horizontally == Some(true),
        flipped_vertically: d.flipped_vertically == Some(true),
        flipped_diagonally: d.flipped_diagonally == Some(true),
        angle: None,
        art_width: None,
        art_height: None,
        opacity: None,
        placement: None,
    })
}

/// `latticeMask(walls, cols, rows, c, r)`: which of the four edges meeting at a lattice point are
/// walls, as N=1 E=2 S=4 W=8.
pub fn lattice_mask(walls: &WallEdges, cols: usize, rows: usize, c: usize, r: usize) -> u8 {
    let v = |i: usize| walls.vertical.get(i).copied().unwrap_or(false);
    let h = |i: usize| walls.horizontal.get(i).copied().unwrap_or(false);
    let mut m = 0;
    if r > 0 && v(v_index(cols, c, r - 1)) {
        m |= 1;
    }
    if c < cols && h(h_index(cols, c, r)) {
        m |= 2;
    }
    if r < rows && v(v_index(cols, c, r)) {
        m |= 4;
    }
    if c > 0 && h(h_index(cols, c - 1, r)) {
        m |= 8;
    }
    m
}

/// `wallCell(sheet, piece, swatch)`: the sheet cell of a wall piece, `None` for an unknown sheet
/// or a piece outside the sheet's rows. A `None` swatch is the natural colour (column 0), swatch
/// `n` is column `n + 1`.
fn wall_cell(
    grids: &SheetGrids,
    sheet: Option<&str>,
    piece: i64,
    swatch: Option<u32>,
) -> Option<SheetCellRef> {
    let sheet = sheet?;
    let grid = grids.get(sheet)?;
    if piece < 0 || piece >= i64::from(grid.rows) {
        return None;
    }
    Some(SheetCellRef {
        sheet: sheet.to_owned(),
        row: piece as u32,
        col: swatch.map_or(0, |s| s + 1),
    })
}

fn at_u32(v: &Option<Vec<Option<u32>>>, i: usize) -> Option<u32> {
    v.as_ref().and_then(|a| a.get(i).copied().flatten())
}

/// `getWallEdgeInstances(walls, cols, rows, setNames)`: one piece per lattice point, row-major.
/// If ANY lattice point has a painted piece, ONLY painted points draw; masks are used only when
/// nothing is authored (maps built in code). Empty while no sheet is registered.
pub fn wall_edge_instances(
    walls: &WallEdges,
    cols: usize,
    rows: usize,
    set_names: &[String],
    grids: &SheetGrids,
) -> Vec<SheetInstance> {
    if !grids.has_sheets() {
        return Vec::new();
    }
    let painted_all = walls.lattice_piece.as_deref().unwrap_or(&[]);
    let authored = painted_all.iter().any(Option::is_some);
    let mut out = Vec::new();
    for r in 0..=rows {
        for c in 0..=cols {
            let li = lattice_index(cols, c, r);
            let painted = painted_all.get(li).copied().flatten();
            let derived = lattice_mask(walls, cols, rows, c, r);
            let skip = if authored {
                painted.is_none()
            } else {
                derived == 0
            };
            if skip {
                continue;
            }
            let piece = painted.map_or(i64::from(derived), i64::from);
            let set = at_u32(&walls.lattice_set, li).unwrap_or(0) as usize;
            let Some(cell) = wall_cell(
                grids,
                set_names.get(set).map(String::as_str),
                piece,
                at_u32(&walls.lattice_color, li),
            ) else {
                continue;
            };
            let tile_h = grids.get(&cell.sheet).map_or(16, |g| g.tile_h);
            out.push(SheetInstance {
                x: c as f64 * 16.0 - 8.0,
                y: r as f64 * 16.0 - 8.0 + f64::from(16_i32 - tile_h as i32),
                z_y: r as f64 * 16.0,
                cell,
            });
        }
    }
    out
}

/// `getWallFaceInstances(faces, cols, rows, setNames)`: the pieces on cell faces. A cell with no
/// piece (`null`) is skipped; piece 0 is a real piece.
pub fn wall_face_instances(
    faces: &WallFaces,
    cols: usize,
    rows: usize,
    set_names: &[String],
    grids: &SheetGrids,
) -> Vec<SheetInstance> {
    if !grids.has_sheets() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let i = r * cols + c;
            let Some(piece) = faces.piece.get(i).copied().flatten() else {
                continue;
            };
            let set = at_u32(&faces.set, i).unwrap_or(0) as usize;
            let Some(cell) = wall_cell(
                grids,
                set_names.get(set).map(String::as_str),
                i64::from(piece),
                at_u32(&faces.color, i),
            ) else {
                continue;
            };
            let tile_h = grids.get(&cell.sheet).map_or(16, |g| g.tile_h);
            out.push(SheetInstance {
                x: c as f64 * 16.0,
                y: r as f64 * 16.0 + f64::from(16_i32 - tile_h as i32),
                z_y: (r as f64 + 1.0) * 16.0,
                cell,
            });
        }
    }
    out
}

/// All wall pieces of a layout in creation order: the edge instances first, then the face
/// instances (`[...edges, ...faces]`), which is the order that breaks depth ties. Needs
/// `layout.walls` and at least one registered sheet; otherwise empty.
pub fn wall_instances(layout: &OfficeLayout, grids: &SheetGrids) -> Vec<SheetInstance> {
    let Some(walls) = layout.walls.as_ref() else {
        return Vec::new();
    };
    let names = layout.wall_sets.as_deref().unwrap_or(&[]);
    let (cols, rows) = (layout.cols as usize, layout.rows as usize);
    let mut out = wall_edge_instances(walls, cols, rows, names, grids);
    if let Some(faces) = walls.faces.as_ref() {
        out.extend(wall_face_instances(faces, cols, rows, names, grids));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{SheetGrid, empty_zone_map};

    fn grids() -> SheetGrids {
        let mut g = SheetGrids::default();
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
        g
    }

    #[test]
    fn mask_of_a_corner() {
        let l = empty_zone_map(4, 3);
        let w = l.walls.as_ref().unwrap();
        // Top-left lattice point: an edge going east and one going south.
        assert_eq!(lattice_mask(w, 4, 3, 0, 0), 2 | 4);
        // An interior point touches nothing in an empty room.
        assert_eq!(lattice_mask(w, 4, 3, 2, 1), 0);
        // The bottom-right corner: north and west.
        assert_eq!(lattice_mask(w, 4, 3, 4, 3), 1 | 8);
    }

    #[test]
    fn derived_edges_use_masks_and_tall_tiles_lift_the_piece() {
        let l = empty_zone_map(2, 2);
        let names = vec!["wall".to_owned()];
        let e = wall_edge_instances(l.walls.as_ref().unwrap(), 2, 2, &names, &grids());
        assert_eq!(e.len(), 8);
        let first = &e[0];
        assert_eq!((first.x, first.y, first.z_y), (-8.0, -24.0, 0.0));
        assert_eq!((first.cell.row, first.cell.col), (6, 0));
    }

    #[test]
    fn authored_points_suppress_derived_ones() {
        let l = empty_zone_map(2, 2);
        let mut w = l.walls.clone().unwrap();
        let mut pieces = vec![None; 9];
        pieces[lattice_index(2, 1, 1)] = Some(5);
        w.lattice_piece = Some(pieces);
        let e = wall_edge_instances(&w, 2, 2, &["wall".to_owned()], &grids());
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].cell.row, 5);
    }

    #[test]
    fn unknown_set_or_piece_draws_nothing_and_no_sheets_means_none() {
        let l = empty_zone_map(2, 2);
        let w = l.walls.as_ref().unwrap();
        assert!(wall_edge_instances(w, 2, 2, &["nope".to_owned()], &grids()).is_empty());
        assert!(
            wall_edge_instances(w, 2, 2, &["wall".to_owned()], &SheetGrids::default()).is_empty()
        );
        let faces = WallFaces {
            piece: vec![Some(9999), Some(0), None, Some(16)],
            set: None,
            color: Some(vec![None, Some(2), None, None]),
        };
        let f = wall_face_instances(&faces, 2, 2, &["wall".to_owned()], &grids());
        assert_eq!(f.len(), 2);
        assert_eq!(
            (f[0].cell.row, f[0].cell.col, f[0].x, f[0].y, f[0].z_y),
            (0, 3, 16.0, -16.0, 16.0)
        );
        assert_eq!(
            (f[1].cell.row, f[1].x, f[1].y, f[1].z_y),
            (16, 16.0, 0.0 + 16.0 - 16.0, 32.0)
        );
    }
}
