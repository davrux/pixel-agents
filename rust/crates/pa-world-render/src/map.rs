//! The static world (RENDER-16..26): ground, decals and walls from the draw list `pa_world::draw`
//! builds (the same depths as Phaser), placed images turned about Tiled's bottom-left pivot, text
//! labels, and the furniture — rebuilt from the MAP with the synced on-state laid over it
//! (RENDER-24), turned by any angle inside the box it occupies (RENDER-22), its animation frame
//! chosen client-side from the wall clock (RENDER-23).
//!
//! Culling (RENDER-26): Bevy frustum-culls every sprite by its bounds before batching, which is
//! the per-object submission the Phaser client had to cull by hand; nothing extra is needed.

use std::collections::HashSet;

use bevy::prelude::*;
use bevy::sprite::Anchor;
use bevy::text::{FontSize, FontSmoothing, FontSource};
use pa_client_core::net::ZoneData;
use pa_proto::{FurnitureOn, ZoneEntity};
use pa_world::catalog::Catalog;
use pa_world::draw::{IMAGE_DEPTH, Quad, static_quads};
use pa_world::layout::{Layout, PlacedFurniture, PlacedImage, PlacedText};

use crate::clock::FrameClock;
use crate::draw::{PaceRequest, PixelFont, at, rot};
use crate::shared::furniture::{Instance, TvTarget, instances, tv_targets, with_on_state};

/// Marks everything the current map spawned, so a new map can clear it.
#[derive(Component)]
pub struct MapPiece;

/// A furniture picture; rebuilt whenever the map or the on-state changes.
#[derive(Component)]
pub struct FurniturePiece;

/// An animated furniture piece: its frames (rect, ms), cycled client-side (presentation timing).
#[derive(Component)]
pub struct Animated {
    frames: Vec<([u32; 4], u32)>,
    total_ms: u32,
    shown: usize,
}

/// The furniture as the scene clicks it: the map's placements with the ON variant applied, their
/// draw instances and the televisions' glass. Read by input and the TV layer.
#[derive(Resource, Default)]
pub struct MapState {
    pub placements: Vec<PlacedFurniture>,
    pub instances: Vec<Instance>,
    pub tv_targets: Vec<TvTarget>,
    /// Bumped on every furniture rebuild.
    pub generation: u32,
    built_zone: u32,
    on: Vec<String>,
}

/// The map systems, for ordering (the TV layer reads what they built).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MapSet;

pub struct MapPlugin;

impl Plugin for MapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MapState>().add_systems(
            Update,
            (rebuild_map, rebuild_furniture, animate_furniture)
                .chain()
                .in_set(MapSet),
        );
    }
}

fn rect(r: [u32; 4]) -> Option<Rect> {
    (r[2] > 0).then(|| Rect::new(r[0] as f32, r[1] as f32, (r[0] + r[2]) as f32, (r[1] + r[3]) as f32))
}

fn image(assets: &AssetServer, path: &str) -> Handle<Image> {
    // GPU only: nothing reads these pixels back, and the decoded RGBA (a wall sheet is 7.8 MB) would
    // otherwise stay in `Assets<Image>` for the life of the zone.
    assets
        .load_builder()
        .with_settings(|s: &mut bevy::image::ImageLoaderSettings| {
            s.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
        })
        .load(pa_client_core::asset(&format!("tiled/{path}")))
}

fn rebuild_map(
    data: Res<ZoneData>,
    mut built: Local<u32>,
    old: Query<Entity, With<MapPiece>>,
    assets: Res<AssetServer>,
    font: Res<PixelFont>,
    mut commands: Commands,
) {
    if data.generation == *built {
        return;
    }
    let (Some(layout), Some(cat)) = (&data.layout, &data.catalog) else {
        return;
    };
    *built = data.generation;
    for e in &old {
        commands.entity(e).despawn();
    }
    // Furniture and pictures are drawn below with what the draw list does not know (on-state,
    // free angles); everything else comes from it.
    let quads: Vec<Quad> = static_quads(layout, cat)
        .into_iter()
        .filter(|q| q.uid.is_none() && !(q.src == [0; 4] && q.depth == IMAGE_DEPTH as f32))
        .collect();
    info!("map: {} pictures", quads.len());
    for q in &quads {
        spawn_quad(&mut commands, &assets, q);
    }
    for pi in layout.images() {
        spawn_image(&mut commands, &assets, pi);
    }
    for pt in layout.texts() {
        spawn_text(&mut commands, &font, pt);
    }
}

fn spawn_quad(commands: &mut Commands, assets: &AssetServer, q: &Quad) {
    let sprite = Sprite {
        image: image(assets, &q.image),
        rect: rect(q.src),
        custom_size: Some(Vec2::new(q.w, q.h)),
        flip_x: q.flip_x,
        flip_y: q.flip_y,
        color: Color::srgba(1.0, 1.0, 1.0, q.alpha),
        ..default()
    };
    let center = at(q.x + q.w / 2.0, q.y + q.h / 2.0, q.depth);
    commands.spawn((
        MapPiece,
        sprite,
        Anchor::CENTER,
        Transform::from_translation(center).with_rotation(rot(q.angle.to_radians())),
    ));
}

/// A placed image (RENDER-19): stretched to its box, turned clockwise about the bottom-left
/// corner (Tiled's pivot), depth −99999.
fn spawn_image(commands: &mut Commands, assets: &AssetServer, pi: &PlacedImage) {
    let Some(src) = pi.src.as_deref().filter(|s| !s.is_empty()) else {
        return;
    };
    let (w, h) = (pi.width as f32, pi.height as f32);
    let a = (pi.angle.unwrap_or(0.0) as f32).to_radians();
    // The centre, swung about the pivot (x, y + h) by the angle (y down, clockwise).
    let (dx, dy) = (w / 2.0, -h / 2.0);
    let cx = pi.x as f32 + dx * a.cos() - dy * a.sin();
    let cy = pi.y as f32 + h + dx * a.sin() + dy * a.cos();
    commands.spawn((
        MapPiece,
        Sprite {
            image: image(assets, src),
            custom_size: Some(Vec2::new(w, h)),
            flip_x: pi.flipped_horizontally.unwrap_or(false),
            flip_y: pi.flipped_vertically.unwrap_or(false),
            color: Color::srgba(1.0, 1.0, 1.0, pi.opacity.unwrap_or(1.0) as f32),
            ..default()
        },
        Anchor::CENTER,
        Transform::from_translation(at(cx, cy, IMAGE_DEPTH as f32)).with_rotation(rot(a)),
    ));
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`; anything else black (the TypeScript default).
fn css_colour(s: Option<&str>) -> Color {
    let hex = s.unwrap_or("#000000").trim().trim_start_matches('#');
    let p = |i: usize, n: usize| u8::from_str_radix(hex.get(i..i + n)?, 16).ok();
    match hex.len() {
        3 => (|| Some(Color::srgb_u8(p(0, 1)? * 17, p(1, 1)? * 17, p(2, 1)? * 17)))(),
        6 => (|| Some(Color::srgb_u8(p(0, 2)?, p(2, 2)?, p(4, 2)?)))(),
        8 => (|| Some(Color::srgba_u8(p(0, 2)?, p(2, 2)?, p(4, 2)?, p(6, 2)?)))(),
        _ => None,
    }
    .unwrap_or(Color::BLACK)
}

/// A text label (RENDER-21): bottom-centre anchored, size/colour/angle from the layout, a 1 px
/// black stroke, depth = y. Always in FS Pixel Sans (a family named in the map that is not
/// bundled cannot be honoured on every target).
fn spawn_text(commands: &mut Commands, font: &PixelFont, pt: &PlacedText) {
    let size = pt.font_size.unwrap_or(8.0) as f32;
    let colour = css_colour(pt.color.as_deref());
    let rotation = rot((pt.angle.unwrap_or(0.0) as f32).to_radians());
    let tf = TextFont {
        font: FontSource::Handle(font.0.clone()),
        font_size: FontSize::Px(size),
        font_smoothing: FontSmoothing::None,
        ..default()
    };
    let base = at(pt.x as f32, pt.y as f32, pt.y as f32);
    // The stroke: four black copies a half pixel out, just behind the fill.
    if colour != Color::BLACK {
        for (ox, oy) in [(0.5, 0.0), (-0.5, 0.0), (0.0, 0.5), (0.0, -0.5)] {
            commands.spawn((
                MapPiece,
                Text2d::new(pt.text.clone()),
                tf.clone(),
                TextColor(Color::BLACK),
                Anchor::BOTTOM_CENTER,
                Transform::from_translation(base + rotation * Vec3::new(ox, oy, -0.001)).with_rotation(rotation),
            ));
        }
    }
    commands.spawn((
        MapPiece,
        Text2d::new(pt.text.clone()),
        tf,
        TextColor(colour),
        Anchor::BOTTOM_CENTER,
        Transform::from_translation(base).with_rotation(rotation),
    ));
}

/// `rebuildFurniture` + `syncFurniture`: whenever the map or `furnitureOn` changes.
#[allow(clippy::too_many_arguments)]
fn rebuild_furniture(
    data: Res<ZoneData>,
    zone: Query<&FurnitureOn, With<ZoneEntity>>,
    mut state: ResMut<MapState>,
    old: Query<Entity, With<FurniturePiece>>,
    assets: Res<AssetServer>,
    mut commands: Commands,
) {
    let (Some(layout), Some(cat)) = (&data.layout, &data.catalog) else {
        return;
    };
    if cat.entries.is_empty() {
        return; // retried next frame (an empty catalog would draw nothing forever)
    }
    let on: Vec<String> = zone.iter().flat_map(|f| f.0.iter().cloned()).collect();
    if state.built_zone == data.generation && state.on == on && state.generation > 0 {
        return;
    }
    state.built_zone = data.generation;
    state.on = on;
    for e in &old {
        commands.entity(e).despawn();
    }
    build_furniture(&mut state, layout, cat);
    for inst in &state.instances {
        spawn_furniture(&mut commands, &assets, cat, inst);
    }
}

fn build_furniture(state: &mut MapState, layout: &Layout, cat: &Catalog) {
    let on: HashSet<String> = state.on.iter().cloned().collect();
    state.placements = with_on_state(cat, &layout.furniture, &on);
    state.instances = instances(cat, &state.placements);
    state.tv_targets = tv_targets(cat, &state.placements, &state.instances);
    state.generation = state.generation.wrapping_add(1);
}

fn spawn_furniture(commands: &mut Commands, assets: &AssetServer, cat: &Catalog, f: &Instance) {
    let Some(e) = cat.entry(&f.sprite_id) else { return };
    let (dw, dh) = if f.angle == 0.0 {
        (f.width, f.height)
    } else {
        (f.art_w, f.art_h)
    };
    let sprite = Sprite {
        image: image(assets, &e.image),
        rect: rect(e.rect),
        custom_size: Some(Vec2::new(dw as f32, dh as f32)),
        flip_x: f.mirrored,
        flip_y: f.flipped_vertically,
        color: Color::srgba(1.0, 1.0, 1.0, f.opacity as f32),
        ..default()
    };
    let centre = at((f.x + f.width / 2.0) as f32, (f.y + f.height / 2.0) as f32, f.z as f32);
    let mut cmd = commands.spawn((
        FurniturePiece,
        sprite,
        Anchor::CENTER,
        Transform::from_translation(centre).with_rotation(rot((f.angle as f32).to_radians())),
    ));
    if let Some((group, _, _)) = &e.anim {
        let frames: Vec<([u32; 4], u32)> = cat
            .anim_frames(group)
            .into_iter()
            .filter_map(|(id, d)| cat.entry(&id).map(|en| (en.rect, if d == 0 { 200 } else { d })))
            .collect();
        if frames.len() > 1 {
            let total_ms = frames.iter().map(|f| f.1).sum();
            cmd.insert(Animated {
                frames,
                total_ms,
                shown: usize::MAX,
            });
        }
    }
}

/// `animationFrameAt(base, now)`: every piece of a group in phase, by the wall clock.
fn animate_furniture(
    clock: Res<FrameClock>,
    mut pace: ResMut<PaceRequest>,
    mut q: Query<(&mut Animated, &mut Sprite)>,
) {
    let now = clock.now_ms as u64;
    for (mut a, mut s) in &mut q {
        let mut t = (now % a.total_ms.max(1) as u64) as u32;
        let mut f = 0;
        while f < a.frames.len() - 1 && t >= a.frames[f].1 {
            t -= a.frames[f].1;
            f += 1;
        }
        pace.after((a.frames[f].1 - t.min(a.frames[f].1)) as f64);
        if f == a.shown {
            continue;
        }
        a.shown = f;
        s.rect = rect(a.frames[f].0);
    }
}
