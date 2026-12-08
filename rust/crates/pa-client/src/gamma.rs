//! Translucent pixels blend the way the original's browser blends them: on the ENCODED colour
//! values. Bevy's default is to blend in linear light, which is physically right and visibly
//! lighter — measured 2026-12-04, a 55 % black backdrop over the 136-grey road gave 94 here where
//! the original gives 61, and every translucent decal, shadow and text edge was off the same way.
//!
//! Bevy has the switch for the world ([`CompositingSpace::Srgb`] on the camera: the main texture
//! becomes `Rgba8Unorm` and sprites write encoded values). bevy_egui 0.43.1 does not know it: its
//! pipeline is specialised for an sRGB target whatever the camera says, and its shader decodes to
//! linear before it writes. So this module is the bridge, and it is all or nothing:
//!
//! 1. the egui shader's last line is rewritten to return the gamma colour it has already computed;
//! 2. after bevy_egui queued its pipelines, they are re-specialised for the format the camera's
//!    main texture really has;
//! 3. only when (1) worked is the camera asked for the gamma space.
//!
//! If a bevy_egui upgrade changes that shader line, (1) fails, a warning says so once, and the
//! client keeps the linear blending it had rather than dying on a format mismatch. When bevy_egui
//! learns the compositing space itself, delete this file and put the component on the camera.
//!
//! Native only for now: the main texture needs a second view format, which WebGL2 may refuse, and
//! that has not been tried in a browser.

use bevy::camera::CompositingSpace;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_resource::{PipelineCache, SpecializedRenderPipelines};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::shader::Shader;
use bevy_egui::render::systems::{EguiPipelines, queue_pipelines_system};
use bevy_egui::render::{EGUI_SHADER_HANDLE, EguiPipeline, EguiPipelineKey, EguiViewTarget};

/// What bevy_egui's fragment shader ends with, and what it ends with here.
const LINEAR_OUT: &str = "return vec4<f32>(linear_from_gamma_rgb(color_gamma.rgb), color_gamma.a);";
const GAMMA_OUT: &str = "return color_gamma;";

/// Add AFTER `bevy_egui::EguiPlugin`: it rewrites the shader that plugin registered.
pub struct GammaCompositingPlugin;

impl Plugin for GammaCompositingPlugin {
    fn build(&self, app: &mut App) {
        if !patch_egui_shader(app) {
            warn!(
                "gamma compositing is off: bevy_egui's shader no longer ends the way gamma.rs expects"
            );
            return;
        }
        app.add_systems(Update, request_gamma_space);
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(
                Render,
                retarget_egui_pipelines.in_set(RenderSystems::Queue).after(queue_pipelines_system),
            );
        }
    }
}

fn patch_egui_shader(app: &mut App) -> bool {
    let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
    let id = EGUI_SHADER_HANDLE.id();
    let Some(shader) = shaders.get(id) else { return false };
    let source = shader.source.as_str();
    if source.matches(LINEAR_OUT).count() != 1 {
        return false;
    }
    let patched = Shader::from_wesl(source.replace(LINEAR_OUT, GAMMA_OUT), shader.path.clone());
    shaders.insert(id, patched).is_ok()
}

fn request_gamma_space(
    mut commands: Commands,
    cams: Query<(Entity, Option<&CompositingSpace>), With<Camera2d>>,
) {
    for (e, space) in &cams {
        if space != Some(&CompositingSpace::Srgb) {
            commands.entity(e).insert(CompositingSpace::Srgb);
        }
    }
}

/// bevy_egui's `queue_pipelines_system` again, with the one thing it hard-codes taken from the
/// camera instead: the format of the texture egui is about to draw into.
fn retarget_egui_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut specialized: ResMut<SpecializedRenderPipelines<EguiPipeline>>,
    egui_pipeline: Res<EguiPipeline>,
    egui_views: Query<&EguiViewTarget, With<ExtractedView>>,
    cameras: Query<(&MainEntity, &ExtractedView), With<ExtractedCamera>>,
) {
    let pipelines: HashMap<_, _> = egui_views
        .iter()
        .filter_map(|target| {
            let (main_entity, view) = cameras.get(target.0).ok()?;
            let key = EguiPipelineKey { target_format: view.target_format };
            Some((*main_entity, specialized.specialize(&pipeline_cache, &egui_pipeline, key)))
        })
        .collect();
    commands.insert_resource(EguiPipelines(pipelines));
}
