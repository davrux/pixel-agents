//! The character and pet editor (`client/src/editor/*`), the avatar generator
//! (`CharacterCreator.ts`), the Assets panel and the gallery of templates they work on.
//!
//! Panels (ids in [`pa_client_core::Panels`]):
//! - `"editor"` — the pixel editor. What it opens on is [`EditorTarget`]; opened with no target
//!   (Settings → "Edit my avatar") it edits the viewer's own avatar.
//! - `"assets"` — the admin Assets panel: gallery skins and pets, Edit / Copy / Delete|Reset / New.
//! - `"avatar-creator"` — the generator ("✨ Create Character").
//! - `"avatar-editor"` — opened by Settings → Your avatar → Edit: the editor on the viewer's own
//!   avatar, with `← Back` to Settings.

pub mod assets;
pub mod gallery;
pub mod generator;
pub mod generator_ui;
mod chrome;
mod gfx;
pub mod import;
pub mod model;
pub mod sprite;
pub mod view;

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;

pub use gallery::Gallery;

/// `"avatar-editor"` (Settings → Your avatar → ✏ Edit) is the editor on our own avatar.
fn avatar_editor(
    mut panels: ResMut<pa_client_core::Panels>,
    mut target: ResMut<EditorTarget>,
    viewer: Res<pa_client_core::net::Viewer>,
) {
    if !panels.is_open("avatar-editor") {
        return;
    }
    panels.close("avatar-editor");
    target.request = Some(EditRequest {
        category: Category::Avatar,
        id: Some(format!("{}{}", gallery::AVATAR_PREFIX, viewer.user_id)),
        back_to: Some("settings"),
        composed: None,
    });
    panels.open("editor");
}

/// Editor category (3.7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    /// Gallery character skin (`agent`).
    Character,
    /// Pet.
    Pet,
    /// The own avatar (`me`).
    Avatar,
}

/// What the editor opens on next. Set it, then open the `"editor"` panel.
#[derive(Resource, Default, Debug, Clone)]
pub struct EditorTarget {
    pub request: Option<EditRequest>,
}

/// One request to edit something.
#[derive(Debug, Clone, PartialEq)]
pub struct EditRequest {
    pub category: Category,
    /// The template id; `None` = a new blank entity (characters only).
    pub id: Option<String>,
    /// The panel `← Back` reopens (`"assets"` or `"settings"`).
    pub back_to: Option<&'static str>,
    /// Open on these pixels instead of the template (the generator's `Edit pixels`).
    pub composed: Option<generator::Composed>,
}

pub struct EditorPlugin;

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Gallery>()
            .init_resource::<EditorTarget>()
            .init_resource::<view::EditorUi>()
            .init_resource::<assets::AssetsUi>()
            .init_resource::<generator_ui::GeneratorUi>()
            .init_resource::<crate::tv::TvDialog>()
            .add_systems(Update, (gallery::sync_gallery, crate::tv::on_tv_ready, avatar_editor))
            .add_systems(
                EguiPrimaryContextPass,
                (
                    assets::assets_panel,
                    generator_ui::generator_panel,
                    view::editor_panel,
                    crate::tv::tv_dialog,
                )
                    .chain(),
            );
    }
}
