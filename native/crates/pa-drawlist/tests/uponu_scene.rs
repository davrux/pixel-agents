//! The real map end to end: uponu's layout, catalog and tilesets as the server serves them, through
//! the draw list and the GPU renderer, against what the TypeScript client drew for the same map
//! (`fixtures/art/scenes/uponu-office.png`, headless Chromium, 1400x813, zoom 1.5).
//!
//! The capture has moving agents, animated pieces, ON monitors and DOM text in it, so the
//! comparison is over the pixels that two captures 1.5 s apart agree on, and it asks for the
//! static world to be identical there. The camera follow position is not recorded: the test finds
//! it by search, which is itself a check (a wrong draw order or a wrong cell has no scroll at which
//! it matches).
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use common::gpu::GpuWorld;
use common::real::{json, load_world, png};
use common::*;
use pa_render::Camera;
use pa_shared::enums::{CharacterPose, CharacterState, Direction};

const W: u32 = 1400;
const H: u32 = 813;

fn camera_at(scroll_y: f64) -> Camera {
    // The map is narrower than the view at zoom 1.5, so the bounds centre it: midX = 448.
    Camera {
        scroll_x: 448.0 - f64::from(W) / 2.0,
        scroll_y,
        zoom: 1.5,
        width: W,
        height: H,
    }
}

/// Fraction of the pixels of `mask` (true = compare) where the two images are identical.
fn agreement(a: &[u8], b: &[u8], mask: &[bool]) -> (f64, usize) {
    let (mut same, mut total) = (0usize, 0usize);
    for (i, m) in mask.iter().enumerate() {
        if !*m {
            continue;
        }
        total += 1;
        if a[i * 4..i * 4 + 3] == b[i * 4..i * 4 + 3] {
            same += 1;
        }
    }
    (same as f64 / total.max(1) as f64, total)
}

#[test]
fn render_16_20_22_the_uponu_static_world_is_what_the_typescript_client_drew() {
    let u = load_world("inputs/layout-uponu.json");
    let mut text = text_system();
    let mut world = GpuWorld::new(W, H);
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    draw.set_texture_host(world.host());
    let cam0 = camera_at(0.0);
    let (list, next) = draw.build(&u.view, &u.art, &mut text, &cam0, &clocks(0.0));
    world.upload(&u.art);
    assert!(next.statics_changed);
    eprintln!(
        "statics {} dynamic {}",
        list.statics.len(),
        list.sorted.len()
    );
    assert!(
        list.statics.len() > 2500,
        "ground, decals and walls of a 56x57 map"
    );
    assert!(list.sorted.len() > 100, "its furniture");

    // The reference and the pixels two captures of it agree on.
    let (ia, ib) = (
        png("art/scenes/uponu-office.png"),
        png("art/scenes/uponu-office.b.png"),
    );
    assert_eq!((ia.width, ia.height), (W, H));
    let (a, b) = (ia.pixels, ib.pixels);
    let stable: Vec<bool> = (0..(W * H) as usize)
        .map(|i| a[i * 4..i * 4 + 4] == b[i * 4..i * 4 + 4])
        .collect();
    assert!(stable.iter().filter(|s| **s).count() > 1_100_000);

    // Find the follow camera: scroll_y is somewhere in the map plus its half-screen overscroll.
    let mut best = (0.0f64, -1.0f64);
    let mut y = -271.0;
    while y <= 912.0 - 270.0 + 271.0 {
        let cam = camera_at(y);
        let (list, _) = draw.build(&u.view, &u.art, &mut text, &cam, &clocks(0.0));
        world.upload(&u.art);
        let out = world.render(&list, &cam);
        // Coarse: every 7th pixel row and column.
        let coarse: Vec<bool> = (0..(W * H) as usize)
            .map(|i| {
                stable[i]
                    && (i % W as usize).is_multiple_of(7)
                    && (i / W as usize).is_multiple_of(7)
            })
            .collect();
        let (f, _) = agreement(&out, &a, &coarse);
        if f > best.1 {
            best = (y, f);
        }
        y += 4.0;
    }
    eprintln!("coarse best scroll_y {} at {:.4}", best.0, best.1);
    let mut fine = best;
    let mut y = best.0 - 4.0;
    while y <= best.0 + 4.0 {
        let cam = camera_at(y);
        let (list, _) = draw.build(&u.view, &u.art, &mut text, &cam, &clocks(0.0));
        world.upload(&u.art);
        let out = world.render(&list, &cam);
        let (f, _) = agreement(&out, &a, &stable);
        if f > fine.1 {
            fine = (y, f);
        }
        y += 0.5;
    }
    eprintln!("fine best scroll_y {} at {:.5}", fine.0, fine.1);

    // Sub-pixel refinement: a fractional scroll moves every edge by a fraction of a screen pixel.
    let mut finest = (fine.0, -252.0, fine.1);
    for dx in -8..=8 {
        for dy in -8..=8 {
            let cam = Camera {
                scroll_x: -252.0 + f64::from(dx) * 0.125,
                scroll_y: fine.0 + f64::from(dy) * 0.0625,
                ..camera_at(0.0)
            };
            let (list, _) = draw.build(&u.view, &u.art, &mut text, &cam, &clocks(0.0));
            world.upload(&u.art);
            let out = world.render(&list, &cam);
            let (f, _) = agreement(&out, &a, &stable);
            if f > finest.2 {
                finest = (cam.scroll_y, cam.scroll_x, f);
            }
        }
    }
    eprintln!(
        "finest scroll ({}, {}) at {:.5}",
        finest.1, finest.0, finest.2
    );

    // The follow camera centres on the player: tile row 45's centre, (x, 728), so scroll_y is
    // exactly 321.5 and scroll_x is the bounds' -252.
    //
    // At zoom 1.5 every second texel boundary falls EXACTLY on a pixel centre, and which texel such
    // a tie samples is whatever float rounding the rasteriser's interpolation produces: neither
    // browser nor GPU promises it, so the capture and this renderer legitimately disagree on some
    // of those pixels by one texel. What must hold is that every pixel of the capture is a pixel
    // THIS renderer produces under some resolution of the ties, which nudging the camera by a hair
    // in each direction enumerates. Anything outside that set is a real difference.
    let e = 0.01;
    let variants: Vec<Vec<u8>> = [
        (0.0, 0.0),
        (e, 0.0),
        (-e, 0.0),
        (0.0, e),
        (0.0, -e),
        (e, e),
        (-e, -e),
        (e, -e),
        (-e, e),
    ]
    .iter()
    .map(|(ex, ey)| {
        let cam = Camera {
            scroll_x: -252.0 + ex,
            scroll_y: 321.5 + ey,
            ..camera_at(0.0)
        };
        let (list, _) = draw.build(&u.view, &u.art, &mut text, &cam, &clocks(0.0));
        world.upload(&u.art);
        world.render(&list, &cam)
    })
    .collect();
    // What the capture holds that this renderer does not draw at all: the uponu logo (a placed image
    // whose file is not among the fixtures), the player and two agents (no characters here), and the
    // monitors the agents switched on.
    let excluded = |x: usize, y: usize| {
        (500..1180).contains(&x) && (210..340).contains(&y)
            || (925..980).contains(&x) && (350..420).contains(&y)
            || (430..680).contains(&x) && (30..130).contains(&y)
    };
    let (mut compared, mut explained, mut exact) = (0usize, 0usize, 0usize);
    let mut unexplained = Vec::new();
    for i in 0..(W * H) as usize {
        let (x, y) = (i % W as usize, i / W as usize);
        if !stable[i] || excluded(x, y) {
            continue;
        }
        compared += 1;
        let ok = |v: &Vec<u8>| v[i * 4..i * 4 + 3] == a[i * 4..i * 4 + 3];
        if ok(&variants[0]) {
            exact += 1;
            explained += 1;
        } else if variants.iter().any(ok) {
            explained += 1;
        } else {
            unexplained.push((x, y));
        }
    }
    eprintln!(
        "compared {compared}: identical {exact} ({:.4}), identical under some tie resolution {explained} ({:.5}), unexplained {}",
        exact as f64 / compared as f64,
        explained as f64 / compared as f64,
        unexplained.len()
    );
    for (x, y) in unexplained.iter().take(12) {
        eprintln!("  unexplained at ({x}, {y})");
    }

    // Report what differs at the best camera.
    let cam = Camera {
        scroll_x: -252.0 + 0.01,
        ..camera_at(321.5 + 0.01)
    };
    let (list, _) = draw.build(&u.view, &u.art, &mut text, &cam, &clocks(0.0));
    world.upload(&u.art);
    let out = world.render(&list, &cam);
    let mut diff = vec![0u8; (W * H * 4) as usize];
    let mut count = 0usize;
    for i in 0..(W * H) as usize {
        let bad = stable[i] && out[i * 4..i * 4 + 3] != a[i * 4..i * 4 + 3];
        if bad {
            count += 1;
        }
        let px = if bad {
            [255, 0, 0, 255]
        } else {
            [out[i * 4], out[i * 4 + 1], out[i * 4 + 2], 255]
        };
        diff[i * 4..i * 4 + 4].copy_from_slice(&px);
    }
    let dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/drawlist-oracle");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("uponu-diff.png"),
        pa_render::encode_png(W, H, &diff).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("uponu-native.png"),
        pa_render::encode_png(W, H, &out).unwrap(),
    )
    .unwrap();
    eprintln!(
        "differing stable pixels: {count} of {}",
        stable.iter().filter(|s| **s).count()
    );
    assert!(
        fine.1 > 0.9,
        "the best camera matches {:.4} of the stable pixels",
        fine.1
    );
    assert!(
        exact as f64 / compared as f64 > 0.98,
        "static pixels identical at the exact camera: {exact} of {compared}"
    );
    assert!(
        unexplained.len() * 1000 < compared,
        "{} of {compared} pixels differ in a way no tie resolution explains",
        unexplained.len()
    );
}

/// The pixels two captures agree on, outside the given box, are compared elsewhere; here the box
/// itself: how many of its stable pixels equal the render under some tie resolution.
fn box_agreement(
    variants: &[Vec<u8>],
    a: &[u8],
    stable: &[bool],
    (x0, y0, x1, y1): (usize, usize, usize, usize),
) -> (usize, usize) {
    let (mut ok, mut total) = (0, 0);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y * W as usize + x;
            if !stable[i] {
                continue;
            }
            total += 1;
            if variants
                .iter()
                .any(|v| v[i * 4..i * 4 + 3] == a[i * 4..i * 4 + 3])
            {
                ok += 1;
            }
        }
    }
    (ok, total)
}

#[test]
fn render_27_the_player_in_the_capture_is_a_character_body_drawn_in_depth_order() {
    let u = load_world("inputs/layout-uponu.json");
    let mut view = u.view.clone();
    let mut text = text_system();
    let mut world = GpuWorld::new(W, H);
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    draw.set_texture_host(world.host());
    // The seven bundled sheets, registered as the loading phase does.
    let skins = json("inputs/characterSpritesLoaded.json");
    let mut templates = Vec::new();
    for (i, entry) in skins["characters"].as_array().unwrap().iter().enumerate() {
        let id = entry["id"].as_str().unwrap();
        let sheet = png(&format!("art/served/art/character/{id}.png"));
        let fr = &entry["data"]["artFrame"];
        u.art.register_sheet(
            id,
            sheet,
            fr["w"].as_u64().unwrap() as u32,
            fr["h"].as_u64().unwrap() as u32,
            None,
        );
        templates.push((
            id.to_owned(),
            pa_shared::templates::TemplateData::from_wire(&entry["data"]),
        ));
        assert!(i < 7);
    }
    view.templates.set_character_templates(templates);

    let (ia, ib) = (
        png("art/scenes/uponu-office.png"),
        png("art/scenes/uponu-office.b.png"),
    );
    let (a, b) = (ia.pixels, ib.pixels);
    let stable: Vec<bool> = (0..(W * H) as usize)
        .map(|i| a[i * 4..i * 4 + 4] == b[i * 4..i * 4 + 4])
        .collect();
    let region = (925, 350, 980, 420);
    let e = 0.01;
    let offsets = [(0.0, 0.0), (e, e), (-e, -e)];
    let mut best = (0usize, 0usize, String::new());
    for skin in 0..7 {
        for dir in [Direction::Left, Direction::Right] {
            for x in (600..=632).map(f64::from) {
                view.characters = pa_scene::Ordered::new();
                let mut c = character(1, x, 728.0, &format!("char_{skin}"));
                c.dir = dir;
                view.characters.insert(1, c);
                let variants: Vec<Vec<u8>> = offsets
                    .iter()
                    .map(|(ex, ey)| {
                        let cam = Camera {
                            scroll_x: -252.0 + ex,
                            scroll_y: 321.5 + ey,
                            ..camera_at(0.0)
                        };
                        let (list, _) = draw.build(&view, &u.art, &mut text, &cam, &clocks(0.0));
                        world.upload(&u.art);
                        world.render(&list, &cam)
                    })
                    .collect();
                let (ok, total) = box_agreement(&variants, &a, &stable, region);
                if ok > best.0 {
                    best = (ok, total, format!("char_{skin} {dir:?} x={x}"));
                }
            }
        }
    }
    eprintln!(
        "the player: best {} matches {} of {} pixels of its box",
        best.2, best.0, best.1
    );
    assert!(
        best.0 as f64 / best.1 as f64 > 0.99,
        "no skin, facing and position reproduces the player's box: best {} {}/{}",
        best.2,
        best.0,
        best.1
    );
}

#[test]
fn render_31_two_agents_typing_at_their_desks_are_drawn_six_pixels_low_between_the_furniture() {
    let u = load_world("inputs/layout-uponu.json");
    let mut view = u.view.clone();
    let mut text = text_system();
    let mut world = GpuWorld::new(W, H);
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    draw.set_texture_host(world.host());
    let skins = json("inputs/characterSpritesLoaded.json");
    let mut templates = Vec::new();
    for entry in skins["characters"].as_array().unwrap() {
        let id = entry["id"].as_str().unwrap();
        let fr = &entry["data"]["artFrame"];
        u.art.register_sheet(
            id,
            png(&format!("art/served/art/character/{id}.png")),
            fr["w"].as_u64().unwrap() as u32,
            fr["h"].as_u64().unwrap() as u32,
            None,
        );
        templates.push((
            id.to_owned(),
            pa_shared::templates::TemplateData::from_wire(&entry["data"]),
        ));
    }
    view.templates.set_character_templates(templates);
    let (ia, ib) = (
        png("art/scenes/uponu-office.png"),
        png("art/scenes/uponu-office.b.png"),
    );
    let (a, b) = (ia.pixels, ib.pixels);
    let stable: Vec<bool> = (0..(W * H) as usize)
        .map(|i| a[i * 4..i * 4 + 4] == b[i * 4..i * 4 + 4])
        .collect();
    let e = 0.01;
    let offsets = [(0.0, 0.0), (e, e), (-e, -e), (e, -e), (-e, e)];
    // Two desks, two seats: (312, 520) and (376, 520), the figure's feet 6 px lower while typing.
    for (n, (x, region)) in [
        (312.0, (472usize, 74usize, 520usize, 110usize)),
        (376.0, (568, 74, 616, 110)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut best = (0usize, 0usize, String::new());
        for skin in 0..7 {
            for dir in [Direction::Up] {
                for (frame, y) in (0..2).flat_map(|f| (526..=548).map(move |y| (f, f64::from(y)))) {
                    view.characters = pa_scene::Ordered::new();
                    let mut c = character(1, x, y, &format!("char_{skin}"));
                    c.dir = dir;
                    c.state = Some(CharacterState::Type);
                    c.pose = CharacterPose::Typing;
                    c.clock.frame = frame;
                    view.characters.insert(1, c);
                    let variants: Vec<Vec<u8>> = offsets
                        .iter()
                        .map(|(ex, ey)| {
                            let cam = Camera {
                                scroll_x: -252.0 + ex,
                                scroll_y: 321.5 + ey,
                                ..camera_at(0.0)
                            };
                            let (list, _) =
                                draw.build(&view, &u.art, &mut text, &cam, &clocks(0.0));
                            world.upload(&u.art);
                            world.render(&list, &cam)
                        })
                        .collect();
                    let (ok, total) = box_agreement(&variants, &a, &stable, region);
                    if ok > best.0 {
                        best = (
                            ok,
                            total,
                            format!("char_{skin} {dir:?} frame {frame} y={y}"),
                        );
                    }
                }
            }
        }
        eprintln!(
            "agent {n}: best {} matches {} of {}",
            best.2, best.0, best.1
        );
        assert!(
            best.0 as f64 / best.1 as f64 > 0.985,
            "agent {n}: {} {}/{}",
            best.2,
            best.0,
            best.1
        );
    }
}
