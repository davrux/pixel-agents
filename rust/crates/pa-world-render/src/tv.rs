//! Televisions (RENDER-45, `client/src/render/tvScreens.ts`): the glass rect from the map, the
//! picture from the synced URL fetched with our credentials, letterboxed ("contain") on black,
//! LINEAR filtering, one texture per picture removed when no television shows it, and the frame
//! phase from the synced delays on the wall clock.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::prelude::*;
use bevy::sprite::Anchor;
use bevy::tasks::futures_lite::future::{block_on, poll_once};
use bevy::tasks::{IoTaskPool, Task};
use pa_client_core::server_io::{FetchError, ServerAccess, get};
use pa_proto::{TvScreens, ZoneEntity};

use crate::clock::FrameClock;
use crate::draw::{PaceRequest, Textures, at};
use crate::map::MapState;
use crate::shared::tv::{tv_frame_at, tv_frame_rect, tv_frame_remaining};

pub struct TvPlugin;

impl Plugin for TvPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TvLayer>()
            .add_systems(Update, reconcile.after(crate::map::MapSet));
    }
}

struct Picture {
    image: Handle<Image>,
    cols: u32,
    frames: u32,
}

struct Shown {
    src: String,
    backing: Entity,
    picture: Entity,
    started_ms: f64,
    frame_w: u32,
    frame_h: u32,
    delays: Vec<u32>,
    frame: usize,
}

/// How long a picture that failed for a reason that may pass (the network, a 5xx) is left alone
/// before it is asked for again.
const RETRY_MS: f64 = 30_000.0;

#[derive(Resource, Default)]
struct TvLayer {
    pictures: HashMap<String, Picture>,
    loading: HashMap<String, Task<Result<Vec<u8>, FetchError>>>,
    shown: HashMap<String, Shown>,
    /// Pictures that did not arrive: when to ask again, or `None` for never — the URL answers only
    /// for its current hash, so a 4xx stays one, and bytes that are not a picture stay that (a new
    /// picture comes with a new URL). Without this a failed picture was fetched again every frame.
    /// An entry goes when no television names its URL any more.
    failed: HashMap<String, Option<f64>>,
}

impl TvLayer {
    /// Notes a failure and says it once per picture, not once per attempt.
    fn fail(&mut self, src: String, retry_at: Option<f64>, why: &dyn std::fmt::Display) {
        if self.failed.insert(src, retry_at).is_none() {
            match retry_at {
                Some(_) => warn!("[tv] could not load a picture: {why} (asking again every {} s)", RETRY_MS / 1000.0),
                None => warn!("[tv] could not load a picture: {why} (not asked for again)"),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn reconcile(
    access: Option<Res<ServerAccess>>,
    clock: Res<FrameClock>,
    map: Res<MapState>,
    zone: Query<&TvScreens, With<ZoneEntity>>,
    textures: Res<Textures>,
    mut layer: ResMut<TvLayer>,
    mut images: ResMut<Assets<Image>>,
    mut sprites: Query<&mut Sprite>,
    mut pace: ResMut<PaceRequest>,
    mut commands: Commands,
) {
    let showing: HashMap<String, pa_proto::TvScreen> = zone.iter().flat_map(|t| t.0.clone()).collect();
    let layer = &mut *layer;
    // Finished loads (discarded when no television wants that picture any more).
    let mut done = Vec::new();
    layer.loading.retain(|src, task| match block_on(poll_once(task)) {
        Some(r) => {
            done.push((src.clone(), r));
            false
        }
        None => true,
    });
    for (src, r) in done {
        let Some(show) = showing.values().find(|s| s.src == src) else {
            continue;
        };
        let bytes = match r {
            Ok(b) => b,
            Err(e) => {
                let gone = matches!(e, FetchError::Status(400..=499));
                layer.fail(src, (!gone).then_some(clock.now_ms + RETRY_MS), &e);
                continue;
            }
        };
        match Image::from_buffer(
            &bytes,
            ImageType::Extension("png"),
            CompressedImageFormats::NONE,
            true,
            ImageSampler::linear(),
            RenderAssetUsages::RENDER_WORLD,
        ) {
            Ok(img) => {
                let (fw, fh) = (show.frame_w.max(1) as u32, show.frame_h.max(1) as u32);
                let cols = (img.width() / fw).max(1);
                let rows = (img.height() / fh).max(1);
                let frames = (show.delays.len() as u32).min(cols * rows).max(1);
                layer.failed.remove(&src);
                layer.pictures.insert(
                    src,
                    Picture {
                        image: images.add(img),
                        cols,
                        frames,
                    },
                );
            }
            Err(e) => layer.fail(src, None, &e),
        }
    }
    // What each television wants.
    for target in &map.tv_targets {
        let Some(show) = showing.get(&target.key) else { continue };
        if let Some(s) = layer.shown.get(&target.key)
            && s.src != show.src
        {
            commands.entity(s.backing).despawn();
            commands.entity(s.picture).despawn();
            layer.shown.remove(&target.key);
        }
        let Some(pic) = layer.pictures.get(&show.src) else {
            let due = match layer.failed.get(&show.src) {
                None => true,
                Some(None) => false,
                Some(Some(at)) => {
                    // Wake the frame loop for the retry: an idle scene would otherwise never ask.
                    pace.after((at - clock.now_ms).max(0.0));
                    clock.now_ms >= *at
                }
            };
            if due
                && !layer.loading.contains_key(&show.src)
                && let Some(access) = access.as_ref()
            {
                let (a, u) = ((**access).clone(), show.src.clone());
                layer.loading.insert(
                    show.src.clone(),
                    IoTaskPool::get().spawn(async move { get(&a, &u).await }),
                );
            }
            continue;
        };
        let (fw, fh) = (show.frame_w.max(1) as u32, show.frame_h.max(1) as u32);
        let s = (target.w as f32 / fw as f32).min(target.h as f32 / fh as f32);
        let backing = (
            Sprite {
                image: textures.white.clone(),
                custom_size: Some(Vec2::new(target.w as f32, target.h as f32)),
                color: Color::srgb_u8(5, 5, 5),
                ..default()
            },
            Anchor::TOP_LEFT,
            Transform::from_translation(at(target.x as f32, target.y as f32, target.depth as f32 + 0.004)),
        );
        let picture = (
            Sprite {
                image: pic.image.clone(),
                rect: Some(Rect::new(0.0, 0.0, fw as f32, fh as f32)),
                custom_size: Some(Vec2::new(fw as f32 * s, fh as f32 * s)),
                ..default()
            },
            Anchor::CENTER,
            Transform::from_translation(at(
                (target.x + target.w / 2.0) as f32,
                (target.y + target.h / 2.0) as f32,
                target.depth as f32 + 0.005,
            )),
        );
        match layer.shown.get(&target.key) {
            Some(sh) => {
                commands.entity(sh.backing).insert(backing);
                if let Ok(mut sp) = sprites.get_mut(sh.picture) {
                    sp.custom_size = picture.0.custom_size;
                }
                commands.entity(sh.picture).insert((picture.1, picture.2));
            }
            None => {
                let delays: Vec<u32> = show
                    .delays
                    .iter()
                    .take(pic.frames as usize)
                    .map(|d| *d as u32)
                    .collect();
                let b = commands.spawn(backing).id();
                let p = commands.spawn(picture).id();
                layer.shown.insert(
                    target.key.clone(),
                    Shown {
                        src: show.src.clone(),
                        backing: b,
                        picture: p,
                        started_ms: clock.now_ms,
                        frame_w: fw,
                        frame_h: fh,
                        delays,
                        frame: 0,
                    },
                );
            }
        }
    }
    // Televisions that no longer show a loaded picture.
    let live: Vec<String> = layer
        .shown
        .iter()
        .filter(|(k, s)| map.tv_targets.iter().any(|t| &t.key == *k) && showing.get(*k).is_some_and(|w| w.src == s.src))
        .map(|(k, _)| k.clone())
        .collect();
    layer.shown.retain(|k, s| {
        let keep = live.contains(k);
        if !keep {
            commands.entity(s.backing).despawn();
            commands.entity(s.picture).despawn();
        }
        keep
    });
    // Pictures nobody wants any more.
    let wanted: Vec<&str> = showing.values().map(|s| s.src.as_str()).collect();
    layer.pictures.retain(|src, p| {
        let keep = wanted.contains(&src.as_str());
        if !keep {
            images.remove(&p.image);
        }
        keep
    });
    layer.failed.retain(|src, _| wanted.contains(&src.as_str()));
    // The frame phase.
    for sh in layer.shown.values_mut() {
        let elapsed = clock.now_ms - sh.started_ms;
        let f = tv_frame_at(&sh.delays, elapsed);
        if let Some(rem) = tv_frame_remaining(&sh.delays, elapsed) {
            pace.after(rem);
        }
        if f == sh.frame {
            continue;
        }
        sh.frame = f;
        let cols = layer.pictures.get(&sh.src).map(|p| p.cols).unwrap_or(1);
        let (x, y) = tv_frame_rect(f as u32, sh.frame_w, sh.frame_h, cols);
        if let Ok(mut sp) = sprites.get_mut(sh.picture) {
            sp.rect = Some(Rect::new(
                x as f32,
                y as f32,
                (x + sh.frame_w) as f32,
                (y + sh.frame_h) as f32,
            ));
        }
    }
}
