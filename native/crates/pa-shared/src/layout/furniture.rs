//! The on-state overlay, furniture instance stacking and the animation timeline
//! (SHAREDLOGIC-19, -20, -21). TS: `layoutSerializer.ts:125-207` (`layoutToFurnitureInstances`),
//! `OfficeScene.ts:1507-1520` (`rebuildFurniture`), `furnitureCatalog.ts:388-399`
//! (`animationFrameAt`).
//!
//! Furniture does not travel per patch: the map carries it, the client animates it, and only
//! ON/OFF is synced (`RoomState.furnitureOn`, a set of placement uids).

use std::collections::{HashMap, HashSet};

use super::catalog::entry_for;
use super::resolvers_impl::{
    resolve_background_tiles, resolve_can_sit_on, resolve_can_walk_over, resolve_on_state,
    resolve_sit_facing,
};
use super::{Catalog, OfficeLayout, PlacedFurniture, WALK_OVER_DEPTH};
use crate::consts::TILE_SIZE;
use crate::js;

/// One furniture piece or decal ready to draw (`FurnitureInstance`). Flags are `false` rather
/// than absent; `angle`, `art_*` and `opacity` are present only when the TS sets them.
#[derive(Debug, Clone, PartialEq)]
pub struct FurnitureInstance {
    /// Art id (animation frame NOT applied: that is per draw).
    pub sprite_id: String,
    /// Width of the box the piece OCCUPIES.
    pub width: f64,
    /// Height of the box the piece OCCUPIES.
    pub height: f64,
    /// World x px (top-left of the cell).
    pub x: f64,
    /// World y px.
    pub y: f64,
    /// Depth key.
    pub z_y: f64,
    /// Mirror horizontally.
    pub mirrored: bool,
    /// Mirror vertically.
    pub flipped_vertically: bool,
    /// Diagonal flip (decals only; furniture never carries it).
    pub flipped_diagonally: bool,
    /// Rotation in degrees clockwise, when the placement has one. A turned piece is drawn at the
    /// ART size rotated inside the occupied box, centred, at `(x + width/2, y + height/2)`.
    pub angle: Option<f64>,
    /// Art width, with `angle`.
    pub art_width: Option<f64>,
    /// Art height, with `angle`.
    pub art_height: Option<f64>,
    /// Opacity, only when below 1.
    pub opacity: Option<f64>,
    /// Index of the placement in the list that produced this instance (furniture only).
    pub placement: Option<usize>,
}

fn truthy_or(a: Option<f64>, b: f64) -> f64 {
    match a {
        Some(x) if js::num_truthy(x) => x,
        _ => b,
    }
}

/// `layoutToFurnitureInstances(placements)`: instances in STACK ORDER, which is also the order
/// in which the renderer creates draw objects.
///
/// Stacking is positional with one exception: among pieces whose footprints OVERLAP, the later
/// one (by `zOffset`, then list order) is lifted just far enough (+0.5) to sort above what it
/// covers. A piece the catalog does not know emits nothing. A walk-over piece neither lifts nor
/// is lifted. The raise is evaluated over tiles row by row, left to right, and mutates `zY`
/// as it goes (the order matters).
pub fn furniture_instances(
    placements: &[PlacedFurniture],
    catalog: &Catalog,
) -> Vec<FurnitureInstance> {
    let mut order: Vec<usize> = (0..placements.len()).collect();
    order.sort_by(|&a, &b| {
        let za = placements[a].z_offset.unwrap_or(0.0);
        let zb = placements[b].z_offset.unwrap_or(0.0);
        za.total_cmp(&zb).then(a.cmp(&b))
    });
    let ts = f64::from(TILE_SIZE);
    let mut top_by_tile: HashMap<(i32, i32), f64> = HashMap::new();
    let mut out = Vec::with_capacity(placements.len());
    for idx in order {
        let item = &placements[idx];
        let Some(entry) = entry_for(catalog, item) else {
            continue;
        };
        let x = f64::from(item.col) * ts;
        let y = f64::from(item.row) * ts;
        let mut z_y = y + entry.height;

        if resolve_can_sit_on(item, Some(&entry)) {
            z_y = if resolve_sit_facing(item, Some(&entry)) == 3 {
                // Back to the camera: the seat's back occludes the sitter.
                (f64::from(item.row) + f64::from(entry.footprint_h)) * ts + 1.0
            } else {
                // The sitter is in front of the seat.
                (f64::from(item.row) + 1.0) * ts
            };
        }

        if resolve_can_walk_over(item, Some(&entry)) {
            z_y = WALK_OVER_DEPTH;
        } else {
            let bg = resolve_background_tiles(item, Some(&entry));
            let mut tiles: Vec<(i32, i32)> = Vec::new();
            for dr in bg..entry.footprint_h as i32 {
                for dc in 0..entry.footprint_w as i32 {
                    tiles.push((item.col + dc, item.row + dr));
                }
            }
            for t in &tiles {
                if let Some(&below) = top_by_tile.get(t)
                    && below >= z_y
                {
                    z_y = below + 0.5;
                }
            }
            for t in tiles {
                let e = top_by_tile.entry(t).or_insert(0.0);
                *e = e.max(z_y);
            }
        }

        let turned = item.angle.filter(|a| js::num_truthy(*a));
        let (art_width, art_height) = match turned {
            Some(_) => {
                let own = catalog.get(&item.id);
                (
                    Some(truthy_or(
                        item.width,
                        truthy_or(own.map(|e| e.width), entry.width),
                    )),
                    Some(truthy_or(
                        item.height,
                        truthy_or(own.map(|e| e.height), entry.height),
                    )),
                )
            }
            None => (None, None),
        };
        out.push(FurnitureInstance {
            sprite_id: item.id.clone(),
            width: entry.width,
            height: entry.height,
            x,
            y,
            z_y,
            mirrored: item.flipped_horizontally == Some(true),
            flipped_vertically: item.flipped_vertically == Some(true),
            flipped_diagonally: false,
            angle: turned,
            art_width,
            art_height,
            opacity: item.opacity.filter(|o| *o < 1.0),
            placement: Some(idx),
        });
    }
    out
}

/// The placement list with every switched-on piece's art id replaced by its ON variant
/// (`rebuildFurniture`): `id = (entry exists and uid in on) ? resolveOnState(f, entry) : f.id`.
/// `entryFor` is taken for the ORIGINAL id; instance building then resolves it again for the
/// swapped id.
pub fn overlay_on_state(
    layout: &OfficeLayout,
    catalog: &Catalog,
    on: &HashSet<String>,
) -> Vec<PlacedFurniture> {
    layout
        .furniture
        .iter()
        .map(|f| {
            let swapped = match entry_for(catalog, f) {
                Some(entry) if on.contains(&f.uid) => {
                    let id = resolve_on_state(f, Some(&entry));
                    (id != f.id).then(|| id.to_owned())
                }
                _ => None,
            };
            match swapped {
                Some(id) => PlacedFurniture { id, ..f.clone() },
                None => f.clone(),
            }
        })
        .collect()
}

/// The result of [`rebuild_furniture`].
#[derive(Debug, Clone, PartialEq)]
pub struct FurnitureBuild {
    /// The placements after the on-state overlay, in map order (what the tile queries scan).
    pub placements: Vec<PlacedFurniture>,
    /// The instances in stack order.
    pub instances: Vec<FurnitureInstance>,
}

/// `rebuildFurniture()`: `None` while the catalog is empty (the caller keeps its dirty flag).
/// Run it whenever the layout message arrives, the catalog message arrives, or `furnitureOn`
/// changes.
pub fn rebuild_furniture(
    layout: &OfficeLayout,
    catalog: &Catalog,
    on: &HashSet<String>,
) -> Option<FurnitureBuild> {
    if catalog.is_empty() {
        return None;
    }
    let placements = overlay_on_state(layout, catalog, on);
    let instances = furniture_instances(&placements, catalog);
    Some(FurnitureBuild {
        placements,
        instances,
    })
}

/// `animationFrameAt(type, elapsedMs)`: the art id an animated piece shows at scene time
/// `elapsed_ms`, or `None` when `id` belongs to no animation group. The group is found by
/// MEMBERSHIP (any id of the group is a valid key, not only frame 0) and the FIRST group that
/// contains it wins. With no positive total duration the first frame shows; a NaN time ends on
/// the last frame, as the TS loop falls through.
pub fn animation_frame_at<'a>(catalog: &'a Catalog, id: &str, elapsed_ms: f64) -> Option<&'a str> {
    let frames = catalog.group_frames(id)?;
    let total: f64 = frames.iter().map(|f| f.duration_ms).sum();
    if total <= 0.0 {
        return frames.first().map(|f| f.id.as_str());
    }
    let mut t = elapsed_ms % total;
    for f in frames {
        if t < f.duration_ms {
            return Some(&f.id);
        }
        t -= f.duration_ms;
    }
    frames.last().map(|f| f.id.as_str())
}

/// Milliseconds from `elapsed_ms` until the shown frame changes, for the frame scheduler. `None`
/// when `id` does not animate or never changes (one frame, or no positive total).
pub fn animation_next_change_ms(catalog: &Catalog, id: &str, elapsed_ms: f64) -> Option<f64> {
    let frames = catalog.group_frames(id)?;
    let total: f64 = frames.iter().map(|f| f.duration_ms).sum();
    if total <= 0.0 || frames.len() < 2 || !elapsed_ms.is_finite() {
        return None;
    }
    let t = elapsed_ms.rem_euclid(total);
    let mut end = 0.0;
    for f in frames {
        end += f.duration_ms;
        if t < end {
            return Some(end - t);
        }
    }
    Some(total - t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Catalog {
        let row = |id: &str, w: u32, h: u32| json!({"id": id, "label": id, "width": w, "height": h, "footprintW": w / 16, "footprintH": h / 16});
        let mut rows = vec![
            row("DESK", 32, 32),
            row("BOWL", 16, 16),
            row("RUG", 32, 32),
            json!({"id":"CHAIR","label":"c","width":16,"height":32,"footprintW":1,"footprintH":2,"canSitOn":true,"sitFacing":3,"backgroundTiles":1}),
            json!({"id":"PC","label":"p","width":16,"height":32,"footprintW":1,"footprintH":2,"backgroundTiles":1,"onState":"PC_ON"}),
            row("PC_ON", 16, 32),
        ];
        rows[2]["canWalkOver"] = json!(true);
        for (i, d) in [(1, 100), (2, 50), (3, 50)] {
            rows.push(json!({"id": format!("FISH_{i}"), "label": "f", "width": 16, "height": 16, "footprintW": 1, "footprintH": 1,
                             "animationGroup": "FISH__anim", "frame": i, "durationMs": d}));
        }
        Catalog::from_message(&json!({"catalog": rows})).unwrap()
    }

    fn at(id: &str, col: i32, row: i32) -> PlacedFurniture {
        PlacedFurniture {
            id: id.into(),
            uid: format!("u-{id}-{col}-{row}"),
            col,
            row,
            ..PlacedFurniture::default()
        }
    }

    #[test]
    fn depth_is_the_bottom_edge_and_an_overlapping_later_piece_clears_it() {
        let c = catalog();
        let list = vec![at("DESK", 1, 1), at("BOWL", 1, 1)];
        let inst = furniture_instances(&list, &c);
        assert_eq!(inst[0].z_y, 1.0 * 16.0 + 32.0);
        // The bowl's own bottom edge (32) is below the desk's 48, so it is lifted to 48.5.
        assert_eq!(inst[1].z_y, 48.5);
        assert_eq!(inst[1].placement, Some(1));
    }

    #[test]
    fn z_offset_reorders_and_a_walk_over_piece_does_not_take_part() {
        let c = catalog();
        let mut low = at("BOWL", 0, 0);
        low.z_offset = Some(-1.0);
        let list = vec![at("DESK", 0, 0), low, at("RUG", 0, 0)];
        let inst = furniture_instances(&list, &c);
        assert_eq!(inst[0].sprite_id, "BOWL");
        assert_eq!(inst[0].z_y, 16.0);
        assert_eq!(inst[1].sprite_id, "DESK");
        assert_eq!(inst[1].z_y, 32.0);
        let rug = inst.iter().find(|i| i.sprite_id == "RUG").unwrap();
        assert_eq!(rug.z_y, WALK_OVER_DEPTH);
    }

    #[test]
    fn seats_sort_by_facing_and_background_rows_are_air() {
        let c = catalog();
        let up = furniture_instances(&[at("CHAIR", 0, 2)], &c);
        assert_eq!(up[0].z_y, (2.0 + 2.0) * 16.0 + 1.0);
        let mut down = at("CHAIR", 0, 2);
        down.sit_facing = Some(0.0);
        assert_eq!(furniture_instances(&[down], &c)[0].z_y, 48.0);
        // Only the lower row of the chair counts as occupied.
        let inst = furniture_instances(&[at("CHAIR", 0, 0), at("BOWL", 0, 0)], &c);
        assert_eq!(inst[1].z_y, 16.0);
    }

    #[test]
    fn unknown_ids_emit_nothing_and_turned_pieces_carry_art_sizes() {
        let c = catalog();
        let mut turned = at("DESK", 0, 0);
        turned.angle = Some(37.0);
        turned.opacity = Some(0.5);
        let list = vec![at("NOPE", 0, 0), turned];
        let inst = furniture_instances(&list, &c);
        assert_eq!(inst.len(), 1);
        let i = &inst[0];
        assert_eq!(
            (i.angle, i.art_width, i.art_height, i.opacity),
            (Some(37.0), Some(32.0), Some(32.0), Some(0.5))
        );
        assert_eq!((i.width, i.height), (45.0, 45.0));
        let mut opaque = at("DESK", 5, 5);
        opaque.opacity = Some(1.0);
        assert_eq!(furniture_instances(&[opaque], &c)[0].opacity, None);
    }

    #[test]
    fn on_state_overlay_swaps_the_id_for_switched_on_uids_only() {
        let c = catalog();
        let mut layout = crate::layout::default_layout();
        layout.furniture = vec![at("PC", 1, 1), at("PC", 5, 1), at("DESK", 8, 1)];
        let on: HashSet<String> = [
            layout.furniture[0].uid.clone(),
            layout.furniture[2].uid.clone(),
        ]
        .into();
        let p = overlay_on_state(&layout, &c, &on);
        assert_eq!(
            p.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["PC_ON", "PC", "DESK"]
        );
        let b = rebuild_furniture(&layout, &c, &on).unwrap();
        assert_eq!(b.instances.len(), 3);
        assert!(rebuild_furniture(&layout, &Catalog::default(), &on).is_none());
    }

    #[test]
    fn animation_cycles_by_membership_and_survives_odd_clocks() {
        let c = catalog();
        // Frames: FISH_1 100 ms, FISH_2 50, FISH_3 50 (period 200).
        let at_ms = |t: f64| animation_frame_at(&c, "FISH_2", t).unwrap();
        assert_eq!(
            [0.0, 99.0, 100.0, 149.0, 150.0, 199.0, 200.0].map(at_ms),
            [
                "FISH_1", "FISH_1", "FISH_2", "FISH_2", "FISH_3", "FISH_3", "FISH_1"
            ]
        );
        assert_eq!(at_ms(-1.0), "FISH_1");
        assert_eq!(at_ms(f64::NAN), "FISH_3");
        assert_eq!(animation_frame_at(&c, "DESK", 0.0), None);
        assert_eq!(animation_next_change_ms(&c, "FISH_1", 30.0), Some(70.0));
        assert_eq!(animation_next_change_ms(&c, "FISH_1", 100.0), Some(50.0));
        assert_eq!(animation_next_change_ms(&c, "DESK", 0.0), None);
        assert_eq!(animation_next_change_ms(&c, "FISH_1", f64::NAN), None);
    }
}
