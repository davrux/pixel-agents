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
use bevy::render::{mesh::allocator::MeshAllocatorSettings, slab_allocator::SlabAllocatorSettings, RenderApp};

pub use draw::depth_to_z;

pub struct RenderPlugin;

/// Mesh slabs this small: the world draws sprites from a handful of quad meshes, so Bevy's default
/// 1 MiB-to-512 MiB slabs only buy bookkeeping. Each slab's allocator sizes its node table by the
/// slab's slot count (vendored `offset-allocator`), which at 64 KiB is under 1 MB per slab instead
/// of 4 MB; four slabs were 16 MB of resident memory. A mesh over 32 KiB gets its own buffer,
/// Bevy's normal path for a large mesh.
fn mesh_slabs() -> MeshAllocatorSettings {
    MeshAllocatorSettings {
        slab_allocator_settings: SlabAllocatorSettings {
            min_slab_size: 16 * 1024,
            max_slab_size: 64 * 1024,
            large_threshold: 32 * 1024,
            growth_factor: 1.5,
        },
        ..default()
    }
}

impl Plugin for RenderPlugin {
    fn build(&self, app: &mut App) {
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.insert_resource(mesh_slabs());
        }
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
