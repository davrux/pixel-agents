//! Pets (RENDER-36..38): the body from `<kind>_<variant>` by the server's frame counter, the rest
//! lift, the spawn/despawn fade, the scuffle cloud between a verified pair (both animals hidden
//! inside it), and the 🏆 / 💫 badge of the WIN/LOSE beat.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::sprite::Anchor;
use pa_proto::{Pawn, PawnPos, Pet};

use crate::art::ArtStore;
use crate::clock::FrameClock;
use crate::draw::{AuxOf, Marker, PaceRequest, Textures, at};
use crate::shared::constants::*;
use crate::shared::effects::SCUFFLE_SHEET;
use crate::shared::pose_cadence::{PoseKind, pose_frame_ms};
use crate::shared::pose_frames::pose_frame;
use crate::shared::warp::{pet_kind_name, pet_pose};

pub struct PetsPlugin;

impl Plugin for PetsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Clouds>()
            .add_systems(PostUpdate, (attach, draw_pets).chain());
    }
}

#[derive(Component)]
pub struct PetView {
    badge: Entity,
}

/// One cloud per pair, keyed `(low id, high id)`.
#[derive(Resource, Default)]
struct Clouds(HashMap<(i32, i32), Entity>);

fn attach(new: Query<Entity, (With<Pet>, Without<PetView>)>, mut commands: Commands) {
    for e in &new {
        let badge = commands
            .spawn((
                AuxOf(e),
                Sprite::default(),
                Anchor::BOTTOM_CENTER,
                Transform::default(),
                Visibility::Hidden,
            ))
            .id();
        commands.entity(e).insert((
            PetView { badge },
            Sprite::default(),
            Anchor::BOTTOM_CENTER,
            Transform::default(),
            Visibility::Hidden,
        ));
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_pets(
    clock: Res<FrameClock>,
    art: Res<ArtStore>,
    textures: Res<Textures>,
    mut clouds: ResMut<Clouds>,
    mut pace: ResMut<PaceRequest>,
    mut pets: Query<
        (
            &Pawn,
            &PawnPos,
            &Pet,
            &PetView,
            &mut Sprite,
            &mut Transform,
            &mut Visibility,
        ),
        Without<AuxOf>,
    >,
    mut badges: Query<(&mut Sprite, &mut Transform, &mut Visibility), (With<AuxOf>, Without<CloudMark>)>,
    mut cloud_q: Query<(&mut Sprite, &mut Transform), (With<CloudMark>, Without<AuxOf>, Without<PetView>)>,
    mut commands: Commands,
) {
    // The scuffle pairs: both in `scuffle`, each naming the other (a half-arrived pair draws none).
    let scuffling: HashMap<i32, (i32, Vec2)> = pets
        .iter()
        .filter(|(p, ..)| p.state == "scuffle")
        .map(|(p, pos, pet, ..)| (p.id, (pet.scuffle_partner_id, pos.0)))
        .collect();
    let mut pairs: HashMap<(i32, i32), (Vec2, Vec2)> = HashMap::new();
    for (&id, &(partner, pos)) in &scuffling {
        if partner == 0 {
            continue;
        }
        if let Some(&(back, ppos)) = scuffling.get(&partner)
            && back == id
        {
            let key = (id.min(partner), id.max(partner));
            let (a, b) = if id < partner { (pos, ppos) } else { (ppos, pos) };
            pairs.insert(key, (a, b));
        }
    }
    let cloud_sheet = art.sheet(&format!("fx:{}", SCUFFLE_SHEET.id));
    let mut hidden = std::collections::HashSet::new();
    if let Some(sheet) = cloud_sheet {
        let ms = pose_frame_ms("scuffle", PoseKind::Pet).max(1.0);
        let frame = ((clock.now_ms / ms).floor() as u32) % SCUFFLE_SHEET.frames;
        if !pairs.is_empty() {
            pace.every(ms, clock.now_ms);
        }
        for (key, (a, b)) in &pairs {
            hidden.insert(key.0);
            hidden.insert(key.1);
            let sprite = Sprite {
                image: sheet.image.clone(),
                rect: Some(sheet.row_cell(0, frame)),
                ..default()
            };
            let tr = Transform::from_translation(at(
                (a.x + b.x) / 2.0,
                (a.y + b.y) / 2.0 + TILE / 2.0,
                a.y.max(b.y) + TILE / 2.0 + PET_Z_SORT_OFFSET + 0.1,
            ));
            match clouds.0.get(key).and_then(|e| cloud_q.get_mut(*e).ok()) {
                Some((mut s, mut t)) => {
                    *s = sprite;
                    *t = tr;
                }
                None => {
                    let e = commands.spawn((CloudMark, sprite, Anchor::BOTTOM_CENTER, tr)).id();
                    clouds.0.insert(*key, e);
                }
            }
        }
    }
    clouds.0.retain(|key, e| {
        let live = cloud_sheet.is_some() && pairs.contains_key(key);
        if !live {
            commands.entity(*e).despawn();
        }
        live
    });

    for (pawn, pos, pet, view, mut sprite, mut t, mut vis) in &mut pets {
        let Ok((mut bs, mut bt, mut bv)) = badges.get_mut(view.badge) else {
            continue;
        };
        if hidden.contains(&pawn.id) {
            vis.set_if_neq(Visibility::Hidden);
            bv.set_if_neq(Visibility::Hidden);
            continue;
        }
        let kind = pet_kind_name(pet.kind);
        let Some(sheet) = art.sheet(&format!("{kind}_{}", pet.variant)) else {
            // Hide the badge too (the TypeScript leaves a stale one; render.md edge case 22).
            vis.set_if_neq(Visibility::Hidden);
            bv.set_if_neq(Visibility::Hidden);
            continue;
        };
        let spec = art.pet_spec(pet.kind, pet.variant);
        let cell = pose_frame(Some(&spec), pet_pose(&pawn.state), pet.frame as i64, sheet.cols);
        let c = sheet.cell(pawn.dir, cell.col, cell.synth_sit);
        let lift = pet.rest_lift as f32;
        let alpha = if pet.effect == "spawn" {
            (pet.effect_timer / PET_EFFECT_DURATION_SEC).min(1.0)
        } else if pet.effect == "despawn" || pawn.state == "despawn" {
            (1.0 - pet.effect_timer / PET_EFFECT_DURATION_SEC).max(0.0)
        } else {
            1.0
        };
        sprite.image = sheet.image.clone();
        sprite.rect = Some(c.rect);
        sprite.flip_x = c.mirror;
        sprite.color = Color::srgba(1.0, 1.0, 1.0, alpha);
        t.translation = at(pos.0.x, pos.0.y - lift, pos.0.y + TILE / 2.0 + PET_Z_SORT_OFFSET);
        vis.set_if_neq(Visibility::Inherited);

        let badge = match pawn.state.as_str() {
            "win" => Some(Marker::Trophy),
            "lose" => Some(Marker::Dizzy),
            _ => None,
        };
        match badge {
            Some(m) => {
                let (img, size) = textures.marker(m);
                bs.image = img;
                bs.custom_size = Some(size);
                bt.translation = at(pos.0.x, pos.0.y - lift - PET_BADGE_OFFSET_PX, MARKER_DEPTH);
                bv.set_if_neq(Visibility::Inherited);
            }
            None => {
                bv.set_if_neq(Visibility::Hidden);
            }
        }
    }
}

#[derive(Component)]
struct CloudMark;
