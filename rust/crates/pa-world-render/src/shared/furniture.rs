//! The furniture the renderer draws and the scene clicks: `entryFor` with `turnedExtent`
//! (`layout/furnitureCatalog.ts`, `tileOrientation.ts`), `layoutToFurnitureInstances`
//! (`layout/layoutSerializer.ts`), `resolveOnState`, `effectiveAction`, `isClickAction`, and the
//! scene's `actionAt` / `applianceAt` / `isSeatTile` / `tvTargets` (`OfficeScene.ts`).
//!
//! The tile's own `onState` and default `action` come with the catalog (the server fills them from
//! the engine's catalog); a placement's override wins, as in `resolveOnState`/`effectiveAction`.

use std::collections::{HashMap, HashSet};

use pa_world::catalog::{Catalog, Entry};
use pa_world::layout::{Action, PlacedFurniture, TvScreenRect};

use super::constants::TILE;
pub use pa_sim::tile_orientation::{quarter_turns_of as quarter_turns, turned_extent};

const WALK_OVER_DEPTH: f64 = -99998.0;

/// `entryFor`: the catalog entry as it applies to one placement (own size, turn).
pub fn entry_for(cat: &Catalog, item: &PlacedFurniture) -> Option<Entry> {
    let base = cat.entry(&item.id)?;
    let placed_w = item.width.filter(|w| *w != 0.0).unwrap_or(base.width);
    let placed_h = item.height.filter(|h| *h != 0.0).unwrap_or(base.height);
    let (width, height) = turned_extent(placed_w, placed_h, item.angle);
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

pub fn can_sit_on(item: &PlacedFurniture, e: &Entry) -> bool {
    item.can_sit_on.unwrap_or(e.can_sit_on)
}
pub fn sit_facing(item: &PlacedFurniture, e: &Entry) -> u8 {
    item.sit_facing.or(e.sit_facing).unwrap_or(0)
}
pub fn can_walk_over(item: &PlacedFurniture, e: &Entry) -> bool {
    item.can_walk_over.unwrap_or(e.can_walk_over)
}
pub fn background_tiles(item: &PlacedFurniture, e: &Entry) -> i32 {
    item.background_tiles.unwrap_or(e.background_tiles)
}

/// `resolveOnState`: the placement's override, else the tile's, else the piece itself.
pub fn resolve_on_state<'a>(cat: &'a Catalog, item: &'a PlacedFurniture) -> &'a str {
    let tile = cat.entry(&item.id).and_then(|e| e.on_state.as_deref());
    match item.on_state.as_deref().filter(|s| !s.is_empty()).or(tile) {
        Some(s) if !s.is_empty() && s != item.id => s,
        _ => &item.id,
    }
}

/// `effectiveAction`: the placement's own action, else the tile's default.
pub fn effective_action<'a>(cat: &'a Catalog, item: &'a PlacedFurniture) -> Option<&'a Action> {
    item.action
        .as_ref()
        .or_else(|| cat.entry(&item.id).and_then(|e| e.action.as_ref()))
}

/// `isClickAction`: race markers, appliances and talking objects are not clicked.
pub fn is_click_action(a: &Action) -> bool {
    pa_sim::layout::furniture_catalog::is_click_action(Some(a))
}

/// `rebuildFurniture`: the map's placements with the ON variant laid over the switched-on uids.
pub fn with_on_state(cat: &Catalog, placements: &[PlacedFurniture], on: &HashSet<String>) -> Vec<PlacedFurniture> {
    placements
        .iter()
        .map(|f| {
            let id = if on.contains(&f.uid) && entry_for(cat, f).is_some() {
                resolve_on_state(cat, f)
            } else {
                &f.id
            };
            if id == f.id {
                f.clone()
            } else {
                PlacedFurniture {
                    id: id.to_owned(),
                    ..f.clone()
                }
            }
        })
        .collect()
}

/// `FurnitureInstance`: what the renderer draws for one placement.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub uid: String,
    pub sprite_id: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// The box the piece OCCUPIES.
    pub width: f64,
    pub height: f64,
    pub mirrored: bool,
    pub flipped_vertically: bool,
    pub angle: f64,
    /// The art's own size, drawn turned inside that box (only differs for a turned piece).
    pub art_w: f64,
    pub art_h: f64,
    pub opacity: f64,
}

/// `layoutToFurnitureInstances`.
pub fn instances(cat: &Catalog, furniture: &[PlacedFurniture]) -> Vec<Instance> {
    let mut order: Vec<(usize, &PlacedFurniture)> = furniture.iter().enumerate().collect();
    order.sort_by(|(ia, a), (ib, b)| {
        a.z_offset
            .unwrap_or(0.0)
            .total_cmp(&b.z_offset.unwrap_or(0.0))
            .then(ia.cmp(ib))
    });
    let mut top_by_tile: HashMap<(i32, i32), f64> = HashMap::new();
    let t = TILE as f64;
    let mut out = Vec::with_capacity(furniture.len());
    for (_, item) in order {
        let Some(e) = entry_for(cat, item) else { continue };
        let x = item.col as f64 * t;
        let y = item.row as f64 * t;
        let mut z = y + e.height;
        if can_sit_on(item, &e) {
            z = if sit_facing(item, &e) == 3 {
                (item.row + e.footprint_h) as f64 * t + 1.0
            } else {
                (item.row + 1) as f64 * t
            };
        }
        if can_walk_over(item, &e) {
            z = WALK_OVER_DEPTH;
        } else {
            let bg = background_tiles(item, &e);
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
        let angle = item.angle.unwrap_or(0.0);
        let base = cat.entry(&item.id);
        let (art_w, art_h) = if angle != 0.0 {
            (
                item.width
                    .filter(|w| *w != 0.0)
                    .or(base.map(|b| b.width))
                    .unwrap_or(e.width),
                item.height
                    .filter(|h| *h != 0.0)
                    .or(base.map(|b| b.height))
                    .unwrap_or(e.height),
            )
        } else {
            (e.width, e.height)
        };
        out.push(Instance {
            uid: item.uid.clone(),
            sprite_id: item.id.clone(),
            x,
            y,
            z,
            width: e.width,
            height: e.height,
            mirrored: item.flipped_horizontally.unwrap_or(false),
            flipped_vertically: item.flipped_vertically.unwrap_or(false),
            angle,
            art_w,
            art_h,
            opacity: item.opacity.filter(|o| *o < 1.0).unwrap_or(1.0),
        });
    }
    out
}

/// A placement under a tile, by its anchor.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit<'a> {
    pub col: i32,
    pub row: i32,
    pub action: &'a Action,
    pub name: Option<&'a str>,
}

fn covers(f: &PlacedFurniture, e: &Entry, col: i32, row: i32) -> bool {
    col >= f.col && col < f.col + e.footprint_w && row >= f.row && row < f.row + e.footprint_h
}

/// `actionAt`: the first placement covering the tile whose action is a click action.
pub fn action_at<'a>(cat: &'a Catalog, placements: &'a [PlacedFurniture], col: i32, row: i32) -> Option<Hit<'a>> {
    placements.iter().find_map(|f| {
        let e = entry_for(cat, f)?;
        let a = effective_action(cat, f)?;
        (covers(f, &e, col, row) && is_click_action(a)).then_some(Hit {
            col: f.col,
            row: f.row,
            action: a,
            name: f.name.as_deref(),
        })
    })
}

/// `applianceAt`.
pub fn appliance_at<'a>(cat: &'a Catalog, placements: &'a [PlacedFurniture], col: i32, row: i32) -> Option<Hit<'a>> {
    placements.iter().find_map(|f| {
        let e = entry_for(cat, f)?;
        let a = effective_action(cat, f)?;
        (covers(f, &e, col, row) && matches!(a, Action::Appliance { .. })).then_some(Hit {
            col: f.col,
            row: f.row,
            action: a,
            name: f.name.as_deref(),
        })
    })
}

/// `isSeatTile`: a sittable piece's tile below its background rows.
pub fn is_seat_tile(cat: &Catalog, placements: &[PlacedFurniture], col: i32, row: i32) -> bool {
    placements.iter().any(|f| {
        let Some(e) = entry_for(cat, f) else { return false };
        if !can_sit_on(f, &e) {
            return false;
        }
        let bg = background_tiles(f, &e);
        col >= f.col && col < f.col + e.footprint_w && row >= f.row + bg && row < f.row + e.footprint_h
    })
}

/// One television's glass in world px, keyed `"col,row"`.
#[derive(Clone, Debug, PartialEq)]
pub struct TvTarget {
    pub key: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub depth: f64,
}

/// `tvTargets`: every un-turned placement whose action is `tvScreen`.
pub fn tv_targets(cat: &Catalog, placements: &[PlacedFurniture], inst: &[Instance]) -> Vec<TvTarget> {
    let mut out = Vec::new();
    for f in placements {
        let Some(e) = entry_for(cat, f) else { continue };
        let Some(Action::TvScreen { screen }) = effective_action(cat, f) else {
            continue;
        };
        if f.angle.unwrap_or(0.0) != 0.0 {
            continue;
        }
        let art = cat.entry(&f.id);
        let art_w = art.map(|a| a.width).unwrap_or(e.width);
        let art_h = art.map(|a| a.height).unwrap_or(e.height);
        let mut rect: Option<TvScreenRect> = *screen;
        if let Some(r) = rect.as_mut() {
            if f.flipped_horizontally.unwrap_or(false) {
                r.x = art_w - r.x - r.w;
            }
            if f.flipped_vertically.unwrap_or(false) {
                r.y = art_h - r.y - r.h;
            }
        }
        let x = f.col as f64 * TILE as f64;
        let y = f.row as f64 * TILE as f64;
        let depth = inst
            .iter()
            .find(|i| i.x == x && i.y == y && i.sprite_id == f.id)
            .map(|i| i.z)
            .unwrap_or(y + e.height);
        let (rx, ry, rw, rh) = super::tv::tv_screen_world_rect((x, y), e.width, e.height, art_w, art_h, rect.as_ref());
        out.push(TvTarget {
            key: format!("{},{}", f.col, f.row),
            x: rx,
            y: ry,
            w: rw,
            h: rh,
            depth,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extents() {
        assert_eq!(turned_extent(32.0, 16.0, Some(90.0)), (16.0, 32.0));
        assert_eq!(turned_extent(32.0, 16.0, Some(-180.0)), (32.0, 16.0));
        assert_eq!(turned_extent(32.0, 16.0, Some(37.0)), (35.0, 32.0));
        assert_eq!(quarter_turns(Some(-90.0)), Some(3));
        assert_eq!(quarter_turns(Some(45.0)), None);
    }
}
