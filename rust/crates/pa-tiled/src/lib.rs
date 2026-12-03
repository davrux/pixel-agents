//! The Tiled import pipeline, ported from `server/src/tiled/*` (plus `layoutSanitize.ts` and the
//! layout version migration): a `.tmj` becomes a [`pa_world::layout::Layout`], a pushed map is
//! validated and imported, bundled maps seed empty zones, and the furniture atlas is baked.
//!
//! The rules of AGENTS.md's "Content pipeline" hold unchanged: ids are identity, tilesets are
//! append-only and a map's gid ranges end at the next `firstgid`, the LAYER decides what is
//! ground/wall/decal, flips survive, a turn that cells cannot carry is dropped loudly, a push over
//! `MAX_COLS`×`MAX_ROWS` is refused, and a bundled map only seeds a zone that has none.

pub mod action_props;
pub mod decal_props;
pub mod furniture_atlas;
pub mod furniture_props;
pub mod js;
pub mod layout_migrate;
pub mod layout_sanitize;
pub mod map_bridge;
pub mod seed_bundled_zones;
pub mod shared;
pub mod tiled_registry;
pub mod zone_import;
pub mod zone_push;

pub use map_bridge::{ImportedImage, TmjImportResult, import_tmj_to_layout, import_tmj_to_layout_with};
pub use tiled_registry::TiledRegistry;
