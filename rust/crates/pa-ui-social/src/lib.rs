//! Social chrome: chat and commands, HUD bar and online list, zones and travel, the main menu and help, kiosk boards.
//!
//! Depends on `pa-client-core` only (see its crate doc for the contract).
//!
//! Panel ids drawn here: `chat`, `online`, `zone`, `space`, `more`, `help` (see [`common::ids`]);
//! opened for other areas: `settings`, `audio`, `mumble`, `matrix`, `assets`, `admin`, `time`.
//! Exactly one of the popovers in [`common::ids::MENUS`] is open at a time, whoever opened it.

pub mod boards;
pub mod chat;
pub mod commands;
pub mod common;
pub mod hud;
pub mod linkify;
pub mod menus;
pub mod nav;
pub mod zones;

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;

pub use nav::GoToZone;

pub struct SocialPlugin;

impl Plugin for SocialPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<common::StatusLine>()
            .init_resource::<common::Primitives>()
            .init_resource::<common::DialogSlot>()
            .add_plugins((
                nav::NavPlugin,
                chat::ChatPlugin,
                hud::HudPlugin,
                zones::ZonesPlugin,
                menus::MenusPlugin,
                boards::BoardsPlugin,
            ))
            .add_systems(EguiPrimaryContextPass, common::draw_primitives);
    }
}
