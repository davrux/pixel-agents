//! Arcade cabinets and time tracking.
//!
//! Depends on `pa-client-core` only (see its crate doc for the contract). Draws the panels
//! `"arcade"` (picker, lobby, cabinet) and `"time"` (the time clock).

pub mod arcade;
#[cfg(not(target_arch = "wasm32"))]
pub mod bridge;
pub mod http;
pub mod model;
pub mod timetracking;
pub mod tt_model;
#[cfg(not(target_arch = "wasm32"))]
pub mod tt_native;
#[cfg(target_arch = "wasm32")]
mod web_host;

use bevy::prelude::*;

pub struct ArcadePlugin;

impl Plugin for ArcadePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((arcade::ArcadePlugin, timetracking::TimetrackingPlugin));
    }
}
