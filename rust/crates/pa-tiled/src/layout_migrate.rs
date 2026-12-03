//! Bringing a stored layout up to version 3 — port of `migrateLayout` in
//! `shared/src/office/layout/layoutSerializer.ts`, plus the migrate-on-read decision and the two
//! resolvers `server/src/zoneMapStore.ts` / `index.ts` wire into it.
//!
//! v1 → v2: a ground cell said "pattern P, swatch S" and becomes the tile id
//! `(P − 1) · columns + (S == null ? 0 : S + 1)`, with the column count per SET.
//! v2 → v3: an image placement gets the path of its file.
//!
//! What cannot be resolved is REPORTED, never guessed: an unknown set's cells become VOID and a
//! picture with no file is dropped, and the caller must NOT persist such a result — an early boot
//! without a resolver once turned all 3192 cells of a real map into holes and wrote them back.

use std::collections::HashMap;
use std::path::Path;

use pa_world::layout::Layout;

use crate::tiled_registry::{TiledRegistry, grid_sheets};

/// `migrateLayout`: idempotent on v3. Any version other than 2 or 3 is read as v1, as there.
/// Returns the layout and what could not be resolved.
pub fn migrate_layout(
    layout: Layout,
    columns_of: &dyn Fn(&str) -> Option<i64>,
    image_src_for: &dyn Fn(&str) -> Option<String>,
) -> (Layout, Vec<String>) {
    if layout.version == 3 {
        return (layout, Vec::new());
    }
    if layout.version == 2 {
        return migrate_images_to_src(layout, image_src_for);
    }
    let mut unresolved: Vec<String> = Vec::new();
    let mut tiles = Vec::with_capacity(layout.tiles.len());
    for (i, &pattern) in layout.tiles.iter().enumerate() {
        // 255 was VOID in v1; it is an ordinary tile id now, which is why the sentinel moved.
        if pattern == 255 || pattern <= 0 {
            tiles.push(pa_world::VOID);
            continue;
        }
        let set_index = layout
            .tile_floor_set
            .as_ref()
            .and_then(|t| t.get(i))
            .copied()
            .unwrap_or(0);
        let set_name = layout.floor_sets.as_ref().and_then(|s| s.get(set_index));
        let columns = set_name.and_then(|n| columns_of(n)).filter(|c| *c > 0);
        let Some(columns) = columns else {
            let name = set_name.cloned().unwrap_or_else(|| "(no set named)".to_owned());
            if !unresolved.contains(&name) {
                unresolved.push(name);
            }
            tiles.push(pa_world::VOID);
            continue;
        };
        let swatch = layout.tile_colors.as_ref().and_then(|c| c.get(i).copied().flatten());
        let col = swatch.map_or(0, |s| i64::from(s) + 1);
        tiles.push(((i64::from(pattern) - 1) * columns + col) as i32);
    }
    let migrated = Layout {
        version: 2,
        tiles,
        tile_colors: None,
        ..layout
    };
    // Straight on to v3, so a v1 map does not need two passes.
    let (v3, more) = migrate_images_to_src(migrated, image_src_for);
    unresolved.extend(more);
    (v3, unresolved)
}

/// v2 → v3: each image placement carries the path to its file; one whose file cannot be found is
/// dropped and reported — it drew nothing before either.
fn migrate_images_to_src(mut layout: Layout, image_src_for: &dyn Fn(&str) -> Option<String>) -> (Layout, Vec<String>) {
    let mut unresolved = Vec::new();
    if let Some(images) = layout.images.take() {
        let kept = images
            .into_iter()
            .filter_map(|mut im| {
                if im.src.as_deref().is_some_and(|s| !s.is_empty()) {
                    return Some(im);
                }
                match image_src_for(&im.image_id) {
                    Some(src) if !src.is_empty() => {
                        im.src = Some(src);
                        Some(im)
                    }
                    _ => {
                        unresolved.push(format!("image {}", im.image_id));
                        None
                    }
                }
            })
            .collect();
        layout.images = Some(kept);
    }
    layout.version = 3;
    (layout, unresolved)
}

/// What a store does with a layout it just read (`ZoneMapStore.get`).
#[derive(Clone, Debug, PartialEq)]
pub enum StoredMigration {
    /// Already version 3: use it, write nothing.
    Current(Layout),
    /// Migrated completely: use it and write it back, keeping the row's timestamp (a format bump
    /// is not an edit).
    Migrated(Layout),
    /// Something could not be resolved: use the ORIGINAL and write nothing — a map is recoverable
    /// from its .tmj, a silently emptied row is not obviously broken until someone opens the zone.
    Incomplete { original: Layout, unresolved: Vec<String> },
}

/// `ZoneMapStore.get`'s decision around [`migrate_layout`].
pub fn migrate_stored(
    layout: Layout,
    columns_of: &dyn Fn(&str) -> Option<i64>,
    image_src_for: &dyn Fn(&str) -> Option<String>,
) -> StoredMigration {
    if layout.version == 3 {
        return StoredMigration::Current(layout);
    }
    let original = layout.clone();
    let (migrated, unresolved) = migrate_layout(layout, columns_of, image_src_for);
    if unresolved.is_empty() {
        StoredMigration::Migrated(migrated)
    } else {
        StoredMigration::Incomplete { original, unresolved }
    }
}

/// The ground column counts by set name (`index.ts`: `gridSheets(loadTiledRegistry(…))`).
pub fn ground_columns(registry: &TiledRegistry) -> HashMap<String, i64> {
    grid_sheets(registry)
        .into_iter()
        .map(|s| (s.name, i64::from(s.columns)))
        .collect()
}

/// `imageSrcFor` (`zoneMapStore.ts`): where a v2 image's file is, by the importer's own
/// convention `png/src/images/<id>.<ext>`, checked against the disk — then any file in that
/// directory whose stem matches.
pub fn image_src_for(tiled_dir: &Path, image_id: &str) -> Option<String> {
    for ext in ["png", "PNG", "jpg", "jpeg", "webp"] {
        let rel = format!("png/src/images/{image_id}.{ext}");
        if tiled_dir.join(&rel).exists() {
            return Some(rel);
        }
    }
    let dir = tiled_dir.join("png").join("src").join("images");
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
        .into_iter()
        .find(|f| match f.rsplit_once('.') {
            Some((stem, ext)) if !ext.is_empty() => stem == image_id,
            _ => f == image_id,
        })
        .map(|f| format!("png/src/images/{f}"))
}
