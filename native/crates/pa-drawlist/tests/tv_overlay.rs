//! Televisions (RENDER-45, EDITORS-69, EDITORS-70) and the screen-space overlays: name labels,
//! chat bubbles, the kart prompt (SCENE-35, 36, 40, UI-58, 65, 66).
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use pa_assets::TvPictures;
use pa_media::RgbaImage;
use pa_render::{Sampling, SpriteKind, TexRef};
use pa_scene::{BubblePlaced, KartPrompt, NameLabel, TvTarget, TvView};

fn tv_view(key: &str, src: &str, with_target: bool) -> TvView {
    TvView {
        key: key.into(),
        src: src.into(),
        frame_w: 4,
        frame_h: 2,
        delays: vec![100, 50, 2000],
        target: with_target.then(|| TvTarget {
            key: key.into(),
            x: 48.0,
            y: 64.0,
            w: 32.0,
            h: 24.0,
            depth: 80.0,
        }),
    }
}

fn tv_rig() -> (Rig, Arc<Mutex<TvPictures>>) {
    let mut rig = Rig::new();
    let tv = Arc::new(Mutex::new(TvPictures::default()));
    rig.draw.set_tv_source(Box::new(tv.clone()));
    (rig, tv)
}

fn picture() -> RgbaImage {
    // Three 4x2 frames side by side.
    let mut img = RgbaImage::new(12, 2);
    for y in 0..2 {
        for x in 0..12 {
            let i = (y * 12 + x) * 4;
            img.pixels[i..i + 4].copy_from_slice(&[(x / 4 * 100) as u8, 50, 50, 255]);
        }
    }
    img
}

#[test]
fn render_45_a_television_shows_its_picture_contained_on_a_black_backing() {
    let (mut rig, tv) = tv_rig();
    let mut v = view();
    v.tvs = vec![tv_view("3,4", "/tv/z/3,4/ab", true)];
    // First build: the picture is requested, nothing is drawn yet.
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 1000.0);
    assert!(list.sorted.is_empty());
    assert!(tv.lock().unwrap().deliver("/tv/z/3,4/ab", Ok(picture())));
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 1000.0);
    assert_eq!(list.sorted.len(), 2);
    let backing = &list.sorted[0];
    let pic = &list.sorted[1];
    assert_eq!(backing.kind, SpriteKind::Effect);
    assert_eq!(backing.depth, 80.004);
    assert_eq!(backing.tint, [5.0 / 255.0; 3]);
    assert_eq!(
        (backing.quad[0], backing.quad[2]),
        ([48.0, 64.0], [80.0, 88.0])
    );
    // 4x2 into 32x24: scale min(8, 12) = 8, so 32x16, centred on (64, 76).
    assert_eq!(pic.depth, 80.005);
    assert_eq!((pic.quad[0], pic.quad[2]), ([48.0, 68.0], [80.0, 84.0]));
    assert!(
        pic.flags.linear && !pic.flags.flip_x && !pic.flags.flip_y,
        "never mirrored"
    );
    assert_eq!(pic.alpha, 1.0);
    assert_eq!(pic.src, [0.0, 0.0, 4.0, 2.0]);
    assert!(matches!(pic.tex, TexRef::Texture(_)));
    let log = rig.host.0.lock().unwrap();
    assert_eq!(log.created.len(), 1);
    assert_eq!(
        (log.created[0].1, log.created[0].2, log.created[0].3),
        (12, 2, Sampling::Linear)
    );
    drop(log);
    // The next frame change is 100 ms away.
    assert_eq!(next.after, Some(Duration::from_millis(100)));
}

#[test]
fn render_45_the_frame_phase_is_local_and_walks_the_delays() {
    let (mut rig, tv) = tv_rig();
    let mut v = view();
    v.tvs = vec![tv_view("3,4", "/tv/z/3,4/ab", true)];
    rig.build(&v, &camera(1.0, 0.0, 0.0), 500.0);
    tv.lock().unwrap().deliver("/tv/z/3,4/ab", Ok(picture()));
    // First drawn at 1000: that is the phase origin.
    let src_x = |rig: &mut Rig, t: f64| {
        let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), t);
        (list.sorted[1].src[0], next.after)
    };
    assert_eq!(src_x(&mut rig, 1000.0).0, 0.0);
    assert_eq!(src_x(&mut rig, 1099.0).0, 0.0);
    assert_eq!(src_x(&mut rig, 1100.0).0, 4.0);
    assert_eq!(src_x(&mut rig, 1149.0).0, 4.0);
    let (x, next) = src_x(&mut rig, 1150.0);
    assert_eq!(x, 8.0);
    assert_eq!(next, Some(Duration::from_millis(2000)));
    // One loop is 2150 ms.
    assert_eq!(src_x(&mut rig, 1000.0 + 2150.0 + 10.0).0, 0.0);
}

#[test]
fn render_45_a_still_picture_never_asks_to_be_redrawn() {
    let (mut rig, tv) = tv_rig();
    let mut v = view();
    let mut t = tv_view("3,4", "/tv/z/3,4/ab", true);
    t.delays = vec![100];
    v.tvs = vec![t];
    rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let mut img = RgbaImage::new(4, 2);
    img.pixels.fill(255);
    tv.lock().unwrap().deliver("/tv/z/3,4/ab", Ok(img));
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 10.0);
    assert_eq!(list.sorted.len(), 2);
    assert_eq!(next.after, None);
}

#[test]
fn edit_70_a_turned_television_shows_nothing_and_asks_for_nothing() {
    let (mut rig, tv) = tv_rig();
    let mut v = view();
    v.tvs = vec![tv_view("3,4", "/tv/z/3,4/ab", false)]; // no glass: the piece is turned
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!(list.sorted.is_empty());
    assert!(
        !tv.lock().unwrap().deliver("/tv/z/3,4/ab", Ok(picture())),
        "never fetched, so not wanted"
    );
}

#[test]
fn edit_69_a_picture_has_one_texture_however_many_screens_show_it_and_loses_it_when_none_does() {
    let (mut rig, tv) = tv_rig();
    let mut v = view();
    v.tvs = vec![
        tv_view("3,4", "/tv/z/p", true),
        tv_view("9,9", "/tv/z/p", true),
    ];
    rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    tv.lock().unwrap().deliver("/tv/z/p", Ok(picture()));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(list.sorted.len(), 4, "two backings and two pictures");
    assert_eq!(
        rig.host.0.lock().unwrap().created.len(),
        1,
        "one picture, one texture"
    );
    assert_eq!(rig.draw.owned_textures(), 1);
    // Somebody walks up and changes one television: the old picture is still wanted by the other.
    v.tvs[0].src = "/tv/z/q".into();
    rig.build(&v, &camera(1.0, 0.0, 0.0), 1.0);
    assert_eq!(rig.draw.owned_textures(), 1);
    // The map goes away: no television, no picture, no texture.
    v.tvs.clear();
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 2.0);
    assert!(list.sorted.is_empty());
    assert_eq!(rig.draw.owned_textures(), 0);
    assert_eq!(rig.host.0.lock().unwrap().live(), 0);
}

// ---- overlays -----------------------------------------------------------------------------------

fn name(id: i32, text: &str, world: (f64, f64)) -> NameLabel {
    NameLabel {
        id,
        text: text.into(),
        world,
        screen: (0, 0),
    }
}

fn screen_box(cam: &pa_render::Camera, s: &pa_render::Sprite) -> ((f64, f64), (f64, f64)) {
    let tl = cam.world_to_screen(f64::from(s.quad[0][0]), f64::from(s.quad[0][1]));
    let br = cam.world_to_screen(f64::from(s.quad[2][0]), f64::from(s.quad[2][1]));
    (tl, br)
}

#[test]
fn scene_35_a_name_label_is_one_to_one_on_screen_at_any_zoom_and_whole_pixels() {
    for zoom in [1.0, 1.5, 2.0, 0.7] {
        let mut rig = Rig::new();
        let mut v = view();
        v.overlays.name_labels = vec![name(3, "Alice", (100.3, 200.6))];
        let cam = camera(zoom, 20.0, 30.0);
        let (list, _) = rig.build(&v, &cam, 0.0);
        assert_eq!(list.sorted.len(), 1);
        let s = &list.sorted[0];
        assert_eq!(s.depth, 2_000_000.0);
        let (w, h) = {
            let log = rig.host.0.lock().unwrap();
            (f64::from(log.created[0].1), f64::from(log.created[0].2))
        };
        let (tl, br) = screen_box(&cam, s);
        assert!(
            ((br.0 - tl.0) - w).abs() < 1e-3 && ((br.1 - tl.1) - h).abs() < 1e-3,
            "1:1 at zoom {zoom}"
        );
        assert!(
            (tl.0 - tl.0.round()).abs() < 1e-3 && (tl.1 - tl.1.round()).abs() < 1e-3,
            "whole pixels at {zoom}: {tl:?}"
        );
        // Bottom-centre on the rounded anchor.
        let (ax, ay) = cam.world_to_screen(100.3, 200.6);
        assert!((br.1 - ay.round()).abs() < 1e-3);
        assert!(((tl.0 + br.0) / 2.0 - ax.round()).abs() <= 0.5 + 1e-3);
        // A pixel-art font label with a halo: something is drawn, in light ink.
        let px = rig.host.0.lock().unwrap().pixels[0].clone();
        assert!(
            px.as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] == 255 && p[0] > 200)
        );
    }
}

#[test]
fn scene_36_a_bubble_is_a_rounded_light_box_with_dark_text_and_a_shadow() {
    let mut rig = Rig::new();
    let mut v = view();
    v.overlays.bubbles = vec![BubblePlaced {
        key: "c:1".into(),
        text: "Hello there".into(),
        world: (120.0, 90.0),
        screen: (0, 0),
    }];
    let cam = camera(1.5, 0.0, 0.0);
    let (list, _) = rig.build(&v, &cam, 0.0);
    assert_eq!(list.sorted.len(), 1);
    assert_eq!(list.sorted[0].depth, 2_000_001.0);
    let log = rig.host.0.lock().unwrap();
    let (w, h) = (log.created[0].1 as usize, log.created[0].2 as usize);
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        [
            log.pixels[0][i],
            log.pixels[0][i + 1],
            log.pixels[0][i + 2],
            log.pixels[0][i + 3],
        ]
    };
    assert_eq!(px(0, 0)[3], 0, "the corner is rounded away");
    assert_eq!(
        px(w / 2, 2),
        [0xf7, 0xf5, 0xf2, 0xff],
        "#f7f5f2 box (padding row)"
    );
    // The two rows of shadow below the box: translucent black.
    let sh = px(w / 2, h - 1);
    assert_eq!((sh[0], sh[1], sh[2]), (0, 0, 0));
    assert!(sh[3] > 80 && sh[3] < 100, "{}", sh[3]);
    // Dark text inside.
    let dark = (0..w * h).any(|i| {
        let p = &log.pixels[0][i * 4..i * 4 + 4];
        p[3] == 255 && p[0] < 0x60 && p[1] < 0x60
    });
    assert!(dark, "#181614 text");
}

#[test]
fn scene_36_a_long_line_wraps_at_fourteen_rem() {
    let mut rig = Rig::new();
    let mut v = view();
    let long = "word ".repeat(60);
    v.overlays.bubbles = vec![BubblePlaced {
        key: "c:1".into(),
        text: long,
        world: (120.0, 90.0),
        screen: (0, 0),
    }];
    rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let log = rig.host.0.lock().unwrap();
    let (w, h) = (log.created[0].1, log.created[0].2);
    // 14 rem is 280 px of text plus 2 x 11 px of padding.
    assert!(w <= 280 + 22 && w > 200, "{w}");
    assert!(h > 60, "it wrapped onto several lines: {h}");
}

#[test]
fn scene_40_the_kart_prompt_has_the_house_border_and_fill() {
    let mut rig = Rig::new();
    let mut v = view();
    v.overlays.kart_prompt = Some(KartPrompt {
        kart_id: 5,
        text: pa_scene::KART_PROMPT_TEXT,
        world: (300.0, 180.0),
        screen: (0, 0),
    });
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(list.sorted.len(), 1);
    assert_eq!(list.sorted[0].depth, 2_000_002.0);
    let log = rig.host.0.lock().unwrap();
    let (w, h) = (log.created[0].1 as usize, log.created[0].2 as usize);
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        log.pixels[0][i..i + 4].to_vec()
    };
    assert_eq!(
        px(1, h / 2),
        vec![0x0a, 0x09, 0x08, 0xff],
        "2px solid #0a0908"
    );
    assert_eq!(px(3, h / 2), vec![0x1c, 0x1a, 0x19, 0xff], "#1c1a19 inside");
    assert_eq!(px(0, 0)[3], 0);
}

#[test]
fn overlay_pictures_are_shared_by_text_and_freed_after_a_while() {
    let mut rig = Rig::new();
    let mut v = view();
    v.overlays.name_labels = vec![name(1, "Bob", (10.0, 50.0)), name(2, "Bob", (90.0, 50.0))];
    let cam = camera(1.0, 0.0, 0.0);
    let (list, _) = rig.build(&v, &cam, 0.0);
    assert_eq!(list.sorted.len(), 2);
    assert_eq!(
        rig.host.0.lock().unwrap().created.len(),
        1,
        "one texture for one text"
    );
    v.overlays.name_labels.clear();
    for _ in 0..100 {
        rig.build(&v, &cam, 0.0);
    }
    assert_eq!(
        rig.draw.owned_textures(),
        1,
        "kept for a while in case the label comes back"
    );
    for _ in 0..40 {
        rig.build(&v, &cam, 0.0);
    }
    assert_eq!(rig.draw.owned_textures(), 0);
    assert_eq!(rig.host.0.lock().unwrap().live(), 0);
    // Coming back rasterises again.
    v.overlays.name_labels = vec![name(1, "Bob", (10.0, 50.0))];
    rig.build(&v, &cam, 0.0);
    assert_eq!(rig.host.0.lock().unwrap().created.len(), 2);
}

#[test]
fn reset_removes_every_texture_the_builder_created() {
    let (mut rig, tv) = tv_rig();
    let mut v = view();
    v.tvs = vec![tv_view("3,4", "/tv/z/p", true)];
    v.overlays.name_labels = vec![name(1, "Bob", (10.0, 50.0))];
    let mut c = character(1, 10.0, 10.0, "char_0");
    c.warp.effect = Some(pa_motion::anim::WarpPhase::Spawn);
    c.warp_style = Some("matrix".into());
    v.characters.insert(1, c);
    rig.art
        .register_sheet("char_0", common::sheet(9, 4, 16, 32, 1), 16, 32, None);
    rig.art.register_sheet(
        "fx:matrix-rain",
        common::sheet(1, 1, 32, 128, 2),
        32,
        128,
        None,
    );
    rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    tv.lock().unwrap().deliver("/tv/z/p", Ok(picture()));
    rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!(rig.draw.owned_textures() >= 3);
    rig.draw.reset();
    assert_eq!(rig.draw.owned_textures(), 0);
    assert_eq!(rig.host.0.lock().unwrap().live(), 0);
}
