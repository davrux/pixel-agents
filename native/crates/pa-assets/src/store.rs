//! The art store: every picture the world draws, behind one handle (render.md §3.8, §4.4, §4.5).
//!
//! What it holds, and the TypeScript it replaces:
//!
//! | here | TS |
//! |---|---|
//! | character / pet / avatar / `fx:` / `veh:` sheets | `art/sheetStore.ts` |
//! | tileset sheets and the grid registry | `sprites.ts` `registerSheetTexture`, `sheetFrame`, `tiledSheetLayout.ts` |
//! | the furniture atlas | `registerFurnitureAtlas`, `atlasFrame` |
//! | ref images and the id → image+rect table | `setSpriteRefs`, `loadRefImage`, `refFrame` |
//! | placed images | `ensureImageTexture` |
//! | the runtime atlas | `spriteTexture`, `atlasFromImage` |
//!
//! It is a cheap clone of one `Arc<Mutex<..>>`: the loader, the message bridge and the draw code
//! hold the same store at the same time, which is what lets a message that arrives while the
//! loading phase runs register art without waiting for it. Every lock is short and none is held
//! across an `.await`.
//!
//! **Missing art draws nothing** (DEV-07): a lookup that cannot answer yet says so
//! ([`FrameLookup::Pending`], `None`) and the draw code skips the piece; one that never will says
//! [`FrameLookup::Missing`] and gets the engine's `__MISSING` picture, as the TS gave an id no
//! bake and no message covers (RENDER-43).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};
use pa_shared::layout::{SheetCellRef, SheetGrid, SheetGrids, SpriteRef};
use pa_wire::ServerMsg;
use serde_json::Value;

use crate::fetch::{CachePolicy, FetchConfig, fetch_image_png, policy_for_art_url};
use crate::loader::SetsCell;
use crate::packer::{AtlasPacker, Border, FrameSource};
use crate::sets::{AtlasManifest, TILED_PREFIX};
use crate::sheet::{SheetGeom, cell_key};
use crate::{AssetError, AtlasRef, CellDraw, PageUpload, REF_IMAGE_ATTEMPTS, REPAINT_COALESCE};

/// The sheet-store key of an effect (`fx:<id>`): prefixed so it can never collide with `dog_0`.
pub fn effect_sheet_id(id: &str) -> String {
    format!("fx:{id}")
}

/// The sheet-store key of a vehicle (`veh:<id>`).
pub fn vehicle_sheet_id(id: &str) -> String {
    format!("veh:{id}")
}

/// Frame size of a sheet whose entry names none: the historical 16×32 character.
pub const DEFAULT_FRAME: (u32, u32) = (16, 32);

/// What happened that the draw loop may need to know about (it may be asleep).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtEvent {
    /// A ref image or placed image landed, or failed: rebuild the statics and refresh furniture.
    /// Coalesced into one event per 50 ms; a failure sends it too, because the redraw is what
    /// retries (render.md §4.4). Silent during the loading phase, which draws once at its end.
    StaticsStale,
    /// A character, pet, avatar, effect or vehicle sheet was registered or forgotten.
    SheetsChanged,
    /// New tilesets were registered after the loading phase (a pushed map named them): rebuild.
    TilesetsAdded,
    /// `furnitureAssetsLoaded` replaced the id → image table after the loading phase.
    CatalogReloaded,
    /// A television picture finished decoding: reconcile and draw.
    TvPicture,
}

/// Told about every [`ArtEvent`], from any thread. Wakes the loop; never blocks.
pub type ArtNotify = Arc<dyn Fn(ArtEvent) + Send + Sync>;

/// What the store needs to fetch on its own (a draw that finds a ref image missing starts the
/// fetch, as `refFrame` did).
#[derive(Clone)]
pub struct ArtNet {
    /// The HTTP client (bearer, TLS).
    pub http: pa_net::Http,
    /// The runtime to spawn fetches on.
    pub handle: tokio::runtime::Handle,
    /// Timeout and disk cache.
    pub cfg: FetchConfig,
    /// Where events go.
    pub notify: ArtNotify,
}

/// A sheet to fetch: the result of reading an asset message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetFetch {
    /// The sheet-store key (`char_0`, `pa:alice`, `dog_1`).
    pub id: String,
    /// `/art/<kind>/<id>?v=<hash>`, an absolute path on the server.
    pub url: String,
    /// Frame width.
    pub frame_w: u32,
    /// Frame height.
    pub frame_h: u32,
}

/// What a frame lookup answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameLookup {
    /// Pack result: draw this.
    Ready(AtlasRef),
    /// The image is on its way (a fetch is running or about to start): draw nothing yet.
    Pending,
    /// No art for this id and never will be: draw [`ArtStore::missing_frame`].
    Missing,
}

/// A registered sheet as the editor and the scene read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetInfo {
    /// Frame width.
    pub frame_w: u32,
    /// Frame height.
    pub frame_h: u32,
    /// Columns the file has: the bound a pose resolves against (`sheetColumns`).
    pub cols: u32,
    /// Rows the file has: 3 for a legacy sheet, 4 now.
    pub rows: u32,
    /// The URL it was fetched from, when it came from a message.
    pub url: Option<String>,
}

/// Counters for the perf overlay (`p`, `f`) and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArtStats {
    /// Atlas pages opened.
    pub pages: usize,
    /// Distinct frames packed.
    pub frames: usize,
    /// Registered sheets of every kind.
    pub sheets: usize,
    /// Registered tilesets.
    pub tilesets: usize,
    /// Ref images held.
    pub ref_images: usize,
    /// Placed images held.
    pub placed_images: usize,
    /// Images decoded AGAIN after [`ArtStore::release_decoded`] gave their pixels back: the misses
    /// of that scheme, which should stay near zero once the visible frames are packed.
    pub decoded_again: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FrameKey {
    /// `(seated, direction row, column)`.
    Cell(bool, u32, u32),
    /// `(row, column)`.
    Layer(u32, u32),
}

/// Decoded size up to which a released image is decoded again inside the call that needs it
/// (a character or pet sheet: 112x128 is 57 KB and decodes in about a millisecond), and which a
/// release packs completely first. Above it (the furniture atlas is 7.8 MB, a tileset up to 3 MB)
/// the decode runs on the blocking pool and the frame is drawn without the piece.
pub const SMALL_DECODE_BYTES: usize = 256 * 1024;

/// One image the store holds: its size, optionally the PNG it was decoded from, and its pixels
/// while they are held. The pixels are only SOURCE for cut-outs into the atlas pages (pa-render
/// keeps no CPU copy of a page), so once a frame is packed they are dead weight: measured, the
/// decoded images of the uponu zone are 17.7 MB of live anonymous memory against 1.5 MB of PNG.
/// An image registered without its bytes can never be released and behaves as it always did.
struct Img {
    w: u32,
    h: u32,
    png: Option<Arc<[u8]>>,
    px: Option<Arc<RgbaImage>>,
}

impl Img {
    fn new(image: RgbaImage, png: Option<Arc<[u8]>>) -> Self {
        Self {
            w: image.width,
            h: image.height,
            png,
            px: Some(Arc::new(image)),
        }
    }

    fn decoded_bytes(&self) -> usize {
        self.w as usize * self.h as usize * 4
    }

    /// Drops the pixels when the bytes to get them back are kept. Returns what was freed.
    fn release(&mut self) -> usize {
        if self.png.is_none() {
            return 0;
        }
        self.px.take().map_or(0, |_| self.decoded_bytes())
    }
}

/// Which held image a decode is for (the key of `Inner::decoding`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ImgKey {
    Sheet(String),
    Tileset(String),
    Atlas,
    Ref(String),
    Placed(String),
}

/// What [`pixels`] answers.
enum Px {
    Ready(Arc<RgbaImage>),
    /// Released and large: a decode must run on the blocking pool; draw nothing meanwhile.
    Wait(ImgKey),
    /// No pixels and no way to get them back (a bad decode dropped the bytes).
    Dead,
}

struct Sheet {
    image: Img,
    geom: SheetGeom,
    url: Option<String>,
    frames: HashMap<FrameKey, AtlasRef>,
}

enum RefState {
    InFlight,
    Done(Img),
}

enum PlacedState {
    InFlight,
    Done(Img),
    /// Failed at this instant: not asked again before the backoff ends.
    Failed(Instant),
}

/// What a ref path currently is.
enum RefLookup {
    /// Held (its pixels may be released: [`pixels`] says).
    Held(ImgKey),
    InFlight,
    Unknown,
}

struct Atlas {
    image: Img,
    manifest: AtlasManifest,
}

#[derive(Default)]
struct Inner {
    packer: AtlasPacker,
    sheets: HashMap<String, Sheet>,
    grids: SheetGrids,
    tilesets: HashMap<String, Img>,
    /// Image path (relative to `assets/tiled`) to tileset name: a ref image that names a registered
    /// tileset's file is that image, not another request.
    tileset_paths: HashMap<String, String>,
    tile_frames: HashMap<SheetCellRef, AtlasRef>,
    atlas: Option<Atlas>,
    atlas_frames: HashMap<String, AtlasRef>,
    refs: HashMap<String, SpriteRef>,
    ref_images: HashMap<String, RefState>,
    ref_attempts: HashMap<String, u32>,
    ref_frames: HashMap<String, HashMap<[u32; 4], AtlasRef>>,
    placed: HashMap<String, PlacedState>,
    missing: Option<Option<AtlasRef>>,
    warned_no_art: HashSet<String>,
    loading_done: bool,
    repaint_scheduled: bool,
    net: Option<ArtNet>,
    /// Released images whose decode is running on the blocking pool.
    decoding: HashSet<ImgKey>,
    decoded_again: u64,
    /// Background decodes of released images that landed.
    landed: u64,
}

/// How long a failed placed image is left alone: a static rebuild asks again, and a rebuild per
/// frame must not become a request per frame.
const PLACED_BACKOFF: Duration = Duration::from_secs(1);

/// The art store. Cloning shares it.
#[derive(Clone, Default)]
pub struct ArtStore {
    inner: Arc<Mutex<Inner>>,
    sets: Arc<SetsCell>,
}

impl std::fmt::Debug for ArtStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArtStore")
            .field("stats", &self.stats())
            .finish()
    }
}

impl ArtStore {
    /// An empty store: no sheet, no tileset, no atlas, no network.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Gives the store the means to fetch on its own and to say what changed. Replaces any
    /// earlier attachment.
    pub fn attach(&self, net: ArtNet) {
        self.lock().net = Some(net);
    }

    /// The attached network, if any.
    pub fn net(&self) -> Option<ArtNet> {
        self.lock().net.clone()
    }

    /// Attaches `net` only when nothing is attached yet.
    pub fn attach_if_absent(&self, net: impl FnOnce() -> ArtNet) {
        let mut g = self.lock();
        if g.net.is_none() {
            g.net = Some(net());
        }
    }

    /// The shared `sets.json` of this visit (fetched once, a failure not remembered).
    pub fn sets(&self) -> Arc<SetsCell> {
        self.sets.clone()
    }

    /// Drops everything held for the visit (RENDER-52: zone travel and reconnect start empty).
    /// The attachment stays. The packer starts from page 0 again, so the renderer's atlas pages
    /// must be recreated with it.
    pub fn reset(&self) {
        self.sets.clear();
        let mut g = self.lock();
        let net = g.net.take();
        *g = Inner::default();
        g.net = net;
    }

    /// Whether the loading phase has finished (the TS's `loading === null`).
    pub fn loading_done(&self) -> bool {
        self.lock().loading_done
    }

    /// Called by the loader when its phase ends.
    pub fn set_loading_done(&self, done: bool) {
        self.lock().loading_done = done;
    }

    /// Counters.
    pub fn stats(&self) -> ArtStats {
        let g = self.lock();
        ArtStats {
            pages: g.packer.page_count(),
            frames: g.packer.frame_count(),
            sheets: g.sheets.len(),
            tilesets: g.tilesets.len(),
            ref_images: g
                .ref_images
                .values()
                .filter(|s| matches!(s, RefState::Done(_)))
                .count(),
            placed_images: g
                .placed
                .values()
                .filter(|s| matches!(s, PlacedState::Done(_)))
                .count(),
            decoded_again: g.decoded_again,
        }
    }

    /// How many background decodes of released images have landed. A static layer built while an
    /// image was still on its way compares this to know that it must be built again.
    pub fn redecodes_landed(&self) -> u64 {
        self.lock().landed
    }

    /// Blocks until no background decode started by a lookup after [`ArtStore::release_decoded`]
    /// is in flight, or `timeout` has passed. For a second, independent builder (the smoke test's
    /// reference frame) that must see every piece the first one had. Returns whether it is idle.
    pub fn wait_decoded(&self, timeout: std::time::Duration) -> bool {
        let end = std::time::Instant::now() + timeout;
        loop {
            if self.lock().decoding.is_empty() {
                return true;
            }
            if std::time::Instant::now() >= end {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// How many images were decoded again after a release (see [`ArtStats::decoded_again`]).
    pub fn decoded_again(&self) -> u64 {
        self.lock().decoded_again
    }

    /// Gives back the decoded pixels of every image whose PNG bytes the store kept (everything the
    /// loader and the fetch paths registered: sheets, tilesets, the furniture atlas, ref and placed
    /// images) and returns how many bytes of pixels that freed. Frames already packed into atlas
    /// pages stay valid, because an [`AtlasRef`] does not need its source. A second call returns 0.
    ///
    /// What happens to a request that needs a released image's pixels:
    /// * up to [`SMALL_DECODE_BYTES`] (character, pet, effect sheets): decoded inside the call, about
    ///   a millisecond, and kept until the next release. To keep even that near zero, every
    ///   non-seated cell of such a sheet is packed first, so only a seated pose that was never drawn
    ///   (the seated shift is a second copy of each cell, and packing them all would fill the pages
    ///   with poses nobody sits in) still decodes. Identical pixels share a frame, so cells that
    ///   look alike cost no page space;
    /// * larger (atlas, tilesets, big ref and placed images): the decode runs on the same runtime
    ///   the fetches use, the lookup answers [`FrameLookup::Pending`] (or `None`) meanwhile, and
    ///   [`ArtEvent::StaticsStale`] fires when the pixels are back, exactly as for a ref image that
    ///   is on its way. Nothing is pre-packed: a frame nobody has drawn yet is not worth a GPU page
    ///   slot. With no network attached the decode runs in the call.
    ///
    /// The call to make is "after the world is drawn and the first frames are packed": the loading
    /// phase and the first drawn frames are what fill the pages, anything released earlier is a
    /// miss. Call it again whenever the store has been idle for a while; an image that was decoded
    /// again is released by the next call.
    pub fn release_decoded(&self) -> usize {
        let mut g = self.lock();
        let Inner {
            packer,
            sheets,
            tilesets,
            atlas,
            ref_images,
            placed,
            ..
        } = &mut *g;
        let mut freed = 0;
        for s in sheets.values_mut() {
            if s.image.png.is_none() {
                continue;
            }
            if let Some(px) = s.image.px.clone()
                && s.image.decoded_bytes() <= SMALL_DECODE_BYTES
            {
                prepack_sheet(s, &px, packer);
            }
            freed += s.image.release();
        }
        for img in tilesets.values_mut() {
            freed += img.release();
        }
        if let Some(a) = atlas {
            freed += a.image.release();
        }
        for st in ref_images.values_mut() {
            if let RefState::Done(img) = st {
                freed += img.release();
            }
        }
        for st in placed.values_mut() {
            if let PlacedState::Done(img) = st {
                freed += img.release();
            }
        }
        freed
    }

    /// Starts the decode of a released large image on the blocking pool (or runs it here when no
    /// network is attached). The lookup that asked answers "on its way" and the event fires when
    /// the pixels land.
    fn spawn_redecode(&self, key: ImgKey) {
        let (png, net) = {
            let mut g = self.lock();
            let Some(img) = img_mut(&mut g, &key) else {
                return;
            };
            let (true, Some(png)) = (img.px.is_none(), img.png.clone()) else {
                return;
            };
            if !g.decoding.insert(key.clone()) {
                return;
            }
            (png, g.net.clone())
        };
        let store = self.clone();
        match net {
            Some(net) => {
                net.handle
                    .spawn_blocking(move || store.finish_redecode(key, &png));
            }
            None => self.finish_redecode(key, &png),
        }
    }

    fn finish_redecode(&self, key: ImgKey, png: &Arc<[u8]>) {
        let res = decode_png(png, DecodeOpts::default());
        {
            let mut g = self.lock();
            g.decoding.remove(&key);
            // The image may have been replaced or forgotten while it decoded: only the same bytes
            // take the pixels.
            let mut again = false;
            if let Some(img) = img_mut(&mut g, &key)
                && img.px.is_none()
                && img.png.as_ref().is_some_and(|p| Arc::ptr_eq(p, png))
            {
                match res {
                    Ok(i) => {
                        img.px = Some(Arc::new(i));
                        again = true;
                    }
                    Err(e) => {
                        tracing::warn!(target: "pa_assets", "could not decode {key:?} again: {e}");
                        img.png = None;
                    }
                }
            }
            if again {
                g.decoded_again += 1;
                g.landed += 1;
            }
        }
        self.poke_repaint();
    }

    /// Uploads for pa-render produced since the last call.
    pub fn take_uploads(&self) -> Vec<PageUpload> {
        self.lock().packer.take_uploads()
    }

    /// Packs an arbitrary image (a rasterised label, a generated helmet) into the shared pages.
    /// The same pixels give the same frame.
    pub fn pack_image(&self, img: &RgbaImage) -> Option<AtlasRef> {
        self.lock().packer.pack(img)
    }

    // ---- asset messages (EDITORS-52, WIRE-21) ----------------------------------------------------

    /// Reads an asset message and returns the sheets to fetch. Nothing is fetched here: the caller
    /// (or [`crate::AssetBridge`]) does, and hands each result to [`register_sheet`](Self::register_sheet).
    ///
    /// * `characterSpritesLoaded {characters: [{id, data: {url, artFrame?, spec?}}]}`: one sheet
    ///   per entry under its id;
    /// * `petSpritesLoaded {dogs, cats, birds}`: `dog_<i>`, `cat_<i>`, `bird_<i>`;
    /// * `playerAvatar {id, url, artFrame?, spec?}`: the message IS the entry (an entry with
    ///   pixels instead of a URL has no art here: the client holds none, DEV-ASSETS-4);
    /// * `playerAvatarGone {id}`: the sheet is forgotten;
    /// * `furnitureAssetsLoaded {catalog, spriteRefs}`: the id → image table is REPLACED
    ///   (`refs.clear()`), the fetched ref images are kept by path.
    ///
    /// An entry whose `?v=` URL is already registered is not fetched again: the hash is the
    /// content (DEV-ASSETS-2).
    pub fn on_asset_msg(&self, msg: &ServerMsg) -> Vec<SheetFetch> {
        match msg {
            ServerMsg::CharacterSpritesLoaded(v) => {
                let mut out = Vec::new();
                for c in v
                    .get("characters")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let Some(id) = c.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    if let Some(f) = c.get("data").and_then(|d| entry_fetch(id, d)) {
                        out.push(f);
                    }
                }
                self.retain_new(out)
            }
            ServerMsg::PetSpritesLoaded(v) => {
                let mut out = Vec::new();
                for (kind, key) in [("dog", "dogs"), ("cat", "cats"), ("bird", "birds")] {
                    for (i, e) in v
                        .get(key)
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .enumerate()
                    {
                        if let Some(f) = entry_fetch(&format!("{kind}_{i}"), e) {
                            out.push(f);
                        }
                    }
                }
                self.retain_new(out)
            }
            ServerMsg::PlayerAvatar(v) => {
                let Some(id) = v.get("id").and_then(Value::as_str) else {
                    return Vec::new();
                };
                self.retain_new(entry_fetch(id, v).into_iter().collect())
            }
            ServerMsg::PlayerAvatarGone(id) => {
                self.forget_sheet(id);
                Vec::new()
            }
            ServerMsg::FurnitureAssetsLoaded(v) => {
                self.set_sprite_refs_from_message(v);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Drops the entries already registered under the same immutable URL.
    fn retain_new(&self, fetches: Vec<SheetFetch>) -> Vec<SheetFetch> {
        let g = self.lock();
        fetches
            .into_iter()
            .filter(|f| {
                let same = g
                    .sheets
                    .get(&f.id)
                    .and_then(|s| s.url.as_deref())
                    .is_some_and(|u| u == f.url);
                !(same && policy_for_art_url(&f.url) == CachePolicy::Immutable)
            })
            .collect()
    }

    /// `setSpriteRefs(spriteRefs)` out of a `furnitureAssetsLoaded` payload: only when the message
    /// has a `catalog` and a `spriteRefs` object (`buildDynamicCatalog` calls the sink under that
    /// condition), and replacing the whole table.
    fn set_sprite_refs_from_message(&self, v: &Value) {
        if v.get("catalog").is_none_or(Value::is_null) {
            return;
        }
        let Some(refs) = v.get("spriteRefs").and_then(Value::as_object) else {
            return;
        };
        let num = |r: &Value, k: &str| {
            r.get(k)
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite())
                .unwrap_or(0.0)
                .max(0.0) as u32
        };
        let table: HashMap<String, SpriteRef> = refs
            .iter()
            .filter_map(|(id, r)| {
                Some((
                    id.clone(),
                    SpriteRef {
                        img: r.get("img")?.as_str()?.to_owned(),
                        x: num(r, "x"),
                        y: num(r, "y"),
                        w: num(r, "w"),
                        h: num(r, "h"),
                    },
                ))
            })
            .collect();
        self.lock().refs = table;
    }

    /// Replaces the id → image table directly (tests, and a host that parsed it itself).
    pub fn set_sprite_refs(&self, table: HashMap<String, SpriteRef>) {
        self.lock().refs = table;
    }

    /// The ref of a catalog id, if the table has one.
    pub fn sprite_ref(&self, id: &str) -> Option<SpriteRef> {
        self.lock().refs.get(id).cloned()
    }

    // ---- sheets ----------------------------------------------------------------------------------------

    /// `registerSheet(id, bitmap, frameW, frameH)`: registers or REPLACES a sheet; every frame
    /// cached for the old one is dropped (its atlas space is not reclaimed, and identical pixels
    /// resolve to the same frame again). Returns whether the picture changed.
    pub fn register_sheet(
        &self,
        id: &str,
        image: RgbaImage,
        frame_w: u32,
        frame_h: u32,
        url: Option<String>,
    ) {
        self.insert_sheet(id, Img::new(image, None), frame_w, frame_h, url);
    }

    /// [`register_sheet`](Self::register_sheet) that keeps the PNG the image was decoded from, so
    /// [`release_decoded`](Self::release_decoded) may give the pixels back.
    pub fn register_sheet_png(
        &self,
        id: &str,
        image: RgbaImage,
        frame_w: u32,
        frame_h: u32,
        url: Option<String>,
        png: Arc<[u8]>,
    ) {
        self.insert_sheet(id, Img::new(image, Some(png)), frame_w, frame_h, url);
    }

    fn insert_sheet(&self, id: &str, image: Img, frame_w: u32, frame_h: u32, url: Option<String>) {
        let geom = SheetGeom::new(image.w, image.h, frame_w, frame_h);
        self.lock().sheets.insert(
            id.to_owned(),
            Sheet {
                image,
                geom,
                url,
                frames: HashMap::new(),
            },
        );
    }

    /// `forgetSheet(id)`.
    pub fn forget_sheet(&self, id: &str) {
        self.lock().sheets.remove(id);
    }

    /// Whether a sheet is registered (`sheet(id)`): a pawn whose sheet is not is not drawn.
    pub fn sheet(&self, id: &str) -> bool {
        self.lock().sheets.contains_key(id)
    }

    /// Geometry of a registered sheet.
    pub fn sheet_info(&self, id: &str) -> Option<SheetInfo> {
        self.lock().sheets.get(id).map(|s| SheetInfo {
            frame_w: s.geom.frame_w,
            frame_h: s.geom.frame_h,
            cols: s.geom.cols,
            rows: s.geom.rows,
            url: s.url.clone(),
        })
    }

    /// `sheetColumns(id)`: 0 for an unregistered sheet.
    pub fn sheet_columns(&self, id: &str) -> u32 {
        self.lock().sheets.get(id).map_or(0, |s| s.geom.cols)
    }

    /// The sheet as it arrived (`sheetBitmap`): for the one caller that needs a texture of its
    /// own, a REPEAT sampler being a property of a whole texture (the rain and the beam), and for
    /// the editor, which paints pixels.
    ///
    /// After [`release_decoded`](Self::release_decoded) this decodes the sheet again INSIDE the call,
    /// whatever its size (the callers are editors, which are not on the frame's critical path, and a
    /// texture of their own is what they want); the pixels are held again until the next release.
    pub fn sheet_image(&self, id: &str) -> Option<Arc<RgbaImage>> {
        let mut g = self.lock();
        if !g.sheets.contains_key(id) {
            return None;
        }
        match pixels(&mut g, &ImgKey::Sheet(id.to_owned()), true) {
            Px::Ready(a) => Some(a),
            Px::Wait(_) | Px::Dead => None,
        }
    }

    /// `sheetCellFrame(id, dir, col, seated)`: the atlas frame of one cell. `dir` is a
    /// `Direction` wire number (DOWN 0, LEFT 1, RIGHT 2, UP 3), NOT a row: the two orders differ
    /// and passing one for the other only shows when somebody turns. `None` while the sheet is
    /// not registered (draw nothing).
    ///
    /// The pixels in the frame already have the mirror (a three-row sheet's `left`) and the seated
    /// shift applied, as the TS packs them once; `mirror` and `shift_y` say what was applied and
    /// are not to be applied again.
    pub fn cell(&self, id: &str, dir: i32, col: u32, seated: bool) -> Option<CellDraw> {
        let mut g = self.lock();
        let s = g.sheets.get(id)?;
        if let Some(d) = cached_cell(s, dir, col, seated) {
            return Some(d);
        }
        let px = match pixels(&mut g, &ImgKey::Sheet(id.to_owned()), false) {
            Px::Ready(px) => px,
            Px::Wait(k) => {
                drop(g);
                self.spawn_redecode(k);
                return None;
            }
            Px::Dead => return None,
        };
        let Inner { sheets, packer, .. } = &mut *g;
        cut_cell(sheets.get_mut(id)?, &px, packer, dir, col, seated)
    }

    /// `sheetRowFrame(id, row, col)`: a cell addressed by ROW (a vehicle's rows are layers: 0 is
    /// what is drawn behind the driver, 1 in front). No mirror, no shift.
    pub fn cell_row(&self, id: &str, row: u32, col: u32) -> Option<AtlasRef> {
        let mut g = self.lock();
        let s = g.sheets.get(id)?;
        let spec = s.geom.layer(i64::from(row), i64::from(col));
        if let Some(f) = s.frames.get(&layer_key(s, &spec)) {
            return Some(*f);
        }
        let px = match pixels(&mut g, &ImgKey::Sheet(id.to_owned()), false) {
            Px::Ready(px) => px,
            Px::Wait(k) => {
                drop(g);
                self.spawn_redecode(k);
                return None;
            }
            Px::Dead => return None,
        };
        let Inner { sheets, packer, .. } = &mut *g;
        cut_layer(sheets.get_mut(id)?, &px, packer, row, col)
    }

    // ---- tilesets --------------------------------------------------------------------------------------

    /// The merged grid registry (`sheetGrid`, `hasSheets`): a grid exists exactly when its sheet
    /// is registered.
    pub fn grids(&self) -> SheetGrids {
        self.lock().grids.clone()
    }

    /// `hasSheets()`.
    pub fn has_tilesets(&self) -> bool {
        self.lock().grids.has_sheets()
    }

    /// Whether a tileset of this name is registered (`loadedSheets`).
    pub fn has_tileset(&self, name: &str) -> bool {
        self.lock().tilesets.contains_key(name)
    }

    /// Registers fetched tilesets: a grid per sheet, merged (later wins per name), and the sheet
    /// itself. A sheet registered once is never replaced within a visit (`registerSheetTexture`
    /// returns early when the texture exists), so a re-baked tileset waits for the next visit.
    /// Returns how many were new.
    pub fn register_tilesets(&self, sheets: Vec<LoadedTileset>) -> usize {
        self.add_tilesets(sheets.into_iter().map(|s| (s, None)))
    }

    /// [`register_tilesets`](Self::register_tilesets) with each sheet's PNG bytes kept, so
    /// [`release_decoded`](Self::release_decoded) may give the pixels back.
    pub fn register_tilesets_png(&self, sheets: Vec<(LoadedTileset, Arc<[u8]>)>) -> usize {
        self.add_tilesets(sheets.into_iter().map(|(s, p)| (s, Some(p))))
    }

    fn add_tilesets(
        &self,
        sheets: impl IntoIterator<Item = (LoadedTileset, Option<Arc<[u8]>>)>,
    ) -> usize {
        let mut g = self.lock();
        let mut added = 0;
        for (s, png) in sheets {
            g.grids.merge([(s.name.clone(), s.grid)]);
            if !g.tilesets.contains_key(&s.name) {
                g.tileset_paths.insert(s.path, s.name.clone());
                g.tilesets.insert(s.name, Img::new(s.image, png));
                added += 1;
            }
        }
        added
    }

    /// `sheetFrame(ref)`: the atlas frame of a tileset cell (`margin + col*(w+spacing)`, the
    /// margin included: its absence was a one-pixel stripe once), packed with the sheet's own
    /// extruded edge as its gutter. `None` when the sheet is not registered or the rect does not
    /// fit the image: that cell is skipped.
    pub fn tileset(&self, cell: &SheetCellRef) -> Option<AtlasRef> {
        let mut g = self.lock();
        let Inner {
            tilesets,
            grids,
            tile_frames,
            ..
        } = &*g;
        if let Some(f) = tile_frames.get(cell) {
            return Some(*f);
        }
        let img = tilesets.get(&cell.sheet)?;
        let rect = grids.frame(cell, (img.w, img.h))?;
        let key = ImgKey::Tileset(cell.sheet.clone());
        let px = match pixels(&mut g, &key, false) {
            Px::Ready(px) => px,
            Px::Wait(k) => {
                drop(g);
                self.spawn_redecode(k);
                return None;
            }
            Px::Dead => return None,
        };
        let Inner {
            tile_frames,
            packer,
            ..
        } = &mut *g;
        let f = packer.pack_frame(FrameSource {
            border: Border::FromSource,
            ..FrameSource::cell(&px, rect)
        })?;
        tile_frames.insert(cell.clone(), f);
        Some(f)
    }

    // ---- furniture atlas and ref images ----------------------------------------------------------------

    /// Registers the baked furniture atlas (`registerFurnitureAtlas`). The caller has already
    /// checked the image against the manifest ([`crate::AssetError::AtlasMismatch`]).
    pub fn register_atlas(&self, image: RgbaImage, manifest: AtlasManifest) {
        self.insert_atlas(Img::new(image, None), manifest);
    }

    /// [`register_atlas`](Self::register_atlas) with the PNG bytes kept, so
    /// [`release_decoded`](Self::release_decoded) may give the 7.8 MB of pixels back.
    pub fn register_atlas_png(&self, image: RgbaImage, manifest: AtlasManifest, png: Arc<[u8]>) {
        self.insert_atlas(Img::new(image, Some(png)), manifest);
    }

    fn insert_atlas(&self, image: Img, manifest: AtlasManifest) {
        let mut g = self.lock();
        g.atlas_frames.clear();
        g.atlas = Some(Atlas { image, manifest });
    }

    /// Whether the baked atlas registered.
    pub fn has_atlas(&self) -> bool {
        self.lock().atlas.is_some()
    }

    /// `spriteTextureFor(id)` for art that arrives as an image: the baked atlas rect when the atlas
    /// has the id (it wins), else the ref image frame. A ref image that is on its way is
    /// [`FrameLookup::Pending`] and the first miss starts its fetch.
    pub fn furniture_frame(&self, id: &str) -> FrameLookup {
        let mut g = self.lock();
        match atlas_frame(&mut g, id) {
            AtlasAnswer::Ready(f) => return FrameLookup::Ready(f),
            AtlasAnswer::Wait(k) => {
                drop(g);
                self.spawn_redecode(k);
                return FrameLookup::Pending;
            }
            AtlasAnswer::None => {}
        }
        let r = ref_frame(&mut g, id);
        drop(g);
        match r {
            RefAnswer::Ready(f) => FrameLookup::Ready(f),
            RefAnswer::Pending => FrameLookup::Pending,
            RefAnswer::Redecode(k) => {
                self.spawn_redecode(k);
                FrameLookup::Pending
            }
            RefAnswer::Start(path) => {
                self.spawn_ref_fetch(path);
                FrameLookup::Pending
            }
            RefAnswer::None => {
                let mut g = self.lock();
                if g.warned_no_art.insert(id.to_owned()) {
                    tracing::warn!(
                        target: "pa_assets",
                        "no art for \"{id}\": neither the atlas nor a ref image has it"
                    );
                }
                FrameLookup::Missing
            }
        }
    }

    /// The ref-image half of [`furniture_frame`](Self::furniture_frame) alone (`refFrame`).
    pub fn ref_image(&self, id: &str) -> FrameLookup {
        let mut g = self.lock();
        let r = ref_frame(&mut g, id);
        drop(g);
        match r {
            RefAnswer::Ready(f) => FrameLookup::Ready(f),
            RefAnswer::Pending => FrameLookup::Pending,
            RefAnswer::Redecode(k) => {
                self.spawn_redecode(k);
                FrameLookup::Pending
            }
            RefAnswer::Start(path) => {
                self.spawn_ref_fetch(path);
                FrameLookup::Pending
            }
            RefAnswer::None => FrameLookup::Missing,
        }
    }

    /// The picture drawn for an id nothing can resolve (Phaser's `__MISSING`, 32×32): stretched to
    /// a furniture box, drawn at its own size for a decal.
    pub fn missing_frame(&self) -> Option<AtlasRef> {
        let mut g = self.lock();
        if let Some(m) = g.missing {
            return m;
        }
        let img = pa_media::png::decode_png(
            include_bytes!("../assets/missing.png"),
            pa_media::png::DecodeOpts::default(),
        )
        .ok();
        let at = img.and_then(|i| g.packer.pack(&i));
        g.missing = Some(at);
        at
    }

    /// Runs a ref fetch whose attempt is already counted, in the background.
    fn spawn_ref_fetch(&self, path: String) {
        let Some(net) = self.net() else {
            // Nothing can fetch it: undo the marker so the image is not "in flight" for ever.
            let mut g = self.lock();
            g.ref_images.remove(&path);
            let n = g.ref_attempts.get(&path).copied().unwrap_or(1);
            g.ref_attempts.insert(path, n.saturating_sub(1));
            return;
        };
        let store = self.clone();
        let handle = net.handle.clone();
        handle.spawn(async move {
            store.finish_ref_fetch(&net, &path).await;
        });
    }

    /// `loadRefImage(img)`: one attempt (at most [`REF_IMAGE_ATTEMPTS`] per path per visit).
    /// Returns whether the image is now held. A failure deletes the in-flight marker, so a later
    /// draw may try again, and pokes the repaint so that it does (render.md §4.4).
    pub async fn load_ref_image(&self, net: &ArtNet, path: &str) -> bool {
        {
            let mut g = self.lock();
            match g.ref_images.get(path) {
                Some(RefState::Done(_)) => return true,
                Some(RefState::InFlight) => return false, // somebody else is on it
                None => {}
            }
            if !begin_ref_attempt(&mut g, path) {
                return false;
            }
        }
        self.finish_ref_fetch(net, path).await
    }

    /// The fetch half of an attempt that has been counted.
    async fn finish_ref_fetch(&self, net: &ArtNet, path: &str) -> bool {
        let url = format!("{TILED_PREFIX}{path}");
        let res = fetch_image_png(&net.http, &url, CachePolicy::Revalidate, &net.cfg).await;
        let ok = {
            let mut g = self.lock();
            match res {
                Ok((img, png)) => {
                    g.ref_images
                        .insert(path.to_owned(), RefState::Done(Img::new(img, Some(png))));
                    true
                }
                Err(e) => {
                    g.ref_images.remove(path);
                    let left = REF_IMAGE_ATTEMPTS - g.ref_attempts.get(path).copied().unwrap_or(0);
                    tracing::warn!(
                        target: "pa_assets",
                        "could not load {path}: {e}{}",
                        if left > 0 {
                            format!(" ({left} attempt(s) left)")
                        } else {
                            " (giving up on it)".to_owned()
                        }
                    );
                    false
                }
            }
        };
        self.poke_repaint();
        ok
    }

    /// The images `prefetchRefImages` would fetch for these ids, in first-seen order: the unique
    /// `img` of every id that has a ref and whose image is not already known (not held, not in
    /// flight; the baked atlas's own image counts as held).
    pub fn ref_images_wanted<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let g = self.lock();
        let mut seen = HashSet::new();
        let mut wanted = Vec::new();
        for id in ids {
            if let Some(r) = g.refs.get(id)
                && matches!(ref_lookup(&g, &r.img), RefLookup::Unknown)
                && seen.insert(r.img.clone())
            {
                wanted.push(r.img.clone());
            }
        }
        wanted
    }

    /// `prefetchRefImages(ids)`: fetches, in parallel with no cap, every image
    /// [`ref_images_wanted`](Self::ref_images_wanted) names. Returns `(images wanted, images that
    /// failed)`.
    pub async fn prefetch_ref_images<'a>(
        &self,
        net: &ArtNet,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> (usize, usize) {
        let wanted = self.ref_images_wanted(ids);
        let results =
            futures_util::future::join_all(wanted.iter().map(|p| self.load_ref_image(net, p)))
                .await;
        (wanted.len(), results.iter().filter(|ok| !**ok).count())
    }

    /// Schedules the coalesced repaint: one [`ArtEvent::StaticsStale`] 50 ms after the first poke,
    /// the pokes in between dropped (`refRepaintTimer`). Silent while the loading phase runs: it
    /// draws once, at its end.
    fn poke_repaint(&self) {
        let net = {
            let mut g = self.lock();
            if !g.loading_done || g.repaint_scheduled {
                return;
            }
            let Some(net) = g.net.clone() else {
                return;
            };
            g.repaint_scheduled = true;
            net
        };
        let store = self.clone();
        let notify = net.notify.clone();
        net.handle.spawn(async move {
            tokio::time::sleep(REPAINT_COALESCE).await;
            store.lock().repaint_scheduled = false;
            notify(ArtEvent::StaticsStale);
        });
    }

    /// Tells the host something changed (used by the bridge and the loader).
    pub(crate) fn emit(&self, ev: ArtEvent) {
        let notify = self.lock().net.as_ref().map(|n| n.notify.clone());
        if let Some(n) = notify {
            n(ev);
        }
    }

    // ---- placed images ---------------------------------------------------------------------------------

    /// A placed image's pixels (`PlacedImage.src`, a path under `assets/tiled`), `None` until it
    /// has arrived. The first miss starts the fetch; a failure is asked again by the next lookup
    /// (no attempt cap, the TS's rule) but not within a second. The image is too large for an
    /// atlas page (2000×367 exists), so the caller uploads it as a texture of its own, once per
    /// `src`.
    pub fn placed_image(&self, src: &str) -> Option<Arc<RgbaImage>> {
        let mut g = self.lock();
        if matches!(g.placed.get(src), Some(PlacedState::Done(_))) {
            // Released by `release_decoded`: a small one decodes here, a large one on the blocking
            // pool, and the repaint event brings the caller back for it.
            match pixels(&mut g, &ImgKey::Placed(src.to_owned()), false) {
                Px::Ready(a) => return Some(a),
                Px::Wait(k) => {
                    drop(g);
                    self.spawn_redecode(k);
                    return None;
                }
                Px::Dead => {
                    g.placed.remove(src);
                }
            }
        }
        match g.placed.get(src) {
            Some(PlacedState::Done(_)) => unreachable!("handled above"),
            Some(PlacedState::InFlight) => return None,
            Some(PlacedState::Failed(at)) if at.elapsed() < PLACED_BACKOFF => return None,
            _ => {}
        }
        let net = g.net.clone()?;
        g.placed.insert(src.to_owned(), PlacedState::InFlight);
        drop(g);
        let store = self.clone();
        let path = src.to_owned();
        net.handle.clone().spawn(async move {
            let url = format!("{TILED_PREFIX}{path}");
            let res = fetch_image_png(&net.http, &url, CachePolicy::Revalidate, &net.cfg).await;
            let ok = res.is_ok();
            {
                let mut g = store.lock();
                match res {
                    Ok((img, png)) => {
                        g.placed
                            .insert(path.clone(), PlacedState::Done(Img::new(img, Some(png))));
                    }
                    Err(e) => {
                        tracing::warn!(target: "pa_assets", "could not load image {path}: {e}");
                        g.placed
                            .insert(path.clone(), PlacedState::Failed(Instant::now()));
                    }
                }
            }
            if ok {
                store.poke_repaint();
            }
        });
        None
    }

    /// Hands a placed image over without a network (tests, a host that has the bytes).
    pub fn insert_placed_image(&self, src: &str, image: RgbaImage) {
        self.lock()
            .placed
            .insert(src.to_owned(), PlacedState::Done(Img::new(image, None)));
    }

    /// [`insert_placed_image`](Self::insert_placed_image) with the PNG bytes kept (releasable).
    pub fn insert_placed_image_png(&self, src: &str, image: RgbaImage, png: Arc<[u8]>) {
        self.lock().placed.insert(
            src.to_owned(),
            PlacedState::Done(Img::new(image, Some(png))),
        );
    }

    /// Hands a ref image over without a network (tests).
    pub fn insert_ref_image(&self, path: &str, image: RgbaImage) {
        self.lock()
            .ref_images
            .insert(path.to_owned(), RefState::Done(Img::new(image, None)));
    }

    /// [`insert_ref_image`](Self::insert_ref_image) with the PNG bytes kept (releasable).
    pub fn insert_ref_image_png(&self, path: &str, image: RgbaImage, png: Arc<[u8]>) {
        self.lock()
            .ref_images
            .insert(path.to_owned(), RefState::Done(Img::new(image, Some(png))));
    }

    /// How many attempts a ref path has used.
    pub fn ref_attempts(&self, path: &str) -> u32 {
        self.lock().ref_attempts.get(path).copied().unwrap_or(0)
    }
}

/// A tileset fetched and decoded, ready to register.
#[derive(Debug, Clone)]
pub struct LoadedTileset {
    /// Tileset name.
    pub name: String,
    /// The image path it came from, relative to `assets/tiled` (`sets.json`'s `img`).
    pub path: String,
    /// The sheet.
    pub image: RgbaImage,
    /// Its grid: columns, rows from the image height, spacing, margin, cell size.
    pub grid: SheetGrid,
}

/// `{url, artFrame?, spec?: {frame}}` → a fetch. The frame is `artFrame ?? spec.frame ??` the
/// historical 16×32; a URL that is not an absolute path on the server is refused (DEV-ASSETS-1).
fn entry_fetch(id: &str, e: &Value) -> Option<SheetFetch> {
    let url = e.get("url")?.as_str()?;
    if !url.starts_with('/') || url.starts_with("//") {
        tracing::warn!(target: "pa_assets", "ignoring a sheet URL that is not a path on the server: {url}");
        return None;
    }
    let frame = e
        .get("artFrame")
        .filter(|f| f.is_object())
        .or_else(|| e.get("spec").and_then(|s| s.get("frame")));
    let dim = |k: &str, d: u32| {
        frame
            .and_then(|f| f.get(k))
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n >= 1.0 && *n <= 4096.0 && n.fract() == 0.0)
            .map_or(d, |n| n as u32)
    };
    Some(SheetFetch {
        id: id.to_owned(),
        url: url.to_owned(),
        frame_w: dim("w", DEFAULT_FRAME.0),
        frame_h: dim("h", DEFAULT_FRAME.1),
    })
}

enum AtlasAnswer {
    Ready(AtlasRef),
    Wait(ImgKey),
    None,
}

fn atlas_frame(g: &mut Inner, id: &str) -> AtlasAnswer {
    if let Some(f) = g.atlas_frames.get(id) {
        return AtlasAnswer::Ready(*f);
    }
    let Some(r) = g
        .atlas
        .as_ref()
        .and_then(|a| a.manifest.frames.get(id))
        .copied()
    else {
        return AtlasAnswer::None;
    };
    let px = match pixels(g, &ImgKey::Atlas, false) {
        Px::Ready(px) => px,
        Px::Wait(k) => return AtlasAnswer::Wait(k),
        Px::Dead => return AtlasAnswer::None,
    };
    let Some(f) = g.packer.pack_frame(FrameSource {
        border: Border::FromSource,
        ..FrameSource::cell(&px, (r.x, r.y, r.w, r.h))
    }) else {
        return AtlasAnswer::None;
    };
    g.atlas_frames.insert(id.to_owned(), f);
    AtlasAnswer::Ready(f)
}

/// What a ref path currently is. The atlas's own image and the file of a registered tileset are
/// held already (DEV-ASSETS-5): the TS fetched each of them a second time as a ref image, and
/// every image a catalog ref names today is one of those. An image whose pixels are gone for good
/// (a decode that failed twice) is unknown, so it is fetched again like any other.
fn ref_lookup(g: &Inner, path: &str) -> RefLookup {
    let alive = |i: &Img| i.px.is_some() || i.png.is_some();
    match g.ref_images.get(path) {
        Some(RefState::Done(i)) if alive(i) => RefLookup::Held(ImgKey::Ref(path.to_owned())),
        Some(RefState::Done(_)) => RefLookup::Unknown,
        Some(RefState::InFlight) => RefLookup::InFlight,
        None => {
            if g.atlas
                .as_ref()
                .is_some_and(|a| a.manifest.image == path && alive(&a.image))
            {
                return RefLookup::Held(ImgKey::Atlas);
            }
            match g.tileset_paths.get(path) {
                Some(n) if g.tilesets.get(n).is_some_and(alive) => {
                    RefLookup::Held(ImgKey::Tileset(n.clone()))
                }
                _ => RefLookup::Unknown,
            }
        }
    }
}

enum RefAnswer {
    Ready(AtlasRef),
    Pending,
    /// The image is held but its pixels were released and it is large: decode it, draw nothing.
    Redecode(ImgKey),
    /// The image was unknown and attempts remained: its attempt is counted and it is marked in
    /// flight; spawn the fetch of this path.
    Start(String),
    None,
}

/// Counts an attempt at a ref image and marks it in flight. False when the attempts are spent.
fn begin_ref_attempt(g: &mut Inner, path: &str) -> bool {
    let attempts = g.ref_attempts.get(path).copied().unwrap_or(0);
    if attempts >= REF_IMAGE_ATTEMPTS {
        return false;
    }
    g.ref_attempts.insert(path.to_owned(), attempts + 1);
    g.ref_images.insert(path.to_owned(), RefState::InFlight);
    true
}

fn ref_frame(g: &mut Inner, id: &str) -> RefAnswer {
    let Some(r) = g.refs.get(id).cloned() else {
        return RefAnswer::None;
    };
    match ref_lookup(g, &r.img) {
        RefLookup::InFlight => RefAnswer::Pending,
        RefLookup::Unknown => {
            // The attempt is counted and the image marked in flight HERE, under the lock that made
            // the decision: the task that fetches it starts later, and a second draw in between
            // must find the marker, not start a second fetch.
            if begin_ref_attempt(g, &r.img) {
                RefAnswer::Start(r.img)
            } else {
                RefAnswer::None
            }
        }
        RefLookup::Held(key) => {
            let rect = [r.x, r.y, r.w, r.h];
            if let Some(f) = g.ref_frames.get(&r.img).and_then(|m| m.get(&rect)) {
                return RefAnswer::Ready(*f);
            }
            let img = match pixels(g, &key, false) {
                Px::Ready(img) => img,
                Px::Wait(k) => return RefAnswer::Redecode(k),
                Px::Dead => return RefAnswer::None,
            };
            match g.packer.pack_frame(FrameSource {
                border: Border::FromSource,
                ..FrameSource::cell(&img, (r.x, r.y, r.w, r.h))
            }) {
                Some(f) => {
                    g.ref_frames.entry(r.img).or_default().insert(rect, f);
                    RefAnswer::Ready(f)
                }
                None => RefAnswer::None,
            }
        }
    }
}

fn img_mut<'a>(g: &'a mut Inner, key: &ImgKey) -> Option<&'a mut Img> {
    match key {
        ImgKey::Sheet(id) => g.sheets.get_mut(id).map(|s| &mut s.image),
        ImgKey::Tileset(n) => g.tilesets.get_mut(n),
        ImgKey::Atlas => g.atlas.as_mut().map(|a| &mut a.image),
        ImgKey::Ref(p) => match g.ref_images.get_mut(p) {
            Some(RefState::Done(i)) => Some(i),
            _ => None,
        },
        ImgKey::Placed(p) => match g.placed.get_mut(p) {
            Some(PlacedState::Done(i)) => Some(i),
            _ => None,
        },
    }
}

/// The pixels of a held image. Released and at most [`SMALL_DECODE_BYTES`] (or `any_size`): decoded
/// right here and held again, counted in `decoded_again`. Released and larger: [`Px::Wait`], and the
/// caller starts [`ArtStore::spawn_redecode`] once it has dropped the lock.
fn pixels(g: &mut Inner, key: &ImgKey, any_size: bool) -> Px {
    let Some(img) = img_mut(g, key) else {
        return Px::Dead;
    };
    if let Some(p) = &img.px {
        return Px::Ready(p.clone());
    }
    let Some(png) = img.png.clone() else {
        return Px::Dead;
    };
    if !any_size && img.decoded_bytes() > SMALL_DECODE_BYTES {
        return Px::Wait(key.clone());
    }
    match decode_png(&png, DecodeOpts::default()) {
        Ok(i) => {
            let a = Arc::new(i);
            img.px = Some(a.clone());
            g.decoded_again += 1;
            Px::Ready(a)
        }
        Err(e) => {
            tracing::warn!(target: "pa_assets", "could not decode {key:?} again: {e}");
            img.png = None;
            Px::Dead
        }
    }
}

/// The frame of a cell already packed, without touching pixels.
fn cached_cell(s: &Sheet, dir: i32, col: u32, seated: bool) -> Option<CellDraw> {
    let spec = s.geom.cell(dir, i64::from(col), seated);
    let (_, want_row, c) = cell_key(dir, spec.src.0 / s.geom.frame_w, seated);
    let frame = *s.frames.get(&FrameKey::Cell(seated, want_row, c))?;
    Some(CellDraw {
        frame,
        mirror: spec.mirror,
        shift_y: spec.shift_y,
    })
}

/// Packs (or finds) one cell of a sheet whose pixels are at hand.
fn cut_cell(
    s: &mut Sheet,
    px: &RgbaImage,
    packer: &mut AtlasPacker,
    dir: i32,
    col: u32,
    seated: bool,
) -> Option<CellDraw> {
    let spec = s.geom.cell(dir, i64::from(col), seated);
    let (_, want_row, c) = cell_key(dir, spec.src.0 / s.geom.frame_w, seated);
    let key = FrameKey::Cell(seated, want_row, c);
    let frame = match s.frames.get(&key) {
        Some(f) => *f,
        None => {
            let f = packer.pack_frame(FrameSource {
                image: px,
                rect: spec.src,
                mirror: spec.mirror,
                shift_y: spec.shift_y,
                border: Border::Transparent,
            })?;
            s.frames.insert(key, f);
            f
        }
    };
    Some(CellDraw {
        frame,
        mirror: spec.mirror,
        shift_y: spec.shift_y,
    })
}

fn layer_key(s: &Sheet, spec: &crate::sheet::CellSpec) -> FrameKey {
    FrameKey::Layer(spec.src.1 / s.geom.frame_h, spec.src.0 / s.geom.frame_w)
}

fn cut_layer(
    s: &mut Sheet,
    px: &RgbaImage,
    packer: &mut AtlasPacker,
    row: u32,
    col: u32,
) -> Option<AtlasRef> {
    let spec = s.geom.layer(i64::from(row), i64::from(col));
    let key = layer_key(s, &spec);
    if let Some(f) = s.frames.get(&key) {
        return Some(*f);
    }
    let f = packer.pack_frame(FrameSource::cell(px, spec.src))?;
    s.frames.insert(key, f);
    Some(f)
}

/// Packs every cell a small sheet can be asked for, both ways it is addressed (by direction, not
/// seated; by row), before its pixels are given back. Seated cells are left: see
/// [`ArtStore::release_decoded`].
fn prepack_sheet(s: &mut Sheet, px: &RgbaImage, packer: &mut AtlasPacker) {
    for col in 0..s.geom.cols {
        for dir in 0..4 {
            cut_cell(s, px, packer, dir, col, false);
        }
        for row in 0..s.geom.rows {
            cut_layer(s, px, packer, row, col);
        }
    }
}

/// A convenience for hosts: fetches and registers one sheet (`withSheet`). A failure is logged
/// and leaves the entry without art; it is not retried (only a later message announcing the entry
/// fetches again).
pub async fn load_sheet(store: &ArtStore, net: &ArtNet, f: &SheetFetch) -> Result<(), AssetError> {
    let policy = policy_for_art_url(&f.url);
    match fetch_image_png(&net.http, &f.url, policy, &net.cfg).await {
        Ok((img, png)) => {
            store.register_sheet_png(&f.id, img, f.frame_w, f.frame_h, Some(f.url.clone()), png);
            Ok(())
        }
        Err(e) => {
            tracing::warn!(target: "pa_assets", "could not load art {}: {e}", f.url);
            Err(e)
        }
    }
}
