//! The world: the static map, pawns (characters, pets, karts), effects, the camera and pointer
//! input on the world. A renderer only (invariant 2): it draws replicated state and presents frame
//! phases; every decision is the server's.

pub mod art;
pub mod camera;
pub mod characters;
pub mod clock;
pub mod draw;
pub mod input;
pub mod karts;
pub mod map;
pub mod pace;
pub mod pets;
pub mod shared;
pub mod tv;

use bevy::prelude::*;

pub use draw::depth_to_z;

pub struct RenderPlugin;

impl Plugin for RenderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<clock::FrameClock>()
            .init_resource::<draw::PaceRequest>()
            .add_systems(Startup, draw::setup)
            .add_systems(First, clock::tick)
            .add_systems(Last, draw::despawn_orphans)
            .add_plugins((
                art::ArtPlugin,
                map::MapPlugin,
                tv::TvPlugin,
                karts::KartsPlugin,
                characters::CharactersPlugin,
                pets::PetsPlugin,
                camera::CameraPlugin,
                input::InputPlugin,
                pace::PacePlugin,
            ));
    }
}
