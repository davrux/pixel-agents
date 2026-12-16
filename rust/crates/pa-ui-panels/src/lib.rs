//! Panels and overlays: settings, dialogs, loading/reconnect/version overlays, labels and tooltips, the race HUD.
//!
//! Depends on `pa-client-core` (the contract), `pa-proto` (replicated state it draws over) and
//! `pa-race` (the race, helmet and kart tables, shared with the server).
//!
//! Panel ids this crate draws: `"settings"`, `"race-setup"`, `"race-records"`. Panel ids it opens
//! for others: `"avatar-creator"` and `"avatar-editor"` (Settings → Your avatar).

pub mod agent_mail;
pub mod avatars;
pub mod dialogs;
pub mod helmet;
pub mod http;
pub mod modal;
pub mod overlays;
pub mod race;
pub mod race_model;
pub mod settings;
pub mod state;

use bevy::prelude::*;

pub use modal::Modals;
pub use state::{Account, ViewerSettings};

/// Every panel's egui pass; the modal dialogs draw after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PanelsDraw;

pub struct PanelsPlugin;

impl Plugin for PanelsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Modals>()
            .add_plugins((
                settings::SettingsPlugin,
                dialogs::DialogsPlugin,
                overlays::OverlaysPlugin,
                race::RacePlugin,
            ))
            // The modal primitives last, so a dialog opened by any panel this frame is on top.
            .add_systems(bevy_egui::EguiPrimaryContextPass, draw_modals.after(PanelsDraw));
    }
}

fn draw_modals(mut contexts: bevy_egui::EguiContexts, mut modals: ResMut<Modals>) -> Result {
    modal::show(contexts.ctx_mut()?, &mut modals);
    Ok(())
}
