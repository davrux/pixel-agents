//! The Tiled pipeline's store traits over `pixel.db` (pa-api's stores), and the read of a zone's
//! map with the layout migration (`ZoneMapStore.get` in TypeScript).
//!
//! **A migration that cannot be completed is not persisted** (AGENTS.md, "Before you ship"): the
//! original is used as it is and nothing is written — a map is recoverable from its `.tmj`, a
//! silently emptied row is not obviously broken until someone opens the zone.

use std::path::Path;

use pa_api::zone_map_store::ZoneMapStore as ApiMaps;
use pa_api::zone_store::ZoneStore as ApiZones;
use pa_tiled::layout_migrate::{StoredMigration, image_src_for, migrate_stored};
use pa_world::layout::Layout;

use crate::assets::CatalogSet;

/// `pa_tiled::zone_import::ZoneMapStore` over the `layouts` table.
pub struct MapsAdapter<'a>(pub &'a ApiMaps);

impl pa_tiled::zone_import::ZoneMapStore for MapsAdapter<'_> {
    fn has(&self, zone: &str) -> bool {
        self.0.has(zone)
    }
    fn put(&mut self, zone: &str, layout: &Layout, _now_ms: i64) {
        match serde_json::to_value(layout) {
            Ok(v) => {
                if let Err(e) = self.0.put(zone, &v) {
                    bevy::log::error!("store map {zone}: {e}");
                }
            }
            Err(e) => bevy::log::error!("serialize map {zone}: {e}"),
        }
    }
}

/// `pa_tiled::zone_import::ZoneStore` over the `zones` table.
pub struct ZonesAdapter<'a>(pub &'a ApiZones);

impl pa_tiled::zone_import::ZoneStore for ZonesAdapter<'_> {
    fn has(&self, id: &str) -> bool {
        self.0.has(id)
    }
    fn create(&mut self, label: &str, cols: i32, rows: i32, _now_ms: i64) -> String {
        self.0
            .create(label, i64::from(cols), i64::from(rows), None)
            .unwrap_or_default()
    }
    fn set_arrive(&mut self, id: &str, col: i32, row: i32) {
        self.0.edit(id, None, Some((i64::from(col), i64::from(row))));
    }
}

/// The zone's stored map, migrated to version 3 — or `None` when it has none (or the row does
/// not parse as a layout at all).
pub fn load_zone_map(maps: &ApiMaps, zone: &str, assets: &CatalogSet, repo: &Path) -> Option<Layout> {
    let raw = maps.get(zone)?;
    let layout: Layout = match serde_json::from_value(raw) {
        Ok(l) => l,
        Err(e) => {
            bevy::log::warn!("[zone {zone}] the stored map does not parse ({e}) — serving an empty field");
            return None;
        }
    };
    let tiled_dir = repo.join("assets/tiled");
    let columns = |name: &str| assets.ground_columns.get(name).copied();
    let src = |id: &str| image_src_for(&tiled_dir, id);
    match migrate_stored(layout, &columns, &src) {
        StoredMigration::Current(l) => Some(l),
        StoredMigration::Migrated(l) => {
            if let Ok(v) = serde_json::to_value(&l)
                && let Err(e) = maps.put(zone, &v)
            {
                bevy::log::warn!("[zone {zone}] migrated map not written back: {e}");
            }
            Some(l)
        }
        StoredMigration::Incomplete { original, unresolved } => {
            bevy::log::warn!(
                "[zone {zone}] layout migration incomplete ({} unresolved: {}) — using it unmigrated, NOT persisting",
                unresolved.len(),
                unresolved.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
            );
            Some(original)
        }
    }
}
