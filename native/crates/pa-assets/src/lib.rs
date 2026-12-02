//! All art (wave 4): the loading-phase machine with its deadlines, `sets.json`, tilesets named by
//! the layout, the furniture atlas, ref images with retries, the character/pet/effect/vehicle
//! sheet store with ETags, asset messages, CPU-side atlas packing that reproduces `sprites.ts`
//! (producing [`PageUpload`]s for pa-render), missing-art rules, hot paths, and television
//! pictures.
//!
//! Art still in flight draws nothing (DEV-07); a late ref image wakes the loop (DEV-05); each
//! loading fetch times out after 30 s (DEV-03).
//!
//! | module | what | IDs |
//! |---|---|---|
//! | [`packer`] | the runtime atlas: gutter, content dedupe, bounded pages, never evict | RENDER-14 |
//! | [`sheet`] | sheet cell addressing: rows, mirror, the 28 % seated shift | RENDER-12, RENDER-15, EDITORS-51 |
//! | [`sets`] | `sets.json`, the atlas manifest, the sets a layout names | HTTP-21, HTTP-22, RENDER-09, RENDER-10 |
//! | [`fetch`], [`cache`] | one request helper: bearer, timeout, ETag revalidation, disk cache | HTTP-23, HTTP-44, DEV-03 |
//! | [`store`] | [`ArtStore`]: sheets, tilesets, atlas, ref and placed images, lookups, missing-art rules | RENDER-11..15, RENDER-43 |
//! | [`bridge`] | [`AssetBridge`]: asset messages to fetches, the waits of the loading phase, hot paths | WIRE-19, WIRE-21, EDITORS-52, RENDER-44 |
//! | [`loader`] | [`Loader`]: the loading phase and its deadline | RENDER-08, HTTP-39, SCENE-01, UI-23, EDITORS-53 |
//! | [`tv`] | [`TvPictures`]: television picture fetch, decode, per-picture lifetime | HTTP-26, EDITORS-67 |
//!
//! ## Using it
//!
//! One [`ArtStore`] per visit (RENDER-52: zone travel and reconnect start empty). The host
//! attaches the network once ([`ArtStore::attach`]), gives every server message to
//! [`AssetBridge::on_message`], runs [`Loader::run`] while the loading overlay is up, and from
//! then on only asks: [`ArtStore::cell`], [`ArtStore::tileset`], [`ArtStore::furniture_frame`],
//! [`ArtStore::placed_image`]. Whatever the packer produced since the last frame comes out of
//! [`ArtStore::take_uploads`] for pa-render. [`ArtEvent`]s say when the loop must wake.
//!
//! Deviations from the TypeScript are `DEV-ASSETS-n` rows in `native/docs/OPEN.md`.

use std::time::Duration;

pub mod bridge;
pub mod cache;
pub mod fetch;
pub mod loader;
pub mod packer;
pub mod sets;
pub mod sheet;
pub mod store;
pub mod tv;

pub use bridge::{AssetBridge, SharedWaits, Waits};
pub use cache::ArtCache;
pub use fetch::{CachePolicy, FetchConfig};
pub use loader::{LoadOutcome, LoadProgress, LoadStep, Loader, LoaderConfig};
pub use packer::{AtlasPacker, Border, DEFAULT_MAX_PAGES, FrameSource};
pub use sets::{AtlasManifest, SetsJson, parse_manifest, parse_sets_json};
pub use sheet::{CellSpec, SheetGeom};
pub use store::{
    ArtEvent, ArtNet, ArtNotify, ArtStats, ArtStore, FrameLookup, LoadedTileset, SheetFetch,
    SheetInfo, effect_sheet_id, vehicle_sheet_id,
};
pub use tv::{TexUpload, TvDelta, TvFetch, TvLayer, TvPictureInfo, TvPictures};

/// Deadline on the websocket waits of the loading phase (`LOADING_DEADLINE_MS`).
pub const LOADING_DEADLINE: Duration = Duration::from_secs(15);
/// Per-fetch timeout (DEV-03).
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
/// Ref image attempts (`MAX_REF_ATTEMPTS`).
pub const REF_IMAGE_ATTEMPTS: u32 = 3;
/// The repaint after a ref image lands is coalesced into one per this interval.
pub const REPAINT_COALESCE: Duration = Duration::from_millis(50);

/// Asset errors.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// Network.
    #[error(transparent)]
    Net(#[from] pa_net::NetError),
    /// Decode.
    #[error(transparent)]
    Media(#[from] pa_media::MediaError),
    /// A non-2xx answer (`<path>: HTTP <status>`, the TS's text).
    #[error("{path}: HTTP {status}")]
    Status {
        /// The request path.
        path: String,
        /// The status.
        status: u16,
    },
    /// A request did not finish within [`FETCH_TIMEOUT`] (DEV-03).
    #[error("{0}: timed out")]
    Timeout(String),
    /// A JSON document that is not JSON.
    #[error("{path}: {reason}")]
    Json {
        /// The request path.
        path: String,
        /// Why.
        reason: String,
    },
    /// The atlas manifest is unusable.
    #[error("{0}")]
    Manifest(String),
    /// The furniture atlas does not match its manifest: a manifest and an atlas from different
    /// bakes would draw the wrong art with complete confidence.
    #[error("atlas is {got_w}×{got_h}, manifest says {want_w}×{want_h}")]
    AtlasMismatch {
        /// The image's width.
        got_w: u32,
        /// The image's height.
        got_h: u32,
        /// The manifest's width.
        want_w: u32,
        /// The manifest's height.
        want_h: u32,
    },
    /// A picture that declares more pixels than any art has.
    #[error("the picture is {w}×{h}, over the limit")]
    TooBig {
        /// Declared width.
        w: u32,
        /// Declared height.
        h: u32,
    },
    /// The decoder could not run.
    #[error("{0}")]
    Decode(String),
    /// `sets.json` could not be had.
    #[error("sets.json: {0}")]
    Sets(String),
}

/// Where a packed frame lives in the runtime atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AtlasRef {
    /// Page index (pa-render `PageId`).
    pub page: u32,
    /// x of the frame itself (inside its gutter).
    pub x: u32,
    /// y.
    pub y: u32,
    /// w.
    pub w: u32,
    /// h.
    pub h: u32,
}

/// A sub-rect upload for pa-render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageUpload {
    /// Page index (a new index means "allocate").
    pub page: u32,
    /// Target rect: the padded block, frame plus gutter, so the gutter lands in the page too.
    pub rect: AtlasRef,
    /// Straight RGBA8, `rect.w * rect.h * 4` bytes.
    pub rgba: Vec<u8>,
}

/// A sheet cell resolved for drawing (render.md §8.1 row 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellDraw {
    /// Pixels. The mirror and the shift are already applied to them.
    pub frame: AtlasRef,
    /// Whether the pixels were written mirrored (a three-row sheet's `left`). Informational.
    pub mirror: bool,
    /// How far the pixels were written down (the clipped 28 % of a seated placeholder).
    /// Informational.
    pub shift_y: u32,
}
