//! What a map draws: one [`Quad`] per picture, with the depth the TypeScript renderer gives it.
//!
//! A port of `PhaserRenderer.buildStatic` plus the instance builders it calls
//! (`layoutToFurnitureInstances`, `layoutToDecalInstances`, `getWallEdgeInstances`,
//! `getWallFaceInstances`). The depths are the same numbers, so "who sorts in front of whom" is
//! decided by the same rules and characters can be slotted in with `y + TILE/2 + 0.5` as before.

use std::collections::HashMap;

use crate::TILE;
use crate::catalog::{Catalog, Entry};
use crate::layout::{Layout, PlacedFurniture};

pub const FLOOR_DEPTH: f64 = -100000.0;
pub const IMAGE_DEPTH: f64 = FLOOR_DEPTH + 1.0;
pub const DECAL_DEPTH: f64 = -99998.5;
pub const WALK_OVER_DEPTH: f64 = -99998.0;
/// Added to a character's foot y so it sorts in front of furniture ending on the same line.
pub const CHARACTER_Z_SORT_OFFSET: f64 = 0.5;

/// One picture in world pixels: `src` out of `image`, drawn at top-left (`x`, `y`) with size
/// (`w`, `h`), turned by `angle` degrees clockwise around its centre.
#[derive(Clone, Debug, PartialEq)]
pub struct Quad {
    /// Path under `assets/tiled`.
    pub image: String,
    pub src: [u32; 4],
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub depth: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub angle: f32,
    pub alpha: f32,
    /// Furniture placement uid, so an animated piece can swap its frame.
    pub uid: Option<String>,
    /// For an animated piece: its group in the catalog.
    pub anim_group: Option<String>,
}

impl Quad {
    fn new(image: &str, src: [u32; 4], x: f64, y: f64, w: f64, h: f64, depth: f64) -> Quad {
        Quad {
            image: image.to_owned(),
            src,
            x: x as f32,
            y: y as f32,
            w: w as f32,
            h: h as f32,
            depth: depth as f32,
            flip_x: false,
            flip_y: false,
            angle: 0.0,
            alpha: 1.0,
            uid: None,
            anim_group: None,
        }
    }
}

/// `cellOrientation`: Tiled's flip bits as (flipX, flipY, angle).
pub fn cell_orientation(bits: u8) -> (bool, bool, f64) {
    match bits & 7 {
        1 => (true, false, 0.0),
        2 => (false, true, 0.0),
        3 => (true, true, 0.0),
        4 => (false, true, 90.0),
        5 => (false, false, 90.0),
        6 => (false, false, 270.0),
        7 => (true, false, 90.0),
        _ => (false, false, 0.0),
    }
}

/// `entryFor`: the catalog entry as it applies to one placement — a resized piece covers other
/// cells and scales its air rows with it. Quarter turns swap the sides; any other angle is drawn
/// unturned for now (TODO: `turnedExtent` for free angles).
pub fn entry_for(cat: &Catalog, item: &PlacedFurniture) -> Option<Entry> {
    let base = cat.entry(&item.id)?;
    let placed_w = item.width.filter(|w| *w > 0.0).unwrap_or(base.width);
    let placed_h = item.height.filter(|h| *h > 0.0).unwrap_or(base.height);
    let quarter = item
        .angle
        .map(|a| ((a.rem_euclid(360.0) / 90.0).round() as i32) % 2 == 1)
        .unwrap_or(false);
    let (width, height) = if quarter {
        (placed_h, placed_w)
    } else {
        (placed_w, placed_h)
    };
    if width == base.width && height == base.height {
        return Some(base.clone());
    }
    let footprint_h = ((height / TILE as f64).ceil() as i32).max(1);
    let mut e = base.clone();
    e.width = width;
    e.height = height;
    e.footprint_w = ((width / TILE as f64).ceil() as i32).max(1);
    e.footprint_h = footprint_h;
    if base.background_tiles > 0 {
        e.background_tiles = footprint_h.min((base.background_tiles as f64 * (height / base.height)).floor() as i32);
    }
    Some(e)
}

pub fn resolve_can_sit_on(item: &PlacedFurniture, e: &Entry) -> bool {
    item.can_sit_on.unwrap_or(e.can_sit_on)
}
pub fn resolve_sit_facing(item: &PlacedFurniture, e: &Entry) -> u8 {
    item.sit_facing.or(e.sit_facing).unwrap_or(0)
}
pub fn resolve_can_walk_over(item: &PlacedFurniture, e: &Entry) -> bool {
    item.can_walk_over.unwrap_or(e.can_walk_over)
}
pub fn resolve_background_tiles(item: &PlacedFurniture, e: &Entry) -> i32 {
    item.background_tiles.unwrap_or(e.background_tiles)
}

/// Everything a map draws that does not move: ground, decals, pictures, walls and furniture.
pub fn static_quads(layout: &Layout, cat: &Catalog) -> Vec<Quad> {
    let mut out = Vec::with_capacity(layout.tiles.len() + layout.decals().len() + layout.furniture.len() * 2);
    ground(layout, cat, &mut out);
    decals(layout, cat, &mut out);
    images(layout, &mut out);
    walls(layout, cat, &mut out);
    furniture(layout, cat, &mut out);
    out
}

fn ground(layout: &Layout, cat: &Catalog, out: &mut Vec<Quad>) {
    let t = TILE as f64;
    for r in 0..layout.rows {
        for c in 0..layout.cols {
            let idx = (r * layout.cols + c) as usize;
            let tile = layout.tiles[idx];
            if tile < 0 {
                continue;
            }
            let set = layout.tile_floor_set().get(idx).copied().unwrap_or(0);
            let Some(sheet) = layout.floor_sets().get(set).and_then(|n| cat.sheets.get(n)) else {
                continue;
            };
            let Some(src) = sheet.tile_rect(tile as u32) else {
                continue;
            };
            let mut q = Quad::new(&sheet.image, src, c as f64 * t, r as f64 * t, t, t, FLOOR_DEPTH);
            let (fx, fy, angle) = cell_orientation(layout.tile_flip().get(idx).copied().unwrap_or(0));
            q.flip_x = fx;
            q.flip_y = fy;
            q.angle = angle as f32;
            out.push(q);
        }
    }
}

fn decals(layout: &Layout, cat: &Catalog, out: &mut Vec<Quad>) {
    for d in layout.decals() {
        let Some(e) = cat.entry(&d.id) else { continue };
        let y = (d.row * TILE) as f64;
        let depth = if d.occludes.unwrap_or(false) {
            y + e.height
        } else {
            DECAL_DEPTH
        };
        let mut q = Quad::new(&e.image, e.rect, (d.col * TILE) as f64, y, e.width, e.height, depth);
        let bits = d.flipped_horizontally.unwrap_or(false) as u8
            | (d.flipped_vertically.unwrap_or(false) as u8) << 1
            | (d.flipped_diagonally.unwrap_or(false) as u8) << 2;
        let (fx, fy, angle) = cell_orientation(bits);
        q.flip_x = fx;
        q.flip_y = fy;
        q.angle = angle as f32;
        out.push(q);
    }
}

fn images(layout: &Layout, out: &mut Vec<Quad>) {
    for pi in layout.images() {
        let Some(src) = &pi.src else { continue };
        // The source rectangle is the whole file; [0, 0, 0, 0] tells the renderer so.
        let mut q = Quad::new(src, [0, 0, 0, 0], pi.x, pi.y, pi.width, pi.height, IMAGE_DEPTH);
        q.flip_x = pi.flipped_horizontally.unwrap_or(false);
        q.flip_y = pi.flipped_vertically.unwrap_or(false);
        q.alpha = pi.opacity.unwrap_or(1.0) as f32;
        // TODO: Tiled turns an image around its bottom-left corner; unturned is the only case on
        // the bundled maps.
        out.push(q);
    }
}

fn walls(layout: &Layout, cat: &Catalog, out: &mut Vec<Quad>) {
    let Some(w) = &layout.walls else { return };
    let (cols, rows) = (layout.cols, layout.rows);
    let t = TILE as f64;
    let cell = |set: usize, piece: i32, swatch: Option<i32>| -> Option<(&str, [u32; 4], u32)> {
        let name = layout.wall_sets().get(set)?;
        let g = cat.sheets.get(name)?;
        if piece < 0 || piece as u32 >= g.rows {
            return None;
        }
        let col = swatch.map(|s| (s + 1) as u32).unwrap_or(0);
        Some((&g.image, g.cell_rect(col, piece as u32), g.tile_h))
    };

    let authored = w.lattice_piece.as_ref().is_some_and(|p| p.iter().any(Option::is_some));
    for r in 0..=rows {
        for c in 0..=cols {
            let li = (r * (cols + 1) + c) as usize;
            let painted = w.lattice_piece.as_ref().and_then(|p| p.get(li).copied().flatten());
            let derived = w.lattice_mask(cols, rows, c, r);
            if if authored { painted.is_none() } else { derived == 0 } {
                continue;
            }
            let piece = painted.unwrap_or(derived);
            let set = w.lattice_set.as_ref().and_then(|s| s.get(li).copied()).unwrap_or(0);
            let swatch = w.lattice_color.as_ref().and_then(|s| s.get(li).copied().flatten());
            let Some((image, src, tile_h)) = cell(set, piece, swatch) else {
                continue;
            };
            let x = c as f64 * t - t / 2.0;
            let y = r as f64 * t - t / 2.0 + (t - tile_h as f64);
            // −0.5: a wall sorts just behind furniture sharing its line (a painting hung on it).
            out.push(Quad::new(
                image,
                src,
                x,
                y,
                src[2] as f64,
                src[3] as f64,
                r as f64 * t - 0.5,
            ));
        }
    }
    if let Some(f) = &w.faces {
        for r in 0..rows {
            for c in 0..cols {
                let i = (r * cols + c) as usize;
                let Some(piece) = f.piece.get(i).copied().flatten() else {
                    continue;
                };
                let set = f.set.as_ref().and_then(|s| s.get(i).copied()).unwrap_or(0);
                let swatch = f.color.as_ref().and_then(|s| s.get(i).copied().flatten());
                let Some((image, src, tile_h)) = cell(set, piece, swatch) else {
                    continue;
                };
                let y = r as f64 * t + (t - tile_h as f64);
                out.push(Quad::new(
                    image,
                    src,
                    c as f64 * t,
                    y,
                    src[2] as f64,
                    src[3] as f64,
                    (r + 1) as f64 * t - 0.5,
                ));
            }
        }
    }
}

/// `layoutToFurnitureInstances`: depth is the piece's bottom edge, seats sort by the cell the
/// sitter is in, rugs lie under everything, and where footprints overlap the later object in
/// Tiled's list is lifted just above what it covers.
fn furniture(layout: &Layout, cat: &Catalog, out: &mut Vec<Quad>) {
    let mut order: Vec<(usize, &PlacedFurniture)> = layout.furniture.iter().enumerate().collect();
    order.sort_by(|(ia, a), (ib, b)| {
        a.z_offset
            .unwrap_or(0.0)
            .total_cmp(&b.z_offset.unwrap_or(0.0))
            .then(ia.cmp(ib))
    });
    let mut top_by_tile: HashMap<(i32, i32), f64> = HashMap::new();
    let t = TILE as f64;
    for (_, item) in order {
        let Some(e) = entry_for(cat, item) else { continue };
        let x = item.col as f64 * t;
        let y = item.row as f64 * t;
        let mut z = y + e.height;
        if resolve_can_sit_on(item, &e) {
            z = if resolve_sit_facing(item, &e) == 3 {
                (item.row + e.footprint_h) as f64 * t + 1.0
            } else {
                (item.row + 1) as f64 * t
            };
        }
        if resolve_can_walk_over(item, &e) {
            z = WALK_OVER_DEPTH;
        } else {
            let bg = resolve_background_tiles(item, &e);
            let mut tiles = Vec::new();
            for dr in bg..e.footprint_h {
                for dc in 0..e.footprint_w {
                    tiles.push((item.col + dc, item.row + dr));
                }
            }
            for k in &tiles {
                if let Some(&below) = top_by_tile.get(k)
                    && below >= z
                {
                    z = below + 0.5;
                }
            }
            for k in tiles {
                let v = top_by_tile.entry(k).or_insert(0.0);
                *v = v.max(z);
            }
        }
        let mut q = Quad::new(&e.image, e.rect, x, y, e.width, e.height, z);
        q.flip_x = item.flipped_horizontally.unwrap_or(false);
        q.flip_y = item.flipped_vertically.unwrap_or(false);
        q.alpha = item.opacity.unwrap_or(1.0) as f32;
        q.uid = Some(item.uid.clone());
        q.anim_group = e.anim.as_ref().map(|a| a.0.clone());
        out.push(q);
    }
}
