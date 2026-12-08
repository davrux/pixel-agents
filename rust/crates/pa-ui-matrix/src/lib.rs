//! The Matrix chat UI, over the `pa-matrix` library. Depends on `pa-client-core` for the
//! contract (see its crate doc).
//!
//! - [`matrix`]: the plugin — starts the service under the viewer's identity, pumps its events,
//!   draws the `"matrix"` panel, executes side effects.
//! - [`state`]: everything the panel knows, and the pure rules (navigation, composer, list).
//! - [`manage`]: room management (invitations, members, new chat / group, join, profile picture).
//! - [`view`]: the egui views.
//! - [`media`]: pictures as textures (avatars, message pictures, GIF frames, the lightbox).
//! - [`platform`], [`files`]: storage and secrets per target, file chooser and downloads.
//!
//! egui lays text out left to right only (no bidi): right-to-left names and messages render in
//! logical order.

pub mod files;
pub mod manage;
pub mod matrix;
pub mod media;
pub mod platform;
pub mod probe;
pub mod state;
pub mod view;

pub use matrix::{MatrixPlugin, MatrixUnread};
