//! Furniture, character bodies and their markers and bubbles, warps, pets, scuffles, karts, skid
//! marks, slicks, the hidden-state rules (RENDER-22..24, RENDER-27..42).
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use common::*;
use pa_motion::anim::WarpPhase;
use pa_render::{Sprite, SpriteKind, TexRef};
use pa_scene::SceneView;
use pa_shared::enums::{CharacterPose, CharacterState, Direction, PetKind, PetState};
use pa_shared::layout::{Catalog, FurnitureInstance, SpriteRef};
use serde_json::json;
use std::collections::HashMap;

// ---- furniture ------------------------------------------------------------------------------

fn instance(id: &str, x: f64, y: f64, w: f64, h: f64) -> FurnitureInstance {
    FurnitureInstance {
        sprite_id: id.into(),
        width: w,
        height: h,
        x,
        y,
        z_y: y + h,
        mirrored: false,
        flipped_vertically: false,
        flipped_diagonally: false,
        angle: None,
        art_width: None,
        art_height: None,
        opacity: None,
        placement: None,
    }
}

/// Three animation frames F0..F2 (100 ms each) and a static piece S, each a distinct cell of one
/// ref image.
fn furniture_rig() -> (Rig, SceneView) {
    let rig = Rig::new();
    let rows: Vec<_> = (0..3)
        .map(|i| {
            json!({"id": format!("F{i}"), "width": 16, "height": 16, "footprintW": 1, "footprintH": 1,
                   "animationGroup": "fx", "frame": i, "durationMs": 100})
        })
        .chain([json!({"id": "S", "width": 32, "height": 16, "footprintW": 2, "footprintH": 1})])
        .collect();
    let mut refs = serde_json::Map::new();
    for i in 0..3 {
        refs.insert(
            format!("F{i}"),
            json!({"img": "png/f.png", "x": i * 16, "y": 0, "w": 16, "h": 16}),
        );
    }
    refs.insert(
        "S".into(),
        json!({"img": "png/f.png", "x": 48, "y": 0, "w": 32, "h": 16}),
    );
    let cat = Catalog::from_message(&json!({"catalog": rows, "spriteRefs": refs})).unwrap();
    let table: HashMap<String, SpriteRef> = ["F0", "F1", "F2", "S"]
        .iter()
        .map(|i| ((*i).to_owned(), cat.sprite_ref(i).unwrap().clone()))
        .collect();
    rig.art.set_sprite_refs(table);
    // F0..F2 are cells 0..2 (tag 1), S is the two cells 3 and 4 as one 32-wide piece.
    rig.art
        .insert_ref_image("png/f.png", sheet(5, 1, 16, 16, 1));
    let mut v = view();
    v.catalog = Some(cat);
    (rig, v)
}

#[test]
fn render_22_furniture_is_one_sprite_per_instance_at_its_box() {
    let (mut rig, mut v) = furniture_rig();
    let mut a = instance("S", 32.0, 48.0, 32.0, 16.0);
    a.mirrored = true;
    a.opacity = Some(0.25);
    v.furniture = vec![a];
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(list.sorted.len(), 1);
    let s = &list.sorted[0];
    assert_eq!(s.kind, SpriteKind::Furniture);
    assert_eq!(s.depth, 64.0);
    assert!(s.flags.flip_x && !s.flags.flip_y);
    assert_eq!(alpha_byte(s), 63, "0.25 of 255, truncated");
    assert_eq!(s.quad[0], [32.0, 48.0]);
    assert_eq!(s.quad[2], [64.0, 64.0]);
    assert_eq!(s.src[2], 32.0);
}

#[test]
fn render_22_a_turned_piece_is_drawn_at_the_art_size_inside_its_box() {
    let (mut rig, mut v) = furniture_rig();
    // A 32x16 piece turned a quarter: it occupies 16x32, the art stays 32x16 and rotates about
    // the middle of the occupied box (24, 48 + 16).
    let mut a = instance("S", 16.0, 48.0, 16.0, 32.0);
    a.angle = Some(90.0);
    a.art_width = Some(32.0);
    a.art_height = Some(16.0);
    v.furniture = vec![a];
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let s = &list.sorted[0];
    // TL of the art box (-16, -8) about (24, 64), a quarter clockwise: (+8, -16) => (32, 48).
    assert!(
        (s.quad[0][0] - 32.0).abs() < 1e-4 && (s.quad[0][1] - 48.0).abs() < 1e-4,
        "{:?}",
        s.quad
    );
    assert!((s.quad[1][0] - 32.0).abs() < 1e-4 && (s.quad[1][1] - 80.0).abs() < 1e-4);
}

#[test]
fn render_23_an_animated_piece_follows_the_wall_clock_and_reports_its_next_frame() {
    let (mut rig, mut v) = furniture_rig();
    v.furniture = vec![
        instance("F0", 0.0, 0.0, 16.0, 16.0),
        instance("F1", 16.0, 0.0, 16.0, 16.0),
    ];
    let cell_of =
        |rig: &Rig, list: &pa_render::DisplayList, i: usize| rig.atlas.cell(&list.sorted[i]).0;
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    // Any frame of a group is a valid key; at t = 0 every piece of the group shows frame 0.
    assert_eq!((cell_of(&rig, &list, 0), cell_of(&rig, &list, 1)), (0, 0));
    assert_eq!(next.after, Some(std::time::Duration::from_millis(100)));
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 150.0);
    assert_eq!(cell_of(&rig, &list, 0), 1);
    assert_eq!(next.after, Some(std::time::Duration::from_millis(50)));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 250.0);
    assert_eq!(cell_of(&rig, &list, 0), 2);
    // The loop wraps at 300 ms.
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 310.0);
    assert_eq!(cell_of(&rig, &list, 0), 0);
    // A static piece never asks to be redrawn.
    v.furniture = vec![instance("S", 0.0, 0.0, 32.0, 16.0)];
    let (_, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 310.0);
    assert_eq!(next.after, None);
}

#[test]
fn dev_07_furniture_art_in_flight_draws_nothing_and_an_unknown_id_draws_the_placeholder() {
    let (mut rig, mut v) = furniture_rig();
    // `GHOST` has a ref to an image that has not arrived; `UNKNOWN` has no ref at all.
    let mut cat_rows = serde_json::Map::new();
    cat_rows.insert(
        "GHOST".into(),
        json!({"img": "png/late.png", "x": 0, "y": 0, "w": 16, "h": 16}),
    );
    let cat = Catalog::from_message(&json!({
        "catalog": [
            {"id": "GHOST", "width": 16, "height": 16, "footprintW": 1, "footprintH": 1},
            {"id": "UNKNOWN", "width": 16, "height": 16, "footprintW": 1, "footprintH": 1},
        ],
        "spriteRefs": cat_rows,
    }))
    .unwrap();
    let mut table = HashMap::new();
    table.insert("GHOST".to_owned(), cat.sprite_ref("GHOST").unwrap().clone());
    rig.art.set_sprite_refs(table);
    v.catalog = Some(cat);
    v.furniture = vec![
        instance("GHOST", 0.0, 0.0, 16.0, 16.0),
        instance("UNKNOWN", 16.0, 0.0, 24.0, 20.0),
    ];
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    // The in-flight one draws nothing; the id nothing can resolve is the 32x32 placeholder
    // stretched to the piece's box.
    assert_eq!(list.sorted.len(), 1);
    let s = &list.sorted[0];
    assert_eq!(s.src[2], 32.0);
    assert_eq!(
        (s.quad[2][0] - s.quad[0][0], s.quad[2][1] - s.quad[0][1]),
        (24.0, 20.0)
    );
}

// ---- characters -----------------------------------------------------------------------------

/// A rig with a 9-column character sheet `char_0` (the default spec: walk 3, typing 2, reading 2,
/// coffee 2), the four effect sheets of the warp styles and a pet sheet.
fn world() -> (Rig, SceneView) {
    let rig = Rig::new();
    rig.art
        .register_sheet("char_0", sheet(9, 4, 16, 32, 10), 16, 32, None);
    rig.art
        .register_sheet("fx:phoenix", sheet(6, 1, 24, 32, 20), 24, 32, None);
    rig.art
        .register_sheet("fx:implode", sheet(4, 1, 16, 16, 21), 16, 16, None);
    rig.art
        .register_sheet("fx:fold", sheet(4, 1, 32, 16, 22), 32, 16, None);
    rig.art
        .register_sheet("fx:smoke", sheet(5, 1, 24, 24, 23), 24, 24, None);
    rig.art
        .register_sheet("fx:matrix-rain", sheet(1, 1, 32, 128, 24), 32, 128, None);
    rig.art
        .register_sheet("fx:beam", sheet(1, 1, 32, 128, 25), 32, 128, None);
    rig.art
        .register_sheet("fx:scuffle", sheet(4, 1, 32, 32, 26), 32, 32, None);
    rig.art
        .register_sheet("dog_0", sheet(8, 4, 16, 16, 30), 16, 16, None);
    rig.art
        .register_sheet("veh:car-red", sheet(1, 2, 40, 32, 40), 40, 32, None);
    (rig, view())
}

fn body(list: &pa_render::DisplayList, id: u64) -> &Sprite {
    list.sorted
        .iter()
        .find(|s| s.kind == SpriteKind::Character && s.id == (id << 8))
        .expect("body")
}

fn of_kind(list: &pa_render::DisplayList, k: SpriteKind) -> Vec<&Sprite> {
    list.sorted.iter().filter(|s| s.kind == k).collect()
}

#[test]
fn render_27_a_body_is_the_cell_of_its_pose_dir_and_frame() {
    let (mut rig, mut v) = world();
    let mut c = character(1, 100.0, 60.0, "char_0");
    c.pose = CharacterPose::Walk;
    c.dir = Direction::Right;
    c.clock.frame = 2;
    v.characters.insert(1, c);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let b = body(&list, 1);
    // Walk frame 2 is column 2; RIGHT is sheet row 2.
    assert_eq!(rig.atlas.cell(b), (2, 2, 10));
    assert_eq!(b.depth, 60.0 + 8.0 + 0.5);
    // Origin bottom-centre at (x, y).
    assert_eq!(b.quad[0], [92.0, 28.0]);
    assert_eq!(b.quad[2], [108.0, 60.0]);
}

#[test]
fn render_28_the_pose_chain_borrows_art_and_sit_is_synthesised() {
    let (mut rig, mut v) = world();
    // `drink` borrows `coffee` (columns 7 and 8), and `sit` has no track: the stand column drawn lower.
    let mut a = character(1, 10.0, 40.0, "char_0");
    a.pose = CharacterPose::Drink;
    a.clock.frame = 1;
    let mut b = character(2, 50.0, 40.0, "char_0");
    b.pose = CharacterPose::Sit;
    v.characters.insert(1, a);
    v.characters.insert(2, b);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(rig.atlas.cell(body(&list, 1)).0, 8);
    // The stand column is the middle of the walk track (column 1); the placeholder is the stand
    // cell shifted down inside the frame, so its pixels differ from the plain cell but it is the
    // same column.
    let sat = body(&list, 2);
    assert_eq!(sat.src[2] as u32, 16);
}

#[test]
fn render_31_a_typing_body_sits_six_pixels_lower_and_its_bubble_ten() {
    let (mut rig, mut v) = world();
    let mut c = character(1, 100.0, 60.0, "char_0");
    c.state = Some(CharacterState::Type);
    c.pose = CharacterPose::Typing;
    c.bubble_type = Some("permission".into());
    v.characters.insert(1, c);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let b = body(&list, 1);
    assert_eq!(b.quad[2][1], 66.0, "feet at y + 6");
    assert_eq!(b.depth, 68.5, "depth keeps the unlifted y");
    // The bubble: origin bottom-centre at (round x, round(y + 10 - 24)).
    let bubble = list
        .sorted
        .iter()
        .find(|s| s.depth == 1_000_000.0)
        .expect("bubble");
    assert_eq!(bubble.quad[2][1], 46.0);
    assert_eq!(bubble.src[2..], [11.0, 13.0]);
    assert_eq!(bubble.alpha, 1.0);
}

#[test]
fn render_32_the_waiting_bubble_fades_with_its_synced_timer_and_does_not_smooth_it() {
    let (mut rig, mut v) = world();
    let mut c = character(1, 100.4, 60.6, "char_0");
    c.bubble_type = Some("waiting".into());
    c.bubble_timer = 0.25;
    v.characters.insert(1, c);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let bubble = list.sorted.iter().find(|s| s.depth == 1_000_000.0).unwrap();
    assert_eq!(bubble.alpha, 0.5);
    // Whole world px: round(100.4) = 100 is the bubble's centre, round(60.6 - 24) = 37 its bottom.
    assert_eq!((bubble.quad[0][0] + bubble.quad[2][0]) / 2.0, 100.0);
    assert_eq!(bubble.quad[2][1], 37.0);
    // The other sprite is the permission one, which never fades.
    let mut p = character(2, 10.0, 60.0, "char_0");
    p.bubble_type = Some("permission".into());
    p.bubble_timer = 0.1;
    v.characters.insert(2, p);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let alphas: Vec<u8> = list
        .sorted
        .iter()
        .filter(|s| s.depth == 1_000_000.0)
        .map(alpha_byte)
        .collect();
    assert!(alphas.contains(&127) && alphas.contains(&255), "{alphas:?}");
}

#[test]
fn render_33_markers_sit_in_a_centred_row_and_the_cup_sips() {
    let (mut rig, mut v) = world();
    let mut c = character(1, 100.0, 60.0, "char_0");
    c.pose = CharacterPose::Coffee;
    c.afk = true;
    v.characters.insert(1, c);
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let marks: Vec<_> = list
        .sorted
        .iter()
        .filter(|s| s.depth == 1_000_001.0)
        .collect();
    assert_eq!(marks.len(), 2, "the cup and `afk`");
    assert!(
        marks.iter().all(|m| m.flags.linear),
        "markers are the LINEAR sprites"
    );
    // The row is centred over the head: the middle of the two.
    let left = marks
        .iter()
        .map(|m| m.quad[0][0])
        .fold(f32::INFINITY, f32::min);
    let right = marks
        .iter()
        .map(|m| m.quad[2][0])
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        ((left + right) / 2.0 - 100.0).abs() < 0.6,
        "centred on x: {left}..{right}"
    );
    // Bottom of the row: 34 px above the feet.
    assert!(
        marks
            .iter()
            .all(|m| (m.quad[2][1] - (60.0 - 34.0)).abs() < 1e-4)
    );
    // a sip is an ambient loop: it asks for frames at the figure rate, not at display rate
    assert!(
        next.ambient && !next.effect_running,
        "a sipping cup asks for frames"
    );
    // A third of the way through the loop the cup is tilted back and lifted by 0.066 em of 7.5.
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 2200.0 * 0.3);
    let cup = list
        .sorted
        .iter()
        .filter(|s| s.depth == 1_000_001.0)
        .min_by(|a, b| a.quad[0][0].total_cmp(&b.quad[0][0]))
        .unwrap();
    let pivot = [
        (cup.quad[2][0] + cup.quad[3][0]) / 2.0,
        (cup.quad[2][1] + cup.quad[3][1]) / 2.0,
    ];
    assert!(
        (f64::from(pivot[1]) - (60.0 - 34.0 - 0.066 * 7.5)).abs() < 1e-3,
        "{pivot:?}"
    );
    assert!(cup.quad[1][1] != cup.quad[0][1], "tilted");
    // Only the afk label when the pose is not a sip: no tilt, no frames asked for.
    v.characters.get_mut(1).unwrap().pose = CharacterPose::Idle;
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(
        list.sorted
            .iter()
            .filter(|s| s.depth == 1_000_001.0)
            .count(),
        1
    );
    assert!(!next.effect_running);
}

#[test]
fn render_33_markers_are_rasterised_at_the_zoom_bucket_and_drawn_at_world_size() {
    let (mut rig, mut v) = world();
    let mut c = character(1, 100.0, 60.0, "char_0");
    c.afk = true;
    v.characters.insert(1, c);
    let w_at = |rig: &mut Rig, zoom: f64| {
        let (list, _) = rig.build(&v, &camera(zoom, 0.0, 0.0), 0.0);
        let m = list
            .sorted
            .iter()
            .find(|s| s.depth == 1_000_001.0)
            .unwrap()
            .to_owned();
        (m.src[2], m.quad[2][0] - m.quad[0][0])
    };
    let (raster1, world1) = w_at(&mut rig, 1.0);
    let (raster3, world3) = w_at(&mut rig, 2.5);
    assert!(
        raster3 > raster1 * 2.0,
        "a higher bucket rasterises bigger: {raster1} vs {raster3}"
    );
    assert!(
        (world1 - world3).abs() < 0.8,
        "but is drawn at the same world size: {world1} vs {world3}"
    );
}

#[test]
fn render_42_a_body_whose_sheet_is_missing_draws_nothing_at_all() {
    let (mut rig, mut v) = world();
    let mut c = character(1, 100.0, 60.0, "pa:nobody");
    c.afk = true;
    c.bubble_type = Some("waiting".into());
    v.characters.insert(1, c);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!(
        list.sorted.is_empty(),
        "no body, no bubble, no marker, nothing stale (DEV-06)"
    );
}

// ---- warps ------------------------------------------------------------------------------------

fn warping(style: &str, phase: WarpPhase, timer: f64) -> pa_scene::CharacterView {
    let mut c = character(1, 100.0, 60.0, "char_0");
    c.warp.effect = Some(phase);
    c.warp.timer_s = timer;
    c.warp_style = Some(style.into());
    c.afk = true;
    c.bubble_type = Some("waiting".into());
    c
}

#[test]
fn render_34_a_warp_hides_the_bubble_and_the_markers_and_fades_the_body() {
    let (mut rig, mut v) = world();
    v.characters
        .insert(1, warping("phoenix", WarpPhase::Spawn, 0.3));
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!(
        list.sorted.iter().all(|s| s.depth < 1_000_000.0),
        "no bubble, no markers"
    );
    assert!(next.effect_running);
    let b = body(&list, 1);
    // spawn at p = 0.3: min(1, 0.3 * 1.35)
    assert!((f64::from(b.alpha) - 0.405).abs() < 0.005, "{}", b.alpha);
    // Phoenix: a frame overlay, `floor(p * 6)` = 1, anchored at the feet and scaled by height
    // (32 / 32 = 1), just in front of its own body.
    let o = of_kind(&list, SpriteKind::Effect);
    assert_eq!(o.len(), 1);
    assert_eq!(rig.atlas.cell(o[0]), (1, 0, 20));
    assert_eq!(o[0].depth, b.depth + 0.01);
    assert_eq!(o[0].quad[2], [112.0, 60.0]);
    // Despawn is the other curve: max(0, 1 - p * 1.15).
    v.characters
        .insert(1, warping("phoenix", WarpPhase::Despawn, 0.5));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!((f64::from(body(&list, 1).alpha) - 0.425).abs() < 0.005);
}

#[test]
fn render_34_the_matrix_band_is_the_repeat_texture_scrolled_across_the_figure() {
    let (mut rig, mut v) = world();
    let mut c = warping("matrix", WarpPhase::Spawn, 0.35);
    c.id = 1;
    v.characters.insert(1, c);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let o = list
        .sorted
        .iter()
        .find(|s| matches!(s.tex, TexRef::Texture(_)))
        .expect("tile");
    // One texture of its own for the whole world, REPEAT.
    {
        let log = rig.host.0.lock().unwrap();
        assert_eq!(log.created.len(), 1);
        assert_eq!(log.created[0].3, pa_render::Sampling::Repeat);
        assert_eq!((log.created[0].1, log.created[0].2), (32, 128));
    }
    // p = 0.35 / 0.7 = 0.5: tilePositionY = 28 - 0.5 * (32 + 28) = -2; tilePositionX = |1 * 11| % 16.
    assert_eq!(o.src, [11.0, -2.0, 16.0, 32.0]);
    assert_eq!(o.quad[0], [92.0, 28.0]);
    assert_eq!(o.quad[2], [108.0, 60.0]);
    // A second character shares the texture.
    let mut d = warping("beam", WarpPhase::Despawn, 0.4);
    d.id = 2;
    v.characters.insert(2, d);
    rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(
        rig.host.0.lock().unwrap().created.len(),
        2,
        "one per sheet, not per character"
    );
}

#[test]
fn render_34_implode_squeezes_spins_and_darkens_the_body_about_its_middle() {
    let (mut rig, mut v) = world();
    v.characters
        .insert(1, warping("implode", WarpPhase::Despawn, 0.65 * 0.5));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let b = body(&list, 1);
    assert_eq!(b.alpha, 1.0, "implode keeps its opacity");
    // p = 0.5: scaleX = 1 - 0.5^1.2, scaleY = 1 - 0.5^2.8, angle = 0.25 * 90, darken = 0.5^1.4.
    let sx = 1.0 - 0.5f64.powf(1.2);
    let sy = 1.0 - 0.5f64.powf(2.8);
    let v8 = (255.0 * (1.0 - 0.5f64.powf(1.4))).round() as f32 / 255.0;
    assert_eq!(b.tint, [v8; 3]);
    // Anchored at the middle: the unrotated box would have its bottom at y + 32*(1-sy)/2 ... check
    // through the quad's centre, which a turn about the origin moves, so compare the origin pivot:
    // the pivot is the midpoint of the bottom edge.
    let pivot = [
        (b.quad[2][0] + b.quad[3][0]) / 2.0,
        (b.quad[2][1] + b.quad[3][1]) / 2.0,
    ];
    let want_y = 60.0 - 32.0 * (1.0 - sy) / 2.0;
    assert!((f64::from(pivot[0]) - 100.0).abs() < 1e-3);
    assert!(
        (f64::from(pivot[1]) - want_y).abs() < 1e-3,
        "{pivot:?} vs {want_y}"
    );
    let w = ((b.quad[1][0] - b.quad[0][0]).powi(2) + (b.quad[1][1] - b.quad[0][1]).powi(2)).sqrt();
    assert!((f64::from(w) - 16.0 * sx).abs() < 1e-3);
    // The hole: a 16x16 frame at its authored size, centred on the body.
    let hole = of_kind(&list, SpriteKind::Effect);
    assert_eq!(hole.len(), 1);
    assert_eq!(
        (
            hole[0].quad[2][0] - hole[0].quad[0][0],
            hole[0].quad[2][1] - hole[0].quad[0][1]
        ),
        (16.0, 16.0)
    );
    assert_eq!((hole[0].quad[0][0] + hole[0].quad[2][0]) / 2.0, 100.0);
    assert_eq!((hole[0].quad[0][1] + hole[0].quad[2][1]) / 2.0, 60.0 - 16.0);
}

#[test]
fn render_34_a_style_whose_sheet_did_not_arrive_draws_the_figure_whole() {
    let mut rig = Rig::new();
    rig.art
        .register_sheet("char_0", sheet(9, 4, 16, 32, 10), 16, 32, None);
    let mut v = view();
    v.characters
        .insert(1, warping("phoenix", WarpPhase::Spawn, 0.3));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(list.sorted.len(), 1, "the body, and no overlay");
}

// ---- pets -----------------------------------------------------------------------------------------

#[test]
fn render_36_a_pet_is_its_servers_frame_lifted_onto_what_it_rests_on() {
    let (mut rig, mut v) = world();
    let mut p = pet(7, 50.0, 90.0, PetKind::Dog, 0);
    p.state = PetState::Sit;
    p.frame = 1;
    p.rest_lift = 12;
    v.pets.insert(7, p);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let s = of_kind(&list, SpriteKind::Pet)[0];
    // Pet spec: walk 3, sit 2 (columns 3 and 4); frame 1 = column 4.
    assert_eq!(rig.atlas.cell(s), (4, 0, 30));
    assert_eq!(s.depth, 90.0 + 8.5, "depth keeps the unlifted y");
    assert_eq!(s.quad[2][1], 78.0);
    // A variant with no sheet is not drawn.
    v.pets.insert(8, pet(8, 10.0, 10.0, PetKind::Cat, 3));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(of_kind(&list, SpriteKind::Pet).len(), 1);
}

#[test]
fn render_36_a_pet_fades_in_and_out_over_a_third_of_a_second_of_synced_time() {
    let (mut rig, mut v) = world();
    let mut a = pet(1, 10.0, 10.0, PetKind::Dog, 0);
    a.effect = Some("spawn".into());
    a.effect_timer = 0.15;
    let mut b = pet(2, 30.0, 10.0, PetKind::Dog, 0);
    b.effect = Some("despawn".into());
    b.effect_timer = 0.075;
    let mut c = pet(3, 50.0, 10.0, PetKind::Dog, 0);
    c.state = PetState::Despawn;
    c.effect_timer = 0.3;
    v.pets.insert(1, a);
    v.pets.insert(2, b);
    v.pets.insert(3, c);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let al = |id: u64| {
        of_kind(&list, SpriteKind::Pet)
            .into_iter()
            .find(|s| s.id == id << 8)
            .map(alpha_byte)
    };
    assert_eq!(al(1), Some(127), "0.5 of 255, truncated");
    assert_eq!(al(2), Some(191), "0.75 of 255, truncated");
    // Alpha exactly zero: Phaser's `willRender` skips the object, so nothing is submitted at all.
    assert_eq!(al(3), None);
}

fn scuffling(id: i32, x: f64, partner: i32, state: PetState) -> pa_scene::PetView {
    let mut p = pet(id, x, 100.0, PetKind::Dog, 0);
    p.state = state;
    p.scuffle_partner = Some(partner);
    p
}

#[test]
fn render_37_a_verified_pair_is_one_cloud_between_them_and_both_are_hidden() {
    let (mut rig, mut v) = world();
    v.pets.insert(1, scuffling(1, 40.0, 2, PetState::Scuffle));
    v.pets.insert(2, scuffling(2, 60.0, 1, PetState::Scuffle));
    v.pets.insert(3, pet(3, 200.0, 100.0, PetKind::Dog, 0));
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 95.0);
    let pets = of_kind(&list, SpriteKind::Pet);
    assert_eq!(pets.len(), 1, "only the bystander is drawn");
    let cloud = of_kind(&list, SpriteKind::Effect);
    assert_eq!(cloud.len(), 1);
    let c = cloud[0];
    // Frame floor(95 / 90) % 4 = 1; between them and 8 px low; just in front of the lower animal.
    assert_eq!(rig.atlas.cell(c), (1, 0, 26));
    assert_eq!(c.quad[2], [66.0, 108.0]);
    assert_eq!(c.depth, 100.0 + 8.0 + 0.5 + 0.1);
    // The next frame boundary is the next multiple of 90.
    assert_eq!(next.after, Some(std::time::Duration::from_millis(85)));
}

#[test]
fn render_37_a_half_arrived_pair_draws_no_cloud_and_keeps_both_animals() {
    let (mut rig, mut v) = world();
    v.pets.insert(1, scuffling(1, 40.0, 2, PetState::Scuffle));
    v.pets.insert(2, scuffling(2, 60.0, 1, PetState::Idle)); // has not caught up
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(of_kind(&list, SpriteKind::Pet).len(), 2);
    assert!(of_kind(&list, SpriteKind::Effect).is_empty());
    // A partner that names someone else is no pair either.
    v.pets.insert(2, scuffling(2, 60.0, 9, PetState::Scuffle));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(of_kind(&list, SpriteKind::Pet).len(), 2);
}

#[test]
fn render_37_without_the_cloud_art_both_animals_stay_visible() {
    let mut rig = Rig::new();
    rig.art
        .register_sheet("dog_0", sheet(8, 4, 16, 16, 30), 16, 16, None);
    let mut v = view();
    v.pets.insert(1, scuffling(1, 40.0, 2, PetState::Scuffle));
    v.pets.insert(2, scuffling(2, 60.0, 1, PetState::Scuffle));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(of_kind(&list, SpriteKind::Pet).len(), 2);
}

#[test]
fn render_38_the_winner_and_the_loser_wear_a_badge_that_a_cloud_hides() {
    let (mut rig, mut v) = world();
    let mut w = pet(1, 40.0, 100.0, PetKind::Dog, 0);
    w.state = PetState::Win;
    w.rest_lift = 4;
    let mut l = pet(2, 80.0, 100.0, PetKind::Dog, 0);
    l.state = PetState::Lose;
    v.pets.insert(1, w);
    v.pets.insert(2, l);
    v.pets.insert(3, pet(3, 120.0, 100.0, PetKind::Dog, 0));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let badges: Vec<_> = list
        .sorted
        .iter()
        .filter(|s| s.depth == 1_000_001.0)
        .collect();
    assert_eq!(badges.len(), 2, "the bystander has none");
    // Bottom of the badge: 18 above the lifted feet.
    assert!(
        badges
            .iter()
            .any(|b| (b.quad[2][1] - (100.0 - 4.0 - 18.0)).abs() < 1e-4)
    );
    assert!(badges.iter().all(|b| b.flags.linear));
    // Win bobs on the talk frames (columns 6 and 7), lose sits (3, 4).
    let pets = of_kind(&list, SpriteKind::Pet);
    let col = |id: u64| {
        rig.atlas
            .cell(pets.iter().find(|s| s.id == id << 8).unwrap())
            .0
    };
    assert_eq!(col(1), 6);
    assert_eq!(col(2), 3);
}

// ---- karts ----------------------------------------------------------------------------------------

#[test]
fn render_39_a_kart_is_two_halves_turned_by_the_heading_with_the_driver_between() {
    let (mut rig, mut v) = world();
    let mut k = kart(5, 200.0, 100.0, std::f64::consts::FRAC_PI_2);
    k.driver_id = 1;
    v.karts.insert(5, k);
    v.characters
        .insert(1, character(1, 9999.0, 9999.0, "char_0"));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let karts = of_kind(&list, SpriteKind::Kart);
    assert_eq!(karts.len(), 2);
    let (back, front) = (karts[0], karts[1]);
    assert_eq!(rig.atlas.cell(back), (0, 0, 40));
    assert_eq!(rig.atlas.cell(front), (0, 1, 40));
    assert_eq!(back.depth, 108.5);
    assert_eq!(front.depth, 109.5);
    // Origin at the centre, turned a quarter: the 40x32 box becomes 32 wide and 40 tall about (200, 100).
    assert!(
        (back.quad[0][0] - 216.0).abs() < 1e-3 && (back.quad[0][1] - 80.0).abs() < 1e-3,
        "{:?}",
        back.quad
    );
    // The driver is a 14x14 helmet from the KART's position, never from the character's own.
    let helmet = body(&list, 1);
    assert_eq!(helmet.depth, 109.0);
    assert_eq!(helmet.src[2..], [14.0, 14.0]);
    // Seat 4 px back along the heading (down the screen at a quarter turn): (200, 100 - 4).
    let centre = [
        (helmet.quad[0][0] + helmet.quad[2][0]) / 2.0,
        (helmet.quad[0][1] + helmet.quad[2][1]) / 2.0,
    ];
    assert!(
        (centre[0] - 200.0).abs() < 1e-3 && (centre[1] - 96.0).abs() < 1e-3,
        "{centre:?}"
    );
}

#[test]
fn render_42_a_driver_is_a_helmet_and_nothing_else() {
    let (mut rig, mut v) = world();
    let mut k = kart(5, 200.0, 100.0, 0.0);
    k.driver_id = 1;
    v.karts.insert(5, k);
    let mut c = warping("phoenix", WarpPhase::Spawn, 0.3);
    c.pose = CharacterPose::Coffee;
    v.characters.insert(1, c);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    // Two kart halves and one helmet: no bubble, no marker, no warp art, no figure.
    assert_eq!(list.sorted.len(), 3);
    // The figure is restored when the kart goes (DEV-04: its origin never stayed behind).
    v.karts.remove(5);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let b = body(&list, 1);
    assert_eq!(b.quad[2], [108.0, 60.0]);
}

#[test]
fn render_39_a_kart_whose_sheet_is_missing_is_hidden_and_lays_no_marks() {
    let mut rig = Rig::new();
    let mut v = view();
    let mut k = kart(5, 200.0, 100.0, 0.0);
    k.sliding = true;
    v.karts.insert(5, k);
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!(list.sorted.is_empty());
    assert!(!next.effect_running);
}

#[test]
fn render_41_skid_marks_are_throttled_globally_fade_and_wrap_a_ring_of_96() {
    let (mut rig, mut v) = world();
    let mut k = kart(5, 200.0, 100.0, 0.5);
    k.sliding = true;
    v.karts.insert(5, k);
    let marks = |rig: &mut Rig, v: &SceneView, t: f64| {
        let (list, next) = rig.build(v, &camera(1.0, 0.0, 0.0), t);
        (
            list.sorted
                .iter()
                .filter(|s| s.depth == -100_000.0 + 0.5)
                .cloned()
                .collect::<Vec<_>>(),
            next,
        )
    };
    assert_eq!(marks(&mut rig, &v, 0.0).0.len(), 1);
    // 30 ms later: throttled (55 ms between marks, one clock for every kart).
    assert_eq!(marks(&mut rig, &v, 30.0).0.len(), 1);
    let (m, next) = marks(&mut rig, &v, 60.0);
    assert_eq!(m.len(), 2);
    assert!(next.effect_running, "fading marks ask for frames");
    // 9x3 px, turned by the heading, tinted, 0.4 * (1 - age).
    let first = &m[0];
    assert_eq!(first.tint, [10.0 / 255.0, 9.0 / 255.0, 8.0 / 255.0]);
    let len = ((first.quad[1][0] - first.quad[0][0]).powi(2)
        + (first.quad[1][1] - first.quad[0][1]).powi(2))
    .sqrt();
    assert!((len - 9.0).abs() < 1e-3);
    assert!((f64::from(first.alpha) - 0.4 * (1.0 - 60.0 / 2600.0)).abs() < 0.005);
    // Stop sliding; both marks are spent after 2.6 s and the frames stop.
    v.karts.get_mut(5).unwrap().sliding = false;
    let (m, _) = marks(&mut rig, &v, 2620.0);
    assert_eq!(m.len(), 1, "the first mark is spent, the second is not");
    let (m, next) = marks(&mut rig, &v, 2700.0);
    assert!(m.is_empty());
    assert!(!next.effect_running);
    // The ring recycles the oldest slot: 200 marks never leave more than 96 alive.
    v.karts.get_mut(5).unwrap().sliding = true;
    for i in 0..200 {
        rig.build(&v, &camera(1.0, 0.0, 0.0), 10_000.0 + f64::from(i) * 56.0);
    }
    let (m, _) = marks(&mut rig, &v, 10_000.0 + 200.0 * 56.0 - 1.0);
    assert!(m.len() <= 96 && m.len() > 40, "{}", m.len());
}

#[test]
fn render_41_oil_slicks_are_dark_blots_on_the_cells_the_server_names() {
    let (mut rig, mut v) = world();
    let cols = v.layout.as_ref().unwrap().cols; // 20
    v.slicks = vec![0, cols + 3];
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let s: Vec<_> = list
        .sorted
        .iter()
        .filter(|s| s.depth == -100_000.0 + 0.4)
        .collect();
    assert_eq!(s.len(), 2);
    assert_eq!(s[1].quad[0][0], 3.0 * 16.0);
    assert!((f64::from(s[1].quad[2][1] - s[1].quad[0][1]) - 11.52).abs() < 1e-4);
    assert_eq!(alpha_byte(s[0]), 183, "0.72 of 255, truncated");
    assert_eq!(s[0].tint, [20.0 / 255.0, 16.0 / 255.0, 12.0 / 255.0]);
}

#[test]
fn render_40_a_helmet_is_the_chosen_style_or_the_drivers_own_colours() {
    let (mut rig, mut v) = world();
    // `char_0`'s first frame is one flat colour per cell, so the derived colours are that colour
    // for the shell and (equal to the shell) the default trim.
    let mut k1 = kart(5, 100.0, 100.0, 0.0);
    k1.driver_id = 1;
    let mut k2 = kart(6, 200.0, 100.0, 0.0);
    k2.driver_id = 2;
    v.karts.insert(5, k1);
    v.karts.insert(6, k2);
    let mut a = character(1, 0.0, 0.0, "char_0");
    a.helmet = "cherry-stripe".into();
    v.characters.insert(1, a);
    v.characters.insert(2, character(2, 0.0, 0.0, "char_0"));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let (ha, hb) = (body(&list, 1), body(&list, 2));
    assert_ne!(ha.src, hb.src, "different helmets are different frames");
    // The shell pixel of the chosen helmet is the table's colour (#c51a1b) over the rim, left of the visor.
    let px = rig.atlas.texel(ha, 4, 3);
    assert_eq!(&px[..3], &[0xc5, 0x1a, 0x1b]);
    // Twelve karts in one helmet are one frame: building again adds nothing.
    let before = rig.art.stats().frames;
    rig.build(&v, &camera(1.0, 0.0, 0.0), 16.0);
    assert_eq!(rig.art.stats().frames, before);
}

#[test]
fn render_25_sprites_carry_the_kind_and_id_that_break_depth_ties() {
    let (mut rig, mut v) = world();
    v.characters.insert(2, character(2, 100.0, 60.0, "char_0"));
    v.characters.insert(1, character(1, 100.0, 60.0, "char_0"));
    v.pets.insert(1, pet(1, 100.0, 60.0, PetKind::Dog, 0));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let mut s = list.sorted.clone();
    pa_render::sort_display(&mut s);
    let order: Vec<_> = s.iter().map(|x| x.kind).collect();
    assert_eq!(
        order,
        [
            SpriteKind::Character,
            SpriteKind::Character,
            SpriteKind::Pet
        ]
    );
    assert!(s[0].id < s[1].id, "characters tie by id");
}

#[test]
fn a_character_that_still_moves_asks_for_frames_until_it_arrives() {
    let (mut rig, mut v) = world();
    let mut c = character(1, 100.0, 60.0, "char_0");
    c.pawn.step(0.1);
    c.pawn.retarget(300.0, 60.0);
    v.characters.insert(1, c);
    let (_, next) = rig.build(&v, &camera(1.5, 0.0, 0.0), 0.0);
    assert!(next.interpolating);
    let mut c = character(2, 100.0, 60.0, "char_0");
    c.state = Some(CharacterState::Idle);
    let mut v2 = view();
    v2.characters.insert(2, c);
    let (_, next) = rig.build(&v2, &camera(1.5, 0.0, 0.0), 0.0);
    assert!(!next.interpolating);
    assert_eq!(next.after, None);
    assert!(!next.effect_running);
}
