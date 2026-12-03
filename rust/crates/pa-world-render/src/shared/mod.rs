//! Presentation-side ports of `shared/src/office` and the pure parts of `client/src/render`.
//!
//! Each file names its TypeScript source. The pose, cadence, spec, effect and tvScreen tables are
//! `pa-sim`'s (re-exported here, so the renderer and the engine share one implementation); what
//! lives here is the presentation half the engine has no use for.

pub mod camera_math;
pub mod constants;
pub mod furniture;
pub mod helmet;
pub mod kart;
pub mod smoother;
pub mod tv;
pub mod warp;

pub use pa_sim::sprites::{character_spec, pose_frames};
pub use pa_sim::{effects, pose_cadence};
#[cfg(test)]
mod golden;
