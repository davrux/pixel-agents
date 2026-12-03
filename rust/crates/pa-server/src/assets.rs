//! The furniture catalogs, built from the Tiled tilesets: the engine's (`pa_sim::FurnitureCatalog`,
//! what blocks and what seats), the client's (`pa_world::catalog::Catalog`, what to draw, packed
//! once for `CatalogLoaded`), and the ground-column table a stored v1/v2 layout migrates with.
//!
//! One set, shared between the HTTP side (a zone push imports against it, an asset push rebuilds
//! it) and the world (which hands the engine half to every zone). A rebuild swaps the whole set
//! and announces `AssetChanged { furniture }` on the bus, which is how every live zone learns of
//! it — the same path a tileset saved in Tiled takes (`watch_tilesets`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use pa_sim::FurnitureCatalog;
use pa_tiled::TiledRegistry;
use pa_world::catalog::Catalog;

/// Everything derived from the tilesets, built together so the halves cannot disagree.
pub struct CatalogSet {
    pub sim: Arc<FurnitureCatalog>,
    pub client: Catalog,
    /// `CatalogLoaded.catalog`: the client catalog, deflated JSON — packed once per build.
    pub packed: Arc<Vec<u8>>,
    /// Ground column count per grid sheet (for migrating a v1 layout).
    pub ground_columns: HashMap<String, i64>,
}

impl CatalogSet {
    /// Read `<repo>/assets/tiled/*.tsj` and the atlas manifest. A tileset that does not parse is
    /// skipped and reported — one broken file must not take the world's art with it.
    pub fn build(repo: &Path) -> CatalogSet {
        let dir = repo.join("assets/tiled");
        let files = read_tilesets(&dir);
        let atlas = std::fs::read_to_string(dir.join(pa_tiled::furniture_atlas::ATLAS_MANIFEST_REL)).ok();
        let (mut client, warnings) = Catalog::from_tilesets(&files, atlas.as_deref());
        for w in &warnings {
            bevy::log::warn!("catalog: {w}");
        }
        let (sim, warnings) = FurnitureCatalog::from_tilesets(&files);
        for w in &warnings {
            bevy::log::warn!("furniture catalog: {w}");
        }
        // The client draws on-states and resolves click actions and TV glass from the tile's own
        // defaults, which only the engine's catalog reads from the tilesets.
        for (id, e) in client.entries.iter_mut() {
            if let Some(se) = sim.get(id) {
                e.on_state = se.on_state.clone();
                e.action = se.action.clone();
                e.pet_can_sit_on = se.pet_can_sit_on;
            }
        }
        let ground_columns = TiledRegistry::from_files(&files)
            .map(|r| pa_tiled::layout_migrate::ground_columns(&r))
            .unwrap_or_default();
        let packed = Arc::new(pa_world::pack(&serde_json::to_vec(&client).unwrap_or_default()));
        CatalogSet {
            sim: Arc::new(sim),
            client,
            packed,
            ground_columns,
        }
    }
}

/// `(file name, text)` of every tileset, sorted by name.
fn read_tilesets(dir: &Path) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "tsj")
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                files.push((e.file_name().to_string_lossy().into_owned(), text));
            }
        }
    }
    files.sort();
    files
}

/// The current set, swapped wholesale on a rebuild.
#[derive(Clone)]
pub struct SharedAssets {
    repo: PathBuf,
    current: Arc<RwLock<Arc<CatalogSet>>>,
}

impl SharedAssets {
    pub fn new(repo: &Path) -> SharedAssets {
        SharedAssets {
            repo: repo.to_owned(),
            current: Arc::new(RwLock::new(Arc::new(CatalogSet::build(repo)))),
        }
    }

    pub fn get(&self) -> Arc<CatalogSet> {
        self.current.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Re-bake the atlas if its sources changed, rebuild the catalogs and swap them in. The
    /// caller announces the change on the bus.
    pub fn rebuild(&self) -> usize {
        let (baked, why) = pa_tiled::furniture_atlas::ensure_furniture_atlas(&self.repo);
        if baked {
            bevy::log::info!("furniture atlas re-baked: {why}");
        }
        let set = Arc::new(CatalogSet::build(&self.repo));
        let n = set.sim.len();
        *self.current.write().unwrap_or_else(|p| p.into_inner()) = set;
        n
    }

    /// The newest modification time among the tilesets — what the watcher compares.
    pub fn tilesets_stamp(&self) -> Option<SystemTime> {
        let dir = self.repo.join("assets/tiled");
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "tsj"))
            .filter_map(|e| e.metadata().ok()?.modified().ok())
            .max()
    }
}
