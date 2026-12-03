//! The admin overlay (`client/src/admin/*`, EDITORS-01..24, 71): Users, Zones, Meetings, Arcade,
//! Quotes and Sign-in over the `/admin/*` routes, for global admins. Panel id `"admin"`.
//!
//! The server decides who may do what; this only presents and calls. The zone widgets in
//! [`widgets`] are the ones the in-game zone panel needs too.

pub mod api;
pub mod lint;
pub mod view;
pub mod widgets;

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;

pub struct AdminPlugin;

impl Plugin for AdminPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<view::AdminUi>()
            .add_systems(EguiPrimaryContextPass, view::admin_overlay);
    }
}
