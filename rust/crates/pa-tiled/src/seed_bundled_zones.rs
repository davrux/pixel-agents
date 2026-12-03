//! Install the zone maps that ship with the build — but only where a zone has none. Port of
//! `server/src/tiled/seedBundledZones.ts`.
//!
//! **Seeding never overwrites.** A push is an authored, deliberate act against THAT deployment,
//! and a release may not undo one; which is also why this cannot become "sync the maps on every
//! start". The zone id is `resolve_zone_id`'s, the same rule the push and the CLI use, and scratch
//! copies are skipped as everywhere else. A broken bundled map is a content bug, never a reason
//! not to boot: it is reported and the zone stays empty.

use std::path::Path;

use pa_world::catalog::Catalog;
use serde_json::Value;

use crate::tiled_registry::TiledRegistry;
use crate::zone_import::{ZoneMapStore, ZoneStore, import_zone_tmj_file, is_no_import_map, resolve_zone_id};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeedResult {
    pub seeded: Vec<String>,
    pub kept: Vec<String>,
    /// `could not seed <file>: <reason>` per map that failed.
    pub warnings: Vec<String>,
}

/// `seedBundledZoneMaps` over `<assets_root>/assets/tiled/zones`. The registry is loaded once,
/// and only when there is something to seed.
pub fn seed_bundled_zone_maps(
    assets_root: &Path,
    catalog: &Catalog,
    maps: &mut dyn ZoneMapStore,
    zones: &mut dyn ZoneStore,
    now_ms: i64,
) -> SeedResult {
    let tiled_dir = assets_root.join("assets").join("tiled");
    let dir = tiled_dir.join("zones");
    let mut result = SeedResult::default();
    let Ok(rd) = std::fs::read_dir(&dir) else { return result };
    let mut files: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".tmj") && !is_no_import_map(f))
        .collect();
    files.sort();

    let mut registry: Option<TiledRegistry> = None;
    for file in files {
        let full = dir.join(&file);
        // Unreadable or not JSON: a broken file must not stop the server.
        let Some(tmj) = std::fs::read_to_string(&full)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        let zone_id = resolve_zone_id(&tmj, &file);
        if maps.has(&zone_id) {
            result.kept.push(zone_id);
            continue;
        }
        if registry.is_none() {
            match TiledRegistry::load_dir(&tiled_dir) {
                Ok(r) => registry = Some(r),
                Err(e) => {
                    result.warnings.push(format!("could not seed {file}: {e}"));
                    continue;
                }
            }
        }
        let reg = registry.as_ref().expect("loaded above");
        match import_zone_tmj_file(&full, reg, catalog, &tiled_dir, &zone_id, maps, zones, now_ms) {
            Ok(_) => result.seeded.push(zone_id),
            Err(e) => result.warnings.push(format!("could not seed {file}: {e}")),
        }
    }
    result
}
