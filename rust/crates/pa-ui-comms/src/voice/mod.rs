//! Mumble voice (mumble.md, MUMBLE-01..59).
//!
//! Desktop: [`service`] runs `pa-mumble`'s controller on the shared audio engine and folds its
//! events into `pa_mumble::view::VoiceModel`; [`panel`] is the Mumble window (header with the
//! enable switch and status, mic / sound / register, devices and sliders, channel tree with row
//! menus and ears, activity log, settings form with the hotkey recorder, the certificate prompt).
//!
//! Browser: MUMBLE-01 — voice exists only where the raw TCP socket exists. The Phaser client drew
//! no Mumble panel in a browser; here a menu may still open the panel id, so it says why instead.

#[cfg(not(target_arch = "wasm32"))]
pub mod hotkey;
#[cfg(not(target_arch = "wasm32"))]
pub mod panel;
#[cfg(not(target_arch = "wasm32"))]
pub mod view;
#[cfg(not(target_arch = "wasm32"))]
pub mod probe;
#[cfg(not(target_arch = "wasm32"))]
pub mod service;

use bevy::prelude::*;

pub struct VoicePlugin;

impl Plugin for VoicePlugin {
    fn build(&self, app: &mut App) {
        #[cfg(not(target_arch = "wasm32"))]
        app.add_plugins(service::MumblePlugin);
        #[cfg(target_arch = "wasm32")]
        app.add_systems(bevy_egui::EguiPrimaryContextPass, web_note);
    }
}

/// Whether this build has Mumble at all (the HUD and menus may ask).
pub const AVAILABLE: bool = cfg!(not(target_arch = "wasm32"));

#[cfg(target_arch = "wasm32")]
fn web_note(mut contexts: bevy_egui::EguiContexts, mut panels: ResMut<pa_client_core::Panels>) -> Result {
    use pa_client_core::kit;
    let mut open = panels.is_open(crate::ids::MUMBLE);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let screen = ctx.content_rect();
    kit::panel(
        &ctx,
        "pa-mumble",
        "🎧 Mumble",
        &mut open,
        bevy_egui::egui::pos2(screen.right() - 380.0, 56.0),
        330.0,
        |ui| {
            ui.label("Mumble voice needs the desktop app.");
            ui.add_space(4.0);
            kit::caption(
                ui,
                "A browser cannot open the raw network connection a Mumble server speaks. Calls in meeting areas work here; for Mumble, use the desktop client.",
            );
        },
    );
    panels.set(crate::ids::MUMBLE, open);
    Ok(())
}
