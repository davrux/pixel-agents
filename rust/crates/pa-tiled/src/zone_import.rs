//! Import a `.tmj` and make it a zone's map — port of `server/src/tiled/zoneImport.ts`.
//!
//! The stores are abstractions here ([`ZoneMapStore`], [`ZoneStore`]) so the server can back them
//! with `pixel.db` and the tests with memory. What the TypeScript did with the file system — read
//! a pushed map's pictures, write the ones the server lacks — takes the `assets/tiled` directory
//! as a parameter.

use std::collections::HashMap;
use std::path::Path;

use pa_world::catalog::Catalog;
use pa_world::layout::{Action, Layout};
use serde_json::Value;

use crate::layout_sanitize::sanitize_layout_value;
use crate::map_bridge::{ImportedImage, import_tmj_to_layout_with};
use crate::tiled_registry::TiledRegistry;

/// A `zones/*.tmj` carrying this suffix is a scratch copy and is never imported.
pub const NO_IMPORT_SUFFIX: &str = "-noimport";

/// One map per zone, keyed by zone id (`ZoneMapStore`).
pub trait ZoneMapStore {
    fn has(&self, zone: &str) -> bool;
    /// Replace the zone's map.
    fn put(&mut self, zone: &str, layout: &Layout, now_ms: i64);
}

/// The zones themselves (`ZoneStore`), as much of it as an import touches.
pub trait ZoneStore {
    fn has(&self, id: &str) -> bool;
    /// Create a zone from a label; returns the id it got (its slug).
    fn create(&mut self, label: &str, cols: i32, rows: i32, now_ms: i64) -> String;
    /// `zones.edit(id, { arrive })`: where players arrive. A no-op for a zone that does not exist.
    fn set_arrive(&mut self, id: &str, col: i32, row: i32);
}

#[derive(Clone, Debug, PartialEq)]
pub struct ZoneImportResult {
    pub cols: i32,
    pub rows: i32,
    pub furniture_count: usize,
    pub image_count: usize,
    /// Placements whose tile could not be resolved: the map was authored against different
    /// tilesets than this server has. Reported, not thrown, so a mostly-fine map still lands.
    pub unresolved_count: usize,
    /// What the import wanted the mapper to know (returned, because the console is not where a
    /// pusher looks).
    pub notices: Vec<String>,
    /// Log lines the TypeScript printed (pictures written, a zone id that could not be created).
    pub log: Vec<String>,
}

/// `isNoImportMap`: keyed on the FILENAME, not the map's `mapName` — a scratch copy is made by
/// duplicating a real map and arrives carrying that map's name.
pub fn is_no_import_map(filename: &str) -> bool {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stem = base.strip_suffix(".tmj").unwrap_or(base);
    stem.to_lowercase().ends_with(NO_IMPORT_SUFFIX)
}

/// `readMapName`: the map's own `mapName` property, if it is a non-empty string.
pub fn read_map_name(tmj: &Value) -> Option<String> {
    tmj.get("properties")
        .and_then(Value::as_array)?
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some("mapName"))
        .and_then(|p| p.get("value"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// `resolveZoneId`: the map's `mapName`, falling back to the filename, LOWERCASED — a zone lookup
/// is case-sensitive, and "UPONU" would otherwise create a near-duplicate of "uponu".
pub fn resolve_zone_id(tmj: &Value, filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    read_map_name(tmj)
        .unwrap_or_else(|| base.strip_suffix(".tmj").unwrap_or(base).to_owned())
        .to_lowercase()
}

/// `importZoneTmjFile`: read, refuse a scratch copy, import.
#[allow(clippy::too_many_arguments)]
pub fn import_zone_tmj_file(
    tmj_path: &Path,
    registry: &TiledRegistry,
    catalog: &Catalog,
    tiled_dir: &Path,
    zone_id: &str,
    maps: &mut dyn ZoneMapStore,
    zones: &mut dyn ZoneStore,
    now_ms: i64,
) -> Result<ZoneImportResult, String> {
    let name = tmj_path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Enforced in the one place every import funnels through, so no caller can forget it.
    if is_no_import_map(&name) {
        return Err(format!(
            "{name} carries the {NO_IMPORT_SUFFIX} suffix and is never imported"
        ));
    }
    let text = std::fs::read_to_string(tmj_path).map_err(|e| format!("{}: {e}", tmj_path.display()))?;
    let tmj: Value = serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))?;
    import_zone_tmj(&tmj, registry, catalog, tiled_dir, zone_id, maps, zones, None, now_ms)
}

/// `importZoneTmj`: import an already-parsed map (from disk or from a push) and store it.
///
/// `extra_files` are the pictures a push carried, by path under `assets/tiled`; anything not
/// supplied is read from `tiled_dir`. Pictures the server does not have yet are written there.
#[allow(clippy::too_many_arguments)]
pub fn import_zone_tmj(
    tmj: &Value,
    registry: &TiledRegistry,
    catalog: &Catalog,
    tiled_dir: &Path,
    zone_id: &str,
    maps: &mut dyn ZoneMapStore,
    zones: &mut dyn ZoneStore,
    extra_files: Option<&HashMap<String, Vec<u8>>>,
    now_ms: i64,
) -> Result<ZoneImportResult, String> {
    let mut read = |rel: &str| -> Option<Vec<u8>> {
        if let Some(b) = extra_files.and_then(|f| f.get(rel)) {
            return Some(b.clone());
        }
        std::fs::read(tiled_dir.join(rel)).ok()
    };
    let imported = import_tmj_to_layout_with(tmj, registry, catalog, &mut read, &mut crate::map_bridge::generate_uid);
    let mut log = write_missing_images(tiled_dir, &imported.images);
    let layout = finish_import(imported.layout);
    ensure_zone_exists(zones, zone_id, layout.cols, layout.rows, now_ms, &mut log);
    maps.put(zone_id, &layout, now_ms);
    // Where players arrive: the first spawnPoint found, tile actions before furniture.
    if let Some((col, row)) = spawn_point_tile(&layout) {
        zones.set_arrive(zone_id, col, row);
    }
    Ok(ZoneImportResult {
        cols: layout.cols,
        rows: layout.rows,
        furniture_count: layout.furniture.len(),
        image_count: imported.images.len(),
        unresolved_count: layout.furniture.iter().filter(|f| f.id.is_empty()).count(),
        notices: imported.notices,
        log,
    })
}

/// The persisted form of an imported layout: the serializer round trip, then the same content
/// checks as a live save (a hand-edited .tmj is no more trusted than a patched client).
pub fn finish_import(layout: Layout) -> Layout {
    let mut v = serde_json::to_value(&layout).expect("a Layout always serializes");
    if let Value::Object(map) = &mut v {
        sanitize_layout_value(map);
    }
    serde_json::from_value(v).expect("sanitizing only removes or clamps typed fields")
}

/// Write each picture a push brought that `tiled_dir` does not have yet. Nothing goes into the
/// database: the layout points at the file, and the client fetches it like any sheet. Returns
/// the log lines (a failed write is a warning, not a failed import).
///
/// `src` came out of the importer, i.e. from a tileset or the `png/src/images/<id>.png`
/// convention; a path that would leave `tiled_dir` is refused here all the same.
pub fn write_missing_images(tiled_dir: &Path, images: &[ImportedImage]) -> Vec<String> {
    let mut log = Vec::new();
    for img in images {
        if img.src.split(['/', '\\']).any(|seg| seg == "..") || Path::new(&img.src).is_absolute() {
            log.push(format!(
                "[zone-import] could not write {}: path leaves assets/tiled",
                img.src
            ));
            continue;
        }
        let target = tiled_dir.join(&img.src);
        if target.exists() {
            continue;
        }
        let written = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&target, &img.bytes));
        match written {
            Ok(()) => log.push(format!(
                "[zone-import] wrote {} ({} bytes) — image {} came with the push",
                img.src,
                img.bytes.len(),
                img.image_id
            )),
            Err(e) => log.push(format!("[zone-import] could not write {}: {e}", img.src)),
        }
    }
    log
}

/// `ensureZoneExists`: create the zone a map was imported for, sized from that map, unless it
/// exists. An id the store would slug differently is logged, not thrown: the map is saved either
/// way, just not reachable under this id.
pub fn ensure_zone_exists(
    zones: &mut dyn ZoneStore,
    zone_id: &str,
    cols: i32,
    rows: i32,
    now_ms: i64,
    log: &mut Vec<String>,
) {
    if zones.has(zone_id) {
        return;
    }
    let created = zones.create(zone_id, cols, rows, now_ms);
    if created != zone_id {
        log.push(format!(
            "[tiled-import] \"{zone_id}\" isn't usable as a zone id as-is (got \"{created}\" back) — layout imported, but no zone was created for it."
        ));
    }
}

/// `spawnPointTile`: tile actions win over furniture, the first one found within each; only a
/// placement's OWN action counts, never its catalog default — "players arrive here" is a statement
/// about this map, not about a kind of furniture.
pub fn spawn_point_tile(layout: &Layout) -> Option<(i32, i32)> {
    let cols = layout.cols.max(1);
    if let Some(i) = layout
        .tile_actions()
        .iter()
        .position(|a| matches!(a, Some(Action::SpawnPoint)))
    {
        return Some((i as i32 % cols, i as i32 / cols));
    }
    layout
        .furniture
        .iter()
        .find(|f| matches!(f.action, Some(Action::SpawnPoint)))
        .map(|f| (f.col, f.row))
}

/// What `import_all_zones` did with one file.
#[derive(Clone, Debug, PartialEq)]
pub enum BatchOutcome {
    /// A `-noimport` scratch copy, reported as skipped rather than as an error.
    Skipped,
    Imported {
        zone_id: String,
        result: ZoneImportResult,
    },
    Failed {
        zone_id: String,
        error: String,
    },
}

/// The core of `scripts/tiled-import.sh` (`tiled-import-all-zones.mts`): import EVERY
/// `zones/*.tmj` into its zone, replacing what is there — the offline counterpart of pushing, and
/// unlike seeding it overwrites. Files in name order; the zone id is `resolve_zone_id`'s.
pub fn import_all_zones(
    tiled_dir: &Path,
    registry: &TiledRegistry,
    catalog: &Catalog,
    maps: &mut dyn ZoneMapStore,
    zones: &mut dyn ZoneStore,
    now_ms: i64,
) -> Result<Vec<(String, BatchOutcome)>, String> {
    let dir = tiled_dir.join("zones");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .map_err(|e| format!("No .tmj files found in {}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".tmj"))
        .collect();
    files.sort();
    if files.iter().all(|f| is_no_import_map(f)) {
        return Err(format!("No .tmj files found in {}.", dir.display()));
    }
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        if is_no_import_map(&file) {
            out.push((file, BatchOutcome::Skipped));
            continue;
        }
        let path = dir.join(&file);
        let zone_id = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|tmj| resolve_zone_id(&tmj, &file))
            .unwrap_or_else(|| resolve_zone_id(&Value::Null, &file));
        let outcome = match import_zone_tmj_file(&path, registry, catalog, tiled_dir, &zone_id, maps, zones, now_ms) {
            Ok(result) => BatchOutcome::Imported { zone_id, result },
            Err(error) => BatchOutcome::Failed { zone_id, error },
        };
        out.push((file, outcome));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scratch_maps_and_zone_ids() {
        assert!(is_no_import_map("zones/uponu-noimport.tmj"));
        assert!(is_no_import_map("UPONU-NoImport.tmj"));
        assert!(!is_no_import_map("uponu.tmj"));
        let tmj = json!({"properties":[{"name":"mapName","type":"string","value":"UPONU"}]});
        assert_eq!(resolve_zone_id(&tmj, "x.tmj"), "uponu");
        assert_eq!(resolve_zone_id(&json!({}), "dir/Raceway.tmj"), "raceway");
    }
}
