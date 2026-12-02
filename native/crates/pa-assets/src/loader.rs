//! The loading phase (`OfficeScene.runLoadingPhase`, `client/src/net/tiledSheets.ts`): RENDER-08,
//! RENDER-09, RENDER-10, RENDER-13, HTTP-21, HTTP-22, HTTP-39, HTTP-44, SCENE-01, UI-23, EDITORS-53.
//!
//! ```text
//! start in parallel   furniture atlas (sets.json, manifest, image), 7 effect sheets, 8 vehicle sheets
//! wait                catalog && layout && characters, or the 15 s deadline   (websocket waits only)
//! await               the atlas (registered if it loaded), the effects, the vehicles
//! tilesets            only the sets the layout names that are not registered: ONE batch
//! ref images          unless the deadline fired: every image the placements and decals draw from
//! done                the caller builds the statics once and wakes the loop
//! ```
//!
//! Rules that are decisions rather than details:
//!
//! * The 15 s deadline bounds the websocket waits and nothing else. Each HTTP request has a
//!   timeout of its own (DEV-03), so one stalled response ends as a failure instead of keeping the
//!   overlay up for ever.
//! * Nothing in the phase fails: a failed atlas, sheet, tileset or image leaves the world with
//!   what arrived, and the live paths fill the rest in. No resource class retries on a timer; every
//!   retry is driven by a later event (HTTP-44).
//! * A tileset batch is all-or-nothing: one failed fetch registers none of it, and the names stay
//!   unregistered for the next layout to ask again.
//! * `sets.json` is fetched once however many callers want it and a failure is not remembered.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::FutureExt as _;
use futures_util::future::{BoxFuture, Shared};
use pa_media::RgbaImage;
use pa_net::Http;
use pa_shared::layout::{OfficeLayout, default_layout, entry_for, resolve_on_state};

use crate::bridge::SharedWaits;
use crate::fetch::{CachePolicy, FetchConfig, fetch_image_png, fetch_json};
use crate::sets::{
    AtlasManifest, SetsJson, TILED_PREFIX, named_sets, parse_manifest, parse_sets_json,
};
use crate::store::{ArtNet, ArtStore, LoadedTileset, effect_sheet_id, vehicle_sheet_id};
use crate::{AssetError, FETCH_TIMEOUT, LOADING_DEADLINE};

/// What finished the loading phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadOutcome {
    /// Every channel arrived.
    Complete,
    /// The deadline passed; partial world (named channels missing).
    Deadline(Vec<&'static str>),
}

/// What the loading overlay shows (`OfficeScene.runLoadingPhase`, SCENE-01 3.21): a status line and
/// a step advancing. Five steps are known up front and a sixth ([`FetchingMapArt`](Self::FetchingMapArt))
/// is announced once the map is known and the phase did not time out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadStep {
    /// Status `fetching art`: the atlas, effects and vehicles are on their way.
    FetchingArt,
    /// Status `waiting for the world`.
    WaitingForTheWorld,
    /// Step `furniture atlas`: the atlas fetch settled (loaded or not).
    Atlas,
    /// Step `catalog`.
    Catalog,
    /// Step `map`.
    Map,
    /// Step `characters`.
    Characters,
    /// Step `tilesets`: the named tilesets are fetched (or the deadline passed first).
    Tilesets,
    /// Status `fetching the art this map uses`, and the overlay expects one more step.
    FetchingMapArt,
    /// Step `<n> image(s)`, or `nothing left to fetch` for 0: the ref images are fetched.
    Images(usize),
}

impl LoadStep {
    /// The overlay's text: the status line for [`FetchingArt`](Self::FetchingArt),
    /// [`WaitingForTheWorld`](Self::WaitingForTheWorld) and [`FetchingMapArt`](Self::FetchingMapArt),
    /// the step label for the rest.
    pub fn text(&self) -> String {
        match self {
            Self::FetchingArt => "fetching art".into(),
            Self::WaitingForTheWorld => "waiting for the world".into(),
            Self::Atlas => "furniture atlas".into(),
            Self::Catalog => "catalog".into(),
            Self::Map => "map".into(),
            Self::Characters => "characters".into(),
            Self::Tilesets => "tilesets".into(),
            Self::FetchingMapArt => "fetching the art this map uses".into(),
            Self::Images(0) => "nothing left to fetch".into(),
            Self::Images(1) => "1 image".into(),
            Self::Images(n) => format!("{n} images"),
        }
    }

    /// Whether this is a status line rather than a finished step.
    pub fn is_status(&self) -> bool {
        matches!(
            self,
            Self::FetchingArt | Self::WaitingForTheWorld | Self::FetchingMapArt
        )
    }
}

/// Told about every [`LoadStep`], from any thread.
pub type LoadProgress = Arc<dyn Fn(LoadStep) + Send + Sync>;

/// Settings of the phase.
#[derive(Clone)]
pub struct LoaderConfig {
    /// Deadline of the websocket waits (15 s).
    pub deadline: Duration,
    /// Per-request timeout and the disk cache.
    pub fetch: FetchConfig,
    /// Where the overlay's steps go.
    pub progress: Option<LoadProgress>,
}

impl std::fmt::Debug for LoaderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoaderConfig")
            .field("deadline", &self.deadline)
            .field("fetch", &self.fetch)
            .field("progress", &self.progress.is_some())
            .finish()
    }
}

impl Default for LoaderConfig {
    fn default() -> Self {
        Self {
            deadline: LOADING_DEADLINE,
            fetch: FetchConfig {
                timeout: FETCH_TIMEOUT,
                cache: None,
            },
            progress: None,
        }
    }
}

type SharedSets = Shared<BoxFuture<'static, Result<Arc<SetsJson>, String>>>;

#[derive(Default)]
struct SetsSlot {
    generation: u64,
    fut: Option<SharedSets>,
}

/// `sets.json`, fetched once and shared: the atlas loader and the tileset loader both need it.
/// A failed fetch is not remembered (`setsPromise = null`), so a later call tries again.
#[derive(Default)]
pub struct SetsCell {
    slot: Mutex<SetsSlot>,
}

impl SetsCell {
    /// The parsed `sets.json`, one request however many callers ask at once.
    pub async fn get(&self, http: &Http, cfg: &FetchConfig) -> Result<Arc<SetsJson>, AssetError> {
        let (fut, generation) = {
            let mut s = self
                .slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if s.fut.is_none() {
                s.generation += 1;
                let (http, cfg) = (http.clone(), cfg.clone());
                s.fut = Some(
                    async move {
                        fetch_json(
                            &http,
                            &format!("{TILED_PREFIX}sets.json"),
                            CachePolicy::Bypass,
                            &cfg,
                        )
                        .await
                        .map(|v| Arc::new(parse_sets_json(&v)))
                        .map_err(|e| e.to_string())
                    }
                    .boxed()
                    .shared(),
                );
            }
            (s.fut.clone().expect("set above"), s.generation)
        };
        match fut.await {
            Ok(sets) => Ok(sets),
            Err(reason) => {
                let mut s = self
                    .slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if s.generation == generation {
                    s.fut = None;
                }
                Err(AssetError::Sets(reason))
            }
        }
    }

    /// Forgets the cached answer (a new visit).
    pub fn clear(&self) {
        let mut s = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.fut = None;
    }
}

/// `loadFurnitureAtlas()`: `sets.json` → the manifest (`sets.atlas || DEFAULT`) → the image; the
/// image must be exactly the manifest's size, else the atlas is rejected. The manifest and the
/// image are revalidated, not cached blind.
pub async fn load_furniture_atlas(
    http: &Http,
    sets: &SetsCell,
    cfg: &FetchConfig,
) -> Result<(RgbaImage, AtlasManifest), AssetError> {
    load_furniture_atlas_png(http, sets, cfg)
        .await
        .map(|(i, m, _)| (i, m))
}

/// [`load_furniture_atlas`] that also returns the PNG bytes, for
/// [`ArtStore::register_atlas_png`].
pub async fn load_furniture_atlas_png(
    http: &Http,
    sets: &SetsCell,
    cfg: &FetchConfig,
) -> Result<(RgbaImage, AtlasManifest, Arc<[u8]>), AssetError> {
    let s = sets.get(http, cfg).await?;
    let manifest_path = format!("{TILED_PREFIX}{}", s.atlas_manifest_path());
    let manifest =
        parse_manifest(&fetch_json(http, &manifest_path, CachePolicy::Revalidate, cfg).await?)?;
    let (image, png) = fetch_image_png(
        http,
        &format!("{TILED_PREFIX}{}", manifest.image),
        CachePolicy::Revalidate,
        cfg,
    )
    .await?;
    if image.width != manifest.width || image.height != manifest.height {
        return Err(AssetError::AtlasMismatch {
            got_w: image.width,
            got_h: image.height,
            want_w: manifest.width,
            want_h: manifest.height,
        });
    }
    Ok((image, manifest, png))
}

/// `loadEffectSheets()`: `GET /art/effect/<id>` for every effect, in parallel, registered as
/// `fx:<id>`. A failure is logged and that effect has no art. Returns how many arrived.
pub async fn load_effect_sheets(http: &Http, store: &ArtStore, cfg: &FetchConfig) -> usize {
    let jobs = pa_shared::warp::EFFECT_SHEETS.iter().map(|s| async move {
        let path = format!("/art/effect/{}", s.id);
        match fetch_image_png(http, &path, CachePolicy::Revalidate, cfg).await {
            Ok((img, png)) => {
                store.register_sheet_png(
                    &effect_sheet_id(s.id),
                    img,
                    s.frame_w,
                    s.frame_h,
                    None,
                    png,
                );
                true
            }
            Err(e) => {
                tracing::warn!(target: "pa_assets", "[effects] could not load {}: {e}", s.id);
                false
            }
        }
    });
    futures_util::future::join_all(jobs)
        .await
        .into_iter()
        .filter(|ok| *ok)
        .count()
}

/// `loadVehicleSheets()`: the same for `GET /art/vehicle/<id>`, registered as `veh:<id>`.
pub async fn load_vehicle_sheets(http: &Http, store: &ArtStore, cfg: &FetchConfig) -> usize {
    let jobs = pa_shared::race::VEHICLE_ART.iter().map(|s| async move {
        let path = format!("/art/vehicle/{}", s.id);
        match fetch_image_png(http, &path, CachePolicy::Revalidate, cfg).await {
            Ok((img, png)) => {
                store.register_sheet_png(&vehicle_sheet_id(s.id), img, s.w, s.h, None, png);
                true
            }
            Err(e) => {
                tracing::warn!(target: "pa_assets", "[vehicles] could not load {}: {e}", s.id);
                false
            }
        }
    });
    futures_util::future::join_all(jobs)
        .await
        .into_iter()
        .filter(|ok| *ok)
        .count()
}

/// `loadTiledSheets(wanted)`: fetches the named sets that `sets.json` has, all in parallel, and
/// returns them with their grids (`rows = round((h - 2*margin + spacing) / (tileH + spacing))`).
/// ALL-OR-NOTHING: if `sets.json` or any one sheet fails, the batch is empty and the failure is
/// logged. A name `sets.json` lacks is warned about and skipped.
pub async fn load_tilesets(
    http: &Http,
    sets: &SetsCell,
    wanted: &[String],
    cfg: &FetchConfig,
) -> Vec<LoadedTileset> {
    load_tilesets_png(http, sets, wanted, cfg)
        .await
        .into_iter()
        .map(|(t, _)| t)
        .collect()
}

/// [`load_tilesets`] that also returns each sheet's PNG bytes, for
/// [`ArtStore::register_tilesets_png`].
pub async fn load_tilesets_png(
    http: &Http,
    sets: &SetsCell,
    wanted: &[String],
    cfg: &FetchConfig,
) -> Vec<(LoadedTileset, Arc<[u8]>)> {
    let sets = match sets.get(http, cfg).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(target: "pa_assets", "[tiledSheets] failed to load the tileset sheets: {e}");
            return Vec::new();
        }
    };
    let want: HashSet<&str> = wanted.iter().map(String::as_str).collect();
    let missing: Vec<&str> = wanted
        .iter()
        .map(String::as_str)
        .filter(|n| !sets.entries.iter().any(|e| e.name == *n))
        .collect();
    if !missing.is_empty() {
        tracing::warn!(
            target: "pa_assets",
            "[tiledSheets] this build has no tileset named {} - those cells stay blank",
            missing.join(", ")
        );
    }
    let entries: Vec<_> = sets
        .entries
        .iter()
        .filter(|e| want.contains(e.name.as_str()))
        .collect();
    let paths: Vec<String> = entries
        .iter()
        .map(|e| format!("{TILED_PREFIX}{}", e.img))
        .collect();
    let results = futures_util::future::join_all(
        paths
            .iter()
            .map(|p| fetch_image_png(http, p, CachePolicy::Revalidate, cfg)),
    )
    .await;
    let mut out = Vec::with_capacity(entries.len());
    for (e, r) in entries.iter().zip(results) {
        match r {
            Ok((image, png)) => out.push((
                LoadedTileset {
                    name: e.name.clone(),
                    path: e.img.clone(),
                    grid: e.grid(image.height),
                    image,
                },
                png,
            )),
            Err(err) => {
                tracing::warn!(target: "pa_assets", "[tiledSheets] failed to load the tileset sheets: {err}");
                return Vec::new();
            }
        }
    }
    out
}

/// `OfficeScene.loadSheetsFor(layout)`: fetches and registers the sets the layout names
/// (`floorSets` then `wallSets`) that are not registered yet, as one batch. True when anything
/// new was registered. A pushed map that names a set nobody fetched takes this path.
pub async fn load_sheets_for(
    http: &Http,
    store: &ArtStore,
    layout: &OfficeLayout,
    cfg: &FetchConfig,
) -> bool {
    let missing: Vec<String> = named_sets(layout)
        .into_iter()
        .filter(|n| !store.has_tileset(n))
        .collect();
    if missing.is_empty() {
        return false;
    }
    let sheets = load_tilesets_png(http, &store.sets(), &missing, cfg).await;
    store.register_tilesets_png(sheets) > 0
}

/// Every id the placements and decals of a layout draw from: each furniture id, the id it turns
/// into when switched on (when it differs: the map names only the off state, and a monitor lighting
/// up must not wait for a fetch), and each decal id.
pub fn ids_to_prefetch(layout: &OfficeLayout, catalog: &pa_shared::layout::Catalog) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |id: &str| {
        if seen.insert(id.to_owned()) {
            ids.push(id.to_owned());
        }
    };
    for f in &layout.furniture {
        push(&f.id);
        let entry = entry_for(catalog, f);
        let on = resolve_on_state(f, entry.as_deref());
        if on != f.id {
            push(on);
        }
    }
    for d in layout.decals.iter().flatten() {
        push(&d.id);
    }
    ids
}

/// Aborts a task when dropped, so cancelling the phase does not leave its fetches running.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The loading-phase machine (HTTP-39 order).
pub struct Loader;

impl Loader {
    /// Runs the phase with the default settings: baked atlas, effect and vehicle sheets (started
    /// at once), both messages and the characters (15 s), then only the named tilesets and ref
    /// images. `waits` is written by the message path ([`crate::AssetBridge`]) as messages arrive.
    ///
    /// Start it at the moment the session starts connecting: the deadline covers the connect and
    /// the join too, as the TS's does. When it returns the caller builds the statics once and wakes
    /// the loop; [`ArtStore::loading_done`] is then true and the live paths are open.
    pub async fn run(http: &Http, store: &ArtStore, waits: SharedWaits) -> LoadOutcome {
        Self::run_with(http, store, waits, LoaderConfig::default()).await
    }

    /// [`run`](Self::run) with explicit settings.
    pub async fn run_with(
        http: &Http,
        store: &ArtStore,
        waits: SharedWaits,
        cfg: LoaderConfig,
    ) -> LoadOutcome {
        let handle = tokio::runtime::Handle::current();
        store.attach_if_absent(|| ArtNet {
            http: http.clone(),
            handle: handle.clone(),
            cfg: cfg.fetch.clone(),
            notify: Arc::new(|_| {}),
        });
        store.set_loading_done(false);
        let sets = store.sets();
        let say = {
            let progress = cfg.progress.clone();
            move |step: LoadStep| {
                if let Some(p) = &progress {
                    p(step);
                }
            }
        };
        say(LoadStep::FetchingArt);

        // Started now, awaited below: they overlap the wait for the world.
        let mut atlas = AbortOnDrop(handle.spawn({
            let (http, fetch, sets, progress) = (
                http.clone(),
                cfg.fetch.clone(),
                sets.clone(),
                cfg.progress.clone(),
            );
            async move {
                let r = load_furniture_atlas_png(&http, &sets, &fetch).await;
                if let Some(p) = &progress {
                    p(LoadStep::Atlas);
                }
                r
            }
        }));
        let mut effects = AbortOnDrop(handle.spawn({
            let (http, cfg, store) = (http.clone(), cfg.fetch.clone(), store.clone());
            async move { load_effect_sheets(&http, &store, &cfg).await }
        }));
        let mut vehicles = AbortOnDrop(handle.spawn({
            let (http, cfg, store) = (http.clone(), cfg.fetch.clone(), store.clone());
            async move { load_vehicle_sheets(&http, &store, &cfg).await }
        }));

        say(LoadStep::WaitingForTheWorld);
        let ready = waits
            .wait_ready_reporting(cfg.deadline, |name| {
                say(match name {
                    "catalog" => LoadStep::Catalog,
                    "map" => LoadStep::Map,
                    _ => LoadStep::Characters,
                });
            })
            .await;

        match (&mut atlas.0).await {
            Ok(Ok((image, manifest, png))) => store.register_atlas_png(image, manifest, png),
            Ok(Err(e)) => tracing::warn!(
                target: "pa_assets",
                "[tiledSheets] no furniture atlas, art comes from the ref images: {e}"
            ),
            Err(e) => {
                tracing::warn!(target: "pa_assets", "[tiledSheets] the atlas task stopped: {e}")
            }
        }
        let _ = (&mut effects.0).await;
        let _ = (&mut vehicles.0).await;

        // Sheets AFTER the map, because the map says which are needed.
        let layout = waits
            .with(|w| w.layout.clone())
            .unwrap_or_else(default_layout);
        load_sheets_for(http, store, &layout, &cfg.fetch).await;
        say(LoadStep::Tilesets);

        let outcome = if ready {
            let ids = waits.with(|w| {
                w.catalog
                    .as_ref()
                    .map(|c| ids_to_prefetch(&layout, c))
                    .unwrap_or_default()
            });
            say(LoadStep::FetchingMapArt);
            if let Some(net) = store.net() {
                let (images, failed) = store
                    .prefetch_ref_images(&net, ids.iter().map(String::as_str))
                    .await;
                say(LoadStep::Images(images));
                if failed > 0 {
                    tracing::warn!(
                        target: "pa_assets",
                        "[loading] {failed} of {images} image(s) could not be fetched"
                    );
                }
            }
            LoadOutcome::Complete
        } else {
            tracing::warn!(
                target: "pa_assets",
                "[loading] the catalog or the map did not arrive in time - showing the world as it is"
            );
            LoadOutcome::Deadline(waits.missing())
        };
        store.set_loading_done(true);
        outcome
    }
}
