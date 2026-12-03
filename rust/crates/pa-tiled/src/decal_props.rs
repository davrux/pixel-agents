//! The decal properties — port of `server/src/tiled/decalProps.ts`.
//!
//! A decal is map art and nothing else. The one decision about it beyond which picture it is —
//! flat or standing — lives on the LAYER (`occludes`), not on the tile: whether a picture is
//! background or an obstacle is a fact about the place, and a tile-layer cell has nowhere to
//! carry an override.

use crate::furniture_props::{PropDefault, TileProp};

/// The DecalLayer property deciding how everything painted on it sorts. Absent/false = flat.
pub const DECAL_LAYER_OCCLUDES: &str = "occludes";

/// `DECAL_TILE_PROPS`: every property a DecalTile carries, with its default.
pub const DECAL_TILE_PROPS: &[TileProp] = &[TileProp {
    name: "label",
    default: PropDefault::Str(""),
    property_type: None,
}];
