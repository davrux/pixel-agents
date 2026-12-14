//! Characters (RENDER-27..35, RENDER-40, RENDER-42): the body cut from its sheet by the pose →
//! column rules, the client-side animation clock, the typing sit offset, warp effects, head
//! markers, the two glyph bubbles, and the helmet that replaces the figure while it drives.

use bevy::prelude::*;
use bevy::sprite::Anchor;
use pa_proto::{Character, Pawn, PawnPos};

use crate::art::ArtStore;
use crate::clock::FrameClock;
use crate::draw::{AuxOf, Marker, PaceRequest, Textures, at, rot};
use crate::karts::Drivers;

/// A body hangs from its BOTTOM-centre, so at zoom 1.5 its source rows end on pixel centres where a
/// top-left furniture piece's do not, and the tie the camera's `TIE_BREAK_PX` settles for furniture
/// goes the other way for it (a figure whose feet sit on an odd world pixel was drawn a screen row
/// high). Twice that nudge, downwards, settles it Phaser's way; it moves no edge.
const BODY_TIE_PX: f32 = 2.0 / 64.0;
use crate::shared::constants::*;
use crate::shared::effects::warp_style_str;
use crate::shared::helmet::{HelmetStyle, helmet_style};
use crate::shared::pose_cadence::{PoseKind, pose_frame_ms};
use crate::shared::pose_frames::{pose_frame, pose_playback_length};
use crate::shared::warp::{
    OverlayKind, WarpState, overlay_kind, sip_offset, warp_band_scroll_x, warp_band_scroll_y, warp_body_alpha,
    warp_body_transform, warp_overlay_alpha, warp_progress,
};

pub struct CharactersPlugin;

impl Plugin for CharactersPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            (attach, draw_characters).chain().after(crate::karts::KartsSet),
        );
    }
}

/// The client-side state of one character (the Phaser client's `RenderChar` extras).
#[derive(Component)]
pub struct CharView {
    anim_pose: String,
    /// The animation frame counter (presentation timing).
    pub frame: u32,
    /// Wall-clock ms at which the current pose began.
    pose_start_ms: f64,
    warp_effect: String,
    /// The warp timer, re-seeded from the wire only when the effect starts or changes.
    pub warp_timer: f64,
    overlay: Entity,
    bubble: Entity,
    markers: [Entity; 3],
}

fn aux(commands: &mut Commands, owner: Entity) -> Entity {
    commands
        .spawn((
            AuxOf(owner),
            Sprite::default(),
            Anchor::BOTTOM_CENTER,
            Transform::default(),
            Visibility::Hidden,
        ))
        .id()
}

fn attach(new: Query<Entity, (With<Character>, Without<CharView>)>, mut commands: Commands) {
    for e in &new {
        let view = CharView {
            anim_pose: String::new(),
            frame: 0,
            pose_start_ms: 0.0,
            warp_effect: String::new(),
            warp_timer: 0.0,
            overlay: aux(&mut commands, e),
            bubble: aux(&mut commands, e),
            markers: [aux(&mut commands, e), aux(&mut commands, e), aux(&mut commands, e)],
        };
        commands.entity(e).insert((
            view,
            Sprite::default(),
            Anchor::BOTTOM_CENTER,
            Transform::default(),
            Visibility::Hidden,
        ));
    }
}

type Body<'a> = (
    &'a Pawn,
    &'a PawnPos,
    &'a Character,
    &'a mut CharView,
    &'a mut Sprite,
    &'a mut Anchor,
    &'a mut Transform,
    &'a mut Visibility,
);

#[allow(clippy::too_many_arguments)]
fn draw_characters(
    clock: Res<FrameClock>,
    art: Res<ArtStore>,
    drivers: Res<Drivers>,
    mut textures: ResMut<Textures>,
    mut images: ResMut<Assets<Image>>,
    mut pace: ResMut<PaceRequest>,
    mut bodies: Query<Body, Without<AuxOf>>,
    mut parts: Query<(&mut Sprite, &mut Anchor, &mut Transform, &mut Visibility), With<AuxOf>>,
) {
    let dt = clock.dt() as f64;
    for (pawn, pos, ch, mut view, mut sprite, mut anchor, mut t, mut vis) in &mut bodies {
        let hide = |parts: &mut Query<(&mut Sprite, &mut Anchor, &mut Transform, &mut Visibility), With<AuxOf>>,
                    e: Entity| {
            if let Ok((_, _, _, mut v)) = parts.get_mut(e) {
                v.set_if_neq(Visibility::Hidden);
            }
        };
        let Some(sheet) = art.sheet(&ch.skin) else {
            vis.set_if_neq(Visibility::Hidden);
            for e in [
                view.overlay,
                view.bubble,
                view.markers[0],
                view.markers[1],
                view.markers[2],
            ] {
                hide(&mut parts, e);
            }
            continue;
        };
        let spec = art.skin_spec(&ch.skin);
        let pose = ch.pose.as_str();

        // The animation clock: a pose starts on frame 0 and then steps on the global multiples of
        // its cadence, so every figure in a pose flips at the same instants and one wake serves all.
        if view.anim_pose != pose {
            view.anim_pose = pose.to_owned();
            view.pose_start_ms = clock.now_ms;
            view.frame = 0;
        } else {
            let dur = pose_frame_ms(pose, PoseKind::Character);
            if dur > 0.0 {
                let len = pose_playback_length(Some(&spec), pose, sheet.cols).max(1);
                let steps = (clock.now_ms / dur).floor() - (view.pose_start_ms / dur).floor();
                view.frame = (steps.max(0.0) as u64 % len as u64) as u32;
                if len > 1 {
                    pace.every(dur, clock.now_ms);
                }
            }
        }
        // The warp timer: re-seeded when the effect starts or changes, advanced locally otherwise.
        if ch.matrix_effect != view.warp_effect {
            view.warp_effect = ch.matrix_effect.clone();
            view.warp_timer = if ch.matrix_effect.is_empty() {
                0.0
            } else {
                ch.matrix_effect_timer as f64
            };
        } else if !ch.matrix_effect.is_empty() {
            view.warp_timer += dt;
        }

        let (x, y) = (pos.0.x, pos.0.y);
        vis.set_if_neq(Visibility::Inherited);

        // Driving: the figure becomes a helmet in the kart's seat (RENDER-40).
        if let Some(&(kx, ky, h)) = drivers.0.get(&pawn.id) {
            for e in [
                view.overlay,
                view.bubble,
                view.markers[0],
                view.markers[1],
                view.markers[2],
            ] {
                hide(&mut parts, e);
            }
            let style: HelmetStyle = helmet_style(&ch.helmet).or(sheet.helmet).unwrap_or(HelmetStyle {
                shell: 0xc51a1b,
                trim: 0xf1efec,
                pattern: "plain",
            });
            sprite.image = textures.helmet(style, &mut images);
            sprite.rect = None;
            sprite.flip_x = false;
            sprite.custom_size = Some(Vec2::splat(HELMET_SIZE as f32));
            sprite.color = Color::WHITE;
            *anchor = Anchor::CENTER;
            t.translation = at(
                kx - h.cos() * DRIVER_SEAT_OFFSET_PX,
                ky - h.sin() * DRIVER_SEAT_OFFSET_PX,
                ky + TILE / 2.0 + CHARACTER_Z_SORT_OFFSET + 0.5,
            );
            t.rotation = rot(h);
            t.scale = Vec3::ONE;
            continue;
        }

        let cell = pose_frame(Some(&spec), pose, view.frame as i64, sheet.cols);
        let c = sheet.cell(pawn.dir, cell.col, cell.synth_sit);
        let sit = if pawn.state == "type" {
            CHARACTER_SITTING_OFFSET_PX
        } else {
            0.0
        };
        let depth = y + TILE / 2.0 + CHARACTER_Z_SORT_OFFSET;
        let fh = sheet.frame_h as f32;
        let fw = sheet.frame_w as f32;
        let effect = !ch.matrix_effect.is_empty();
        let warp = WarpState {
            style: &ch.warp_style,
            effect: &ch.matrix_effect,
            timer: view.warp_timer,
            id: pawn.id,
        };
        let alpha = if effect { warp_body_alpha(&warp) as f32 } else { 1.0 };

        sprite.image = sheet.image.clone();
        sprite.rect = Some(c.rect);
        sprite.flip_x = c.mirror;
        sprite.custom_size = None;
        *anchor = Anchor::BOTTOM_CENTER;
        match warp_body_transform(&warp).filter(|_| effect) {
            Some(bt) => {
                let v = if bt.darken > 0.0 {
                    (255.0 * (1.0 - bt.darken)).round() as f32 / 255.0
                } else {
                    1.0
                };
                sprite.color = Color::srgba(v, v, v, alpha);
                t.translation = at(x, y + sit - fh * (1.0 - bt.scale_y as f32) / 2.0 + BODY_TIE_PX, depth);
                t.rotation = rot((bt.angle as f32).to_radians());
                t.scale = Vec3::new(bt.scale_x as f32, bt.scale_y as f32, 1.0);
            }
            None => {
                sprite.color = Color::srgba(1.0, 1.0, 1.0, alpha);
                t.translation = at(x, y + sit + BODY_TIE_PX, depth);
                t.rotation = Quat::IDENTITY;
                t.scale = Vec3::ONE;
            }
        }

        // The warp overlay (RENDER-34).
        if effect {
            pace.motion();
            let style = warp_style_str(&ch.warp_style);
            let p = warp_progress(&warp);
            let fx = style
                .sheet
                .and_then(|s| art.sheet(&format!("fx:{}", s.id)).map(|f| (s, f)));
            match (fx, parts.get_mut(view.overlay)) {
                (Some((s, fx)), Ok((mut os, mut oa, mut ot, mut ov))) => {
                    os.image = fx.image.clone();
                    os.flip_x = false;
                    ov.set_if_neq(Visibility::Inherited);
                    ot.rotation = Quat::IDENTITY;
                    ot.scale = Vec3::ONE;
                    match overlay_kind(style.id) {
                        OverlayKind::Tile { band_px } => {
                            let tx = warp_band_scroll_x(pawn.id, fx.frame_w) as f32;
                            let ty = warp_band_scroll_y(p, fh as f64, band_px) as f32;
                            os.rect = Some(Rect::new(tx, ty, tx + fw, ty + fh));
                            os.custom_size = Some(Vec2::new(fw, fh));
                            os.color = Color::srgba(1.0, 1.0, 1.0, warp_overlay_alpha(&warp) as f32);
                            *oa = Anchor::BOTTOM_CENTER;
                            ot.translation = at(x, y + sit, depth + MATRIX_RAIN_DEPTH_OFFSET);
                        }
                        OverlayKind::Frames { centre } => {
                            let col = ((p * s.frames as f64).floor() as u32).min(s.frames - 1);
                            os.rect = Some(fx.row_cell(0, col));
                            os.color = Color::WHITE;
                            if centre {
                                os.custom_size = None;
                                *oa = Anchor::CENTER;
                                ot.translation = at(x, y + sit - fh / 2.0, depth + MATRIX_RAIN_DEPTH_OFFSET);
                            } else {
                                let k = fh / fx.frame_h as f32;
                                os.custom_size = Some(Vec2::new(fx.frame_w as f32 * k, fx.frame_h as f32 * k));
                                *oa = Anchor::BOTTOM_CENTER;
                                ot.translation = at(x, y + sit, depth + MATRIX_RAIN_DEPTH_OFFSET);
                            }
                        }
                    }
                }
                _ => hide(&mut parts, view.overlay),
            }
            // Bubble and markers stay hidden for the whole effect.
            for e in [view.bubble, view.markers[0], view.markers[1], view.markers[2]] {
                hide(&mut parts, e);
            }
            continue;
        }
        hide(&mut parts, view.overlay);

        // Head markers (RENDER-33): ☕, 💧, 💤 afk, in a row above the head.
        let mut list: Vec<(Marker, bool)> = Vec::new();
        if pose == "coffee" {
            list.push((Marker::Coffee, true));
        }
        if pose == "drink" {
            list.push((Marker::Drink, true));
        }
        if ch.afk {
            list.push((Marker::Afk, false));
        }
        let sizes: Vec<_> = list.iter().map(|(m, _)| textures.marker(*m)).collect();
        let row_w = MARKER_GAP_PX * (list.len().max(1) - 1) as f32 + sizes.iter().map(|s| s.1.x).sum::<f32>();
        let above = sit - MARKER_ROW_OFFSET_PX * fh / 32.0;
        let (sip_rot, sip_lift) = sip_offset(clock.now_ms);
        let mut run = 0.0;
        for (i, e) in view.markers.iter().enumerate() {
            let Ok((mut ms, mut ma, mut mt, mut mv)) = parts.get_mut(*e) else {
                continue;
            };
            let Some(((_, sip), (img, size))) = list.get(i).zip(sizes.get(i)) else {
                mv.set_if_neq(Visibility::Hidden);
                continue;
            };
            ms.image = img.clone();
            ms.rect = None;
            ms.custom_size = Some(*size);
            ms.color = Color::WHITE;
            *ma = Anchor::BOTTOM_CENTER;
            let mx = x - row_w / 2.0 + run + size.x / 2.0;
            run += size.x + MARKER_GAP_PX;
            let (lift, r) = if *sip {
                (sip_lift as f32 * MARKER_SIP_SIZE, sip_rot as f32)
            } else {
                (0.0, 0.0)
            };
            mt.translation = at(mx, y + above - lift, MARKER_DEPTH);
            mt.rotation = rot(r);
            mv.set_if_neq(Visibility::Inherited);
            if *sip {
                pace.after(33.0);
            }
        }

        // The glyph bubble (RENDER-32): permission or waiting, fading out its last half second.
        let Ok((mut bs, mut ba, mut bt, mut bv)) = parts.get_mut(view.bubble) else {
            continue;
        };
        if ch.bubble.is_empty() {
            bv.set_if_neq(Visibility::Hidden);
            continue;
        }
        bs.image = if ch.bubble == "permission" {
            textures.bubble_permission.clone()
        } else {
            textures.bubble_waiting.clone()
        };
        let a = if ch.bubble == "waiting" && ch.bubble_timer < BUBBLE_FADE_DURATION_SEC {
            ch.bubble_timer / BUBBLE_FADE_DURATION_SEC
        } else {
            1.0
        };
        bs.color = Color::srgba(1.0, 1.0, 1.0, a);
        bs.rect = None;
        bs.custom_size = None;
        *ba = Anchor::BOTTOM_CENTER;
        let bsit = if pawn.state == "type" {
            BUBBLE_SITTING_OFFSET_PX
        } else {
            0.0
        };
        bt.translation = at(
            x.round(),
            (y + bsit - BUBBLE_VERTICAL_OFFSET_PX * fh / 32.0).round(),
            BUBBLE_DEPTH,
        );
        bv.set_if_neq(Visibility::Inherited);
    }
}
