//! Character, pet and avatar art — ports of `server/src/art/*`, `artApi.ts`, `artSaveApi.ts` and
//! the character/pet half of the asset bundle.

pub mod api;
pub mod bundle;
pub mod guard;
pub mod sheet_png;
pub mod spec;

/// The reserved asset type of a user's private avatar (one row of `assets`, keyed by user id).
pub const PLAYER_AVATAR: &str = "playerAvatar";
