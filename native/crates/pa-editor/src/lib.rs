//! The character and pet editor (wave 5): the edit model, tools, previews and pet config; save (PNG
//! plus `X-Pixel-Sheet`), export, import, delete/reset and copy; the avatar generator; the Settings
//! avatar block, templates and the Assets panel. The canvas is an egui NEAREST texture.
//!
//! ## Shape
//!
//! * [`model`] is the edit model, a pure port of `CharacterEditor.ts` (fixture-tested step by step
//!   against the original, `tests/model_fixtures.rs`); [`import`], [`generator`] and [`sprite`]
//!   are the pixel side. None of them knows egui.
//! * [`Editor`] is the window; [`generator_ui::GeneratorUi`] the avatar generator overlay;
//!   [`blocks`] the Settings avatar block, the template swatch row and the Assets panel.
//! * Views are pure: they return [`Intent`]s and pa-app executes them (the HTTP saves, the file
//!   dialogs, the room messages). What an execution answers comes back through
//!   [`Editor::save_finished`], [`Editor::files_picked`] and [`Editor::assets_changed`].
//!
//! Deviations from the TypeScript are `DEV-ED-n` rows in `native/docs/OPEN.md`.

pub mod blocks;
pub mod catalog;
pub mod editor;
pub mod generator;
pub mod generator_ui;
mod gfx;
pub mod import;
pub mod look;
pub mod model;
pub mod sprite;

pub use blocks::{
    AssetsPanel, AvatarBlock, assets_panel, avatar_block, start_from_template, thumbnail_texture,
};
pub use catalog::Catalog;
pub use editor::Editor;
pub use generator_ui::GeneratorUi;
pub use pa_kit::KitIntent;

/// Editor category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    /// Gallery character skin (`agent`).
    Character,
    /// Pet.
    Pet,
    /// The own avatar (`me`).
    Avatar,
}

/// Why the editor is being left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// `← Back`: the host reopens the Assets panel or Settings.
    Back,
    /// A menu change or a press on the world (EDITORS-74): just close.
    Close,
}

/// What a file pick is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickPurpose {
    /// `⇩ Import character…`: several files at once, a `.png` and optionally its `.json`.
    ImportCharacter,
    /// `Load PNG…` of the frame importer: one image of any format.
    ImportFrames,
}

/// What the editor asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects.
    Kit(KitIntent),
    /// A room message (`deleteAsset`, `avatarFromTemplate`, `avatarToTemplate`).
    Send(pa_net::ClientMsg),
    /// `POST /art/avatar`. `quiet`: nobody waits for the answer (the generator's save); a failure is
    /// only logged. Otherwise answer through [`Editor::save_finished`].
    SaveAvatar {
        /// The sheet.
        png: Vec<u8>,
        /// The `X-Pixel-Sheet` value.
        header: String,
        /// Nobody waits for the answer.
        quiet: bool,
    },
    /// `POST /art/asset/<type>/<name>` (admin).
    SaveAsset {
        /// `character` or `pet`.
        asset_type: String,
        /// The asset id.
        name: String,
        /// The sheet.
        png: Vec<u8>,
        /// The `X-Pixel-Sheet` value.
        header: String,
        /// Nobody waits for the answer (the Assets panel's `Copy`).
        quiet: bool,
    },
    /// Write `<stem>.png` and, when present, `<stem>.json` where the user chooses.
    Export {
        /// `<name or id>`.
        stem: String,
        /// The four-row sheet.
        png: Vec<u8>,
        /// The manifest, unless the layout is the historical default.
        manifest: Option<String>,
    },
    /// Open a file picker for the editor.
    PickFiles(PickPurpose),
    /// The Assets panel's `Edit` and `＋ New avatar`: close the panel and open the editor on
    /// `template` (`None` = a new blank avatar), with Back returning to the Assets panel.
    OpenEditor {
        /// The category.
        category: Category,
        /// The asset id, or `None` for a new blank entity.
        template: Option<String>,
    },
    /// Settings `✨ Create`: show the generator.
    OpenGenerator,
    /// Settings `✏ Edit`: open the editor on the own avatar.
    EditAvatar,
    /// The generator's `Edit pixels`: after the quiet save intent, open the editor on this data
    /// ([`Editor::open_composed`]).
    EditPixels {
        /// What the generator composed.
        composed: generator::Composed,
    },
    /// Leave towards the Assets panel or Settings.
    Back,
    /// Close.
    Close,
}

/// What a save answered, worded as the editor shows it (`saveSheetHttp`): `Ok` for a 2xx, else the
/// body's `error` (a string) or `HTTP <status>`; a request that threw is its message
/// (`could not reach the server` when it has none).
pub fn save_answer(
    status: Option<u16>,
    body: Option<&str>,
    throws: Option<&str>,
) -> Result<(), String> {
    if let Some(msg) = throws {
        return Err(if msg.is_empty() {
            "could not reach the server".to_owned()
        } else {
            msg.to_owned()
        });
    }
    let status = status.unwrap_or(200);
    if status < 300 {
        return Ok(());
    }
    let error = body
        .and_then(|b| serde_json::from_str::<serde_json::Value>(b).ok())
        .and_then(|v| {
            v.get("error")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        });
    Err(error.unwrap_or_else(|| format!("HTTP {status}")))
}
