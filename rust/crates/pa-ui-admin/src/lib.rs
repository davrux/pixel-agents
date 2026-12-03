//! Admin overlay, the character/pet editor with the avatar generator and the Assets panel, and the
//! television picture dialog.
//!
//! Depends on `pa-client-core` for the contract (panels, server messages, credentials, the kit).
//! Panel ids this crate draws: `"admin"`, `"editor"`, `"assets"`, `"avatar"`,
//! `"avatar-creator"`, `"avatar-editor"` (an alias that opens `"editor"` on the own avatar),
//! `"tv-dialog"`.

pub mod admin;
pub mod editor;
pub mod files;
pub mod http;
pub mod media;
pub mod shared;
pub mod tv;

use bevy::prelude::*;

pub struct AdminPlugin;

impl Plugin for AdminPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((admin::AdminPlugin, editor::EditorPlugin));
    }
}
