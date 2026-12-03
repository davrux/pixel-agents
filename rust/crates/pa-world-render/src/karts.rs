//! Karts (RENDER-39, RENDER-41): the back and front halves of the car turned by the heading, three
//! depth steps with the driver's helmet between them, skid marks while a kart slides, oil slicks,
//! and the "E — get in" prompt (SCENE-40).
//!
//! Shield, held item, rescue and wrong-way are HUD facts (`raceHud.ts`), not drawn in the world;
//! they stay on the replicated `Kart` for the race UI to read.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::sprite::Anchor;
use pa_client_core::net::{Viewer, ZoneData};
use pa_proto::{Character, Kart, Pawn, PawnPos, Slicks, ZoneEntity};

use crate::art::ArtStore;
use crate::clock::FrameClock;
use crate::draw::{AuxOf, PaceRequest, Textures, at, rot};
use crate::shared::constants::*;
use crate::shared::kart::{ease_heading, vehicle_art};

/// The kart systems; characters and the camera run after them (they read [`Drivers`] and the
/// eased heading).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct KartsSet;

pub struct KartsPlugin;

impl Plugin for KartsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Drivers>()
            .init_resource::<Skids>()
            .init_resource::<KartPrompt>()
            .add_systems(
                PostUpdate,
                (attach, draw_karts, fade_skids, draw_slicks, kart_prompt)
                    .chain()
                    .in_set(KartsSet),
            );
    }
}

/// Who is driving, this frame: character engine id → (kart x, kart y, drawn heading).
#[derive(Resource, Default)]
pub struct Drivers(pub HashMap<i32, (f32, f32, f32)>);

/// The free kart the "E — get in" prompt points at, as a world point (`kart.x, kart.y − 16`), or
/// None. Drawn here; exposed for UI that wants to place its own hint.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct KartPrompt(pub Option<Vec2>);

/// Client-side kart state: the heading eased the short way round.
#[derive(Component)]
pub struct KartView {
    /// The drawn heading in radians.
    pub heading: f32,
    front: Entity,
}

#[derive(Resource, Default)]
struct Skids {
    marks: Vec<Entity>,
    next: usize,
    last_at: f64,
}

/// A skid mark of the ring, with when it was laid.
#[derive(Component)]
struct SkidMark(f64);

#[derive(Component)]
struct SlickMark(u32);

#[derive(Component)]
struct PromptLabel;

/// The kart's synced heading in radians (hundredths on the wire).
pub fn synced_heading(k: &Kart) -> f32 {
    k.heading as f32 / 100.0
}

fn attach(new: Query<(Entity, &Kart), Without<KartView>>, mut commands: Commands) {
    for (e, k) in &new {
        let front = commands
            .spawn((
                AuxOf(e),
                Sprite::default(),
                Anchor::CENTER,
                Transform::default(),
                Visibility::Hidden,
            ))
            .id();
        commands.entity(e).insert((
            KartView {
                heading: synced_heading(k),
                front,
            },
            Sprite::default(),
            Anchor::CENTER,
            Transform::default(),
            Visibility::Hidden,
        ));
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_karts(
    clock: Res<FrameClock>,
    art: Res<ArtStore>,
    textures: Res<Textures>,
    mut drivers: ResMut<Drivers>,
    mut skids: ResMut<Skids>,
    mut pace: ResMut<PaceRequest>,
    mut karts: Query<
        (
            &PawnPos,
            &Kart,
            &mut KartView,
            &mut Sprite,
            &mut Transform,
            &mut Visibility,
        ),
        Without<AuxOf>,
    >,
    mut parts: Query<(&mut Sprite, &mut Transform, &mut Visibility), (With<AuxOf>, Without<KartView>)>,
    mut commands: Commands,
) {
    drivers.0.clear();
    let now = clock.now_ms;
    for (pos, k, mut view, mut sprite, mut t, mut vis) in &mut karts {
        let target = synced_heading(k);
        view.heading = ease_heading(view.heading, target, clock.dt());
        if (view.heading - target).abs() > 0.02 {
            pace.motion();
        }
        let (x, y, h) = (pos.0.x, pos.0.y, view.heading);
        if k.driver_id != 0 {
            drivers.0.insert(k.driver_id, (x, y, h));
        }
        let Some(sheet) = art.sheet(&format!("veh:{}", vehicle_art(k.art))) else {
            vis.set_if_neq(Visibility::Hidden);
            if let Ok((_, _, mut fv)) = parts.get_mut(view.front) {
                fv.set_if_neq(Visibility::Hidden);
            }
            continue;
        };
        let base = y + TILE / 2.0 + CHARACTER_Z_SORT_OFFSET;
        sprite.image = sheet.image.clone();
        sprite.rect = Some(sheet.row_cell(0, 0));
        t.translation = at(x, y, base);
        t.rotation = rot(h);
        vis.set_if_neq(Visibility::Inherited);
        if let Ok((mut fs, mut ft, mut fv)) = parts.get_mut(view.front) {
            if sheet.rows > 1 {
                fs.image = sheet.image.clone();
                fs.rect = Some(sheet.row_cell(1, 0));
                ft.translation = at(x, y, base + 1.0);
                ft.rotation = rot(h);
                fv.set_if_neq(Visibility::Inherited);
            } else {
                fv.set_if_neq(Visibility::Hidden);
            }
        }
        // A skid mark, throttled globally (PhaserRenderer.dropSkidMark).
        if k.sliding && now - skids.last_at >= SKID_INTERVAL_MS {
            skids.last_at = now;
            let i = skids.next;
            skids.next = (i + 1) % SKID_RING;
            let tr = Transform::from_translation(at(x, y, FLOOR_DEPTH + 0.5)).with_rotation(rot(h));
            if let Some(&e) = skids.marks.get(i) {
                commands.entity(e).insert((SkidMark(now), tr, Visibility::Inherited));
            } else {
                let e = commands
                    .spawn((
                        SkidMark(now),
                        Sprite {
                            image: textures.white.clone(),
                            custom_size: Some(Vec2::new(9.0, 3.0)),
                            color: Color::srgba_u8(0x0a, 0x09, 0x08, 102),
                            ..default()
                        },
                        tr,
                        Visibility::Inherited,
                    ))
                    .id();
                skids.marks.push(e);
            }
        }
    }
}

/// Fade every skid mark towards nothing and hide the spent ones.
fn fade_skids(
    clock: Res<FrameClock>,
    mut pace: ResMut<PaceRequest>,
    mut marks: Query<(&SkidMark, &mut Sprite, &mut Visibility)>,
) {
    for (m, mut s, mut v) in &mut marks {
        if *v == Visibility::Hidden {
            continue;
        }
        let age = (clock.now_ms - m.0) / SKID_FADE_MS;
        if age >= 1.0 {
            *v = Visibility::Hidden;
        } else {
            pace.after(33.0);
            s.color.set_alpha(SKID_ALPHA * (1.0 - age as f32));
        }
    }
}

/// Oil slicks: one dark blot per synced cell, centred in it.
fn draw_slicks(
    zone: Query<&Slicks, With<ZoneEntity>>,
    data: Res<ZoneData>,
    textures: Res<Textures>,
    marks: Query<(Entity, &SlickMark)>,
    mut commands: Commands,
) {
    let want: Vec<u32> = zone.iter().flat_map(|s| s.0.iter().copied()).collect();
    let cols = data.layout.as_ref().map(|l| l.cols.max(1) as u32).unwrap_or(1);
    let mut have = std::collections::HashSet::new();
    for (e, m) in &marks {
        if want.contains(&m.0) {
            have.insert(m.0);
        } else {
            commands.entity(e).despawn();
        }
    }
    for cell in want {
        if !have.insert(cell) {
            continue;
        }
        let (col, row) = (cell % cols, cell / cols);
        commands.spawn((
            SlickMark(cell),
            Sprite {
                image: textures.white.clone(),
                custom_size: Some(Vec2::new(TILE, TILE * 0.72)),
                color: Color::srgba_u8(0x14, 0x10, 0x0c, 184),
                ..default()
            },
            Transform::from_translation(at(
                col as f32 * TILE + TILE / 2.0,
                row as f32 * TILE + TILE / 2.0,
                FLOOR_DEPTH + 0.4,
            )),
        ));
    }
}

/// `updateKartPrompt`: the nearest free kart (any owner) within five tiles of my figure, when I am
/// not driving. On a distance tie the LAST kart wins, as in the TypeScript.
#[allow(clippy::too_many_arguments)]
fn kart_prompt(
    viewer: Res<Viewer>,
    drivers: Res<Drivers>,
    chars: Query<(&Pawn, &PawnPos), With<Character>>,
    karts: Query<(&PawnPos, &Kart)>,
    cam: Query<&Projection, With<Camera2d>>,
    font: Res<crate::draw::PixelFont>,
    mut prompt: ResMut<KartPrompt>,
    mut label: Query<(Entity, &mut Transform, &mut Visibility), With<PromptLabel>>,
    mut commands: Commands,
) {
    let me = viewer.player_id.filter(|id| !drivers.0.contains_key(id));
    let mine = me.and_then(|id| chars.iter().find(|(p, _)| p.id == id).map(|(_, pos)| pos.0));
    let mut best: Option<(f32, Vec2)> = None;
    if let Some(m) = mine {
        let reach = TILE * KART_BOARD_REACH_TILES;
        for (pos, k) in &karts {
            if k.driver_id != 0 {
                continue;
            }
            let d = pos.0.distance(m);
            if d <= reach && best.is_none_or(|(b, _)| d <= b) {
                best = Some((d, pos.0));
            }
        }
    }
    prompt.0 = best.map(|(_, p)| Vec2::new(p.x, p.y - TILE));
    let zoom = cam
        .iter()
        .find_map(|p| {
            if let Projection::Orthographic(o) = p {
                Some(1.0 / o.scale)
            } else {
                None
            }
        })
        .unwrap_or(1.0);
    match (prompt.0, label.single_mut()) {
        (Some(p), Ok((_, mut t, mut v))) => {
            t.translation = at(p.x, p.y, MARKER_DEPTH);
            t.scale = Vec3::splat(1.0 / zoom);
            v.set_if_neq(Visibility::Inherited);
        }
        (Some(p), Err(_)) => {
            commands.spawn((
                PromptLabel,
                Text2d::new("E \u{2014} get in"),
                TextFont {
                    font: bevy::text::FontSource::Handle(font.0.clone()),
                    font_size: bevy::text::FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::srgb_u8(0xf1, 0xef, 0xec)),
                Anchor::BOTTOM_CENTER,
                Transform::from_translation(at(p.x, p.y, MARKER_DEPTH)).with_scale(Vec3::splat(1.0 / zoom)),
                bevy::sprite::Text2dShadow {
                    offset: Vec2::new(1.0, -1.0),
                    color: Color::srgb_u8(0x0a, 0x09, 0x08),
                },
            ));
        }
        (None, Ok((_, _, mut v))) => {
            v.set_if_neq(Visibility::Hidden);
        }
        (None, Err(_)) => {}
    }
}
