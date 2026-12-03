//! What every drawing module shares: the depth mapping, the pace requests, generated textures
//! (white, bubbles, head markers, helmets) and the pixel font.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::text::Font;

use crate::shared::helmet::{HelmetStyle, paint, to_rgba};

/// A TypeScript depth (the Phaser `setDepth` number) as a Bevy z inside the camera's range.
/// Monotonic, so the order is the same: the floor band (below −1000) is squeezed into −900..−897,
/// everything that sorts by y keeps its order at a tenth of the value, and the overlay band
/// (bubbles at 1 000 000, markers at 1 000 001) sits at 950+.
pub fn depth_to_z(depth: f32) -> f32 {
    if depth < -1000.0 {
        -900.0 + (depth + 100000.0) * 0.001
    } else if depth >= 999_000.0 {
        950.0 + (depth - 1_000_000.0).clamp(-10.0, 10.0)
    } else {
        depth * 0.1
    }
}

/// A Phaser rotation (radians, clockwise on a y-down screen) as a Bevy rotation.
pub fn rot(rad: f32) -> Quat {
    Quat::from_rotation_z(-rad)
}

/// An engine point (y down) at a depth, as a Bevy translation.
pub fn at(x: f32, y: f32, depth: f32) -> Vec3 {
    Vec3::new(x, -y, depth_to_z(depth))
}

/// What the drawing systems need from the loop this frame (read by `pace`): whether something
/// moves continuously, and the soonest a frame boundary changes the picture.
#[derive(Resource, Default, Debug)]
pub struct PaceRequest {
    pub motion: bool,
    pub next_ms: Option<f64>,
}

impl PaceRequest {
    /// Something moves every frame (interpolation converging, an effect running).
    pub fn motion(&mut self) {
        self.motion = true;
    }

    /// The picture changes again in `ms`.
    pub fn after(&mut self, ms: f64) {
        let ms = ms.max(1.0);
        self.next_ms = Some(self.next_ms.map_or(ms, |n| n.min(ms)));
    }

    /// The next boundary of a clock that ticks every `period` ms, given the current phase.
    pub fn every(&mut self, period: f64, now_ms: f64) {
        if period > 0.0 {
            self.after(period - now_ms.rem_euclid(period));
        }
    }
}

/// The FS Pixel Sans font, bundled (the same file the egui kit uses).
#[derive(Resource)]
pub struct PixelFont(pub Handle<Font>);

const FS_PIXEL_SANS: &[u8] = include_bytes!("../../pa-client/assets/fonts/FSPixelSansUnicode-Regular.ttf");

/// Head markers and pet badges (`markerSpecs`, `drawPetBadge`). The TypeScript rasterises colour
/// emoji; a native build has no emoji font in every target (the browser among them), so these are
/// pixel icons of the same size and place (render.md §7: "same size, position, halo").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Marker {
    Coffee,
    Drink,
    Afk,
    Trophy,
    Dizzy,
}

/// Generated textures, built once.
#[derive(Resource)]
pub struct Textures {
    pub white: Handle<Image>,
    pub bubble_permission: Handle<Image>,
    pub bubble_waiting: Handle<Image>,
    markers: HashMap<Marker, (Handle<Image>, Vec2)>,
    helmets: HashMap<HelmetStyle, Handle<Image>>,
}

impl Textures {
    /// A marker's texture and its display size in world px.
    pub fn marker(&self, m: Marker) -> (Handle<Image>, Vec2) {
        self.markers[&m].clone()
    }

    /// The painted 14×14 helmet for a style, cached per style (bounded: 60 styles plus one per
    /// derived skin colour pair).
    pub fn helmet(&mut self, style: HelmetStyle, images: &mut Assets<Image>) -> Handle<Image> {
        self.helmets
            .entry(style)
            .or_insert_with(|| {
                let size = crate::shared::constants::HELMET_SIZE;
                images.add(rgba_image(
                    size,
                    size,
                    to_rgba(&paint(style, size)),
                    ImageSampler::nearest(),
                ))
            })
            .clone()
    }
}

pub fn rgba_image(w: u32, h: u32, data: Vec<u8>, sampler: ImageSampler) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = sampler;
    img
}

/// A pixel picture from rows of palette letters (`.` = transparent).
fn picture(rows: &[&str], palette: &[(char, u32)]) -> Image {
    let h = rows.len() as u32;
    let w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0) as u32;
    let mut data = vec![0u8; (w * h * 4) as usize];
    for (y, r) in rows.iter().enumerate() {
        for (x, ch) in r.chars().enumerate() {
            if let Some((_, c)) = palette.iter().find(|(k, _)| *k == ch) {
                let i = (y * w as usize + x) * 4;
                data[i..i + 4].copy_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, *c as u8, 255]);
            }
        }
    }
    rgba_image(w, h, data, ImageSampler::nearest())
}

/// `BUBBLE_*_SPRITE` from the shared JSON (11×13, palette letters).
fn bubble(json: &str) -> Image {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let palette: Vec<(char, u32)> = v
        .get("palette")
        .and_then(|p| p.as_object())
        .map(|p| {
            p.iter()
                .filter_map(|(k, c)| {
                    let hex = c.as_str()?.trim_start_matches('#');
                    Some((k.chars().next()?, u32::from_str_radix(hex, 16).ok()?))
                })
                .collect()
        })
        .unwrap_or_default();
    let rows: Vec<String> = v
        .get("pixels")
        .and_then(|p| p.as_array())
        .map(|rows| {
            rows.iter()
                .map(|r| {
                    r.as_array()
                        .map(|c| {
                            c.iter()
                                .map(|s| s.as_str().and_then(|s| s.chars().next()).unwrap_or('.'))
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    picture(&refs, &palette)
}

const OUTLINE: u32 = 0x141312;

/// Text in a 3×5 pixel alphabet with a dark halo — the `💤 afk` marker.
fn halo_text(glyphs: &[[&str; 5]], colour: u32) -> Image {
    let w = glyphs.len() * 4 - 1 + 2;
    let h = 5 + 2;
    let mut mask = vec![vec![false; w]; h];
    for (i, g) in glyphs.iter().enumerate() {
        for (y, row) in g.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                if c == '#' {
                    mask[y + 1][1 + i * 4 + x] = true;
                }
            }
        }
    }
    let mut rows: Vec<String> = Vec::new();
    for y in 0..h {
        let mut s = String::new();
        for x in 0..w {
            let near = (-1i32..=1).any(|dy| {
                (-1i32..=1).any(|dx| {
                    let (yy, xx) = (y as i32 + dy, x as i32 + dx);
                    yy >= 0 && xx >= 0 && (yy as usize) < h && (xx as usize) < w && mask[yy as usize][xx as usize]
                })
            });
            s.push(if mask[y][x] {
                'c'
            } else if near {
                'k'
            } else {
                '.'
            });
        }
        rows.push(s);
    }
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    picture(&refs, &[('c', colour), ('k', OUTLINE)])
}

pub fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>, mut fonts: ResMut<Assets<Font>>) {
    let white = images.add(rgba_image(1, 1, vec![255; 4], ImageSampler::nearest()));
    let bubble_permission = images.add(bubble(include_str!(
        "../../../../shared/src/office/sprites/bubble-permission.json"
    )));
    let bubble_waiting = images.add(bubble(include_str!(
        "../../../../shared/src/office/sprites/bubble-waiting.json"
    )));
    let mut markers = HashMap::new();
    let mut add = |m: Marker, img: Image| {
        let size = Vec2::new(img.width() as f32, img.height() as f32);
        markers.insert(m, (images.add(img), size));
    };
    add(
        Marker::Coffee,
        picture(
            &[
                "...s..s...",
                "..s..s....",
                "..........",
                "kkkkkkkk..",
                "kbbbbbbk..",
                "kWWWWWWkkk",
                "kWWWWWWk.k",
                "kWWWWWWkkk",
                ".kWWWWk...",
                "..kkkk....",
            ],
            &[('k', OUTLINE), ('b', 0x6b3f1d), ('W', 0xf1efec), ('s', 0xc8c8c8)],
        ),
    );
    add(
        Marker::Drink,
        picture(
            &[
                "...kk...", "...kk...", "..kBBk..", "..kBBk..", ".kBBBBk.", "kBBLBBBk", "kBLBBBBk", "kBBBBBBk",
                ".kBBBBk.", "..kkkk..",
            ],
            &[('k', OUTLINE), ('B', 0x4998c0), ('L', 0xbfe6ff)],
        ),
    );
    add(
        Marker::Trophy,
        picture(
            &[
                "kkkkkkkkk",
                "kYYYYYYYk",
                "YkYYYYYkY",
                "YkYYYYYkY",
                ".kYYYYYk.",
                "..kYYYk..",
                "...kYk...",
                "..kYYYk..",
                ".kkkkkkk.",
            ],
            &[('k', OUTLINE), ('Y', 0xe7b400)],
        ),
    );
    add(
        Marker::Dizzy,
        picture(
            &[
                "....k....",
                "...kYk...",
                "kkkYYYkkk",
                "kYYYYYYYk",
                ".kYYYYYk.",
                "..kYYYk..",
                ".kYYkYYk.",
                ".kYk.kYk.",
                ".kk...kk.",
            ],
            &[('k', OUTLINE), ('Y', 0xffd34d)],
        ),
    );
    const Z: [&str; 5] = ["###", "..#", ".#.", "#..", "###"];
    const SP: [&str; 5] = ["...", "...", "...", "...", "..."];
    const A: [&str; 5] = [".#.", "#.#", "###", "#.#", "#.#"];
    const F: [&str; 5] = [".##", "#..", "##.", "#..", "#.."];
    const K: [&str; 5] = ["#.#", "#.#", "##.", "#.#", "#.#"];
    add(Marker::Afk, halo_text(&[Z, Z, SP, A, F, K], 0xffd98a));
    commands.insert_resource(Textures {
        white,
        bubble_permission,
        bubble_waiting,
        markers,
        helmets: HashMap::new(),
    });
    commands.insert_resource(PixelFont(fonts.add(Font::from_bytes(FS_PIXEL_SANS.to_vec()))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_bands_keep_their_order() {
        let ds = [
            -100000.0,
            -99999.5,
            -99998.0,
            -0.5,
            0.0,
            120.5,
            3000.0,
            1_000_000.0,
            1_000_001.0,
        ];
        for w in ds.windows(2) {
            assert!(depth_to_z(w[0]) < depth_to_z(w[1]), "{w:?}");
        }
        assert!(depth_to_z(1_000_001.0) < 1000.0);
    }
}

/// A helper sprite (overlay, bubble, marker, kart front, badge) belonging to a pawn: despawned the
/// frame its owner is gone, so nothing outlives what it decorates.
#[derive(Component, Clone, Copy, Debug)]
pub struct AuxOf(pub Entity);

pub fn despawn_orphans(aux: Query<(Entity, &AuxOf)>, owners: Query<()>, mut commands: Commands) {
    for (e, of) in &aux {
        if owners.get(of.0).is_err() {
            commands.entity(e).despawn();
        }
    }
}
