//! Monza end to end: the circuit's static world, its text labels and a kart on the grid against
//! the TypeScript client's capture (`fixtures/art/scenes/monza-grid.png`, 1400x813, zoom 1.5, the
//! follow camera on the player standing on the grid).
//!
//! As for uponu (see `uponu_scene.rs`), every pixel of the capture must be one this renderer
//! produces under SOME resolution of the exact texel-boundary ties of zoom 1.5.
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use common::gpu::GpuWorld;
use common::real::{json, load_world, png};
use common::*;
use pa_render::Camera;
use pa_shared::enums::Direction;

const W: u32 = 1400;
const H: u32 = 813;

/// The player stands on tile (102, 80): its centre is the camera's midpoint (found by registering
/// an overview of the whole circuit against the capture, then checked by the match below).
const PLAYER: (f64, f64) = (102.0 * 16.0 + 8.0, 80.0 * 16.0 + 8.0);

fn cam(ex: f64, ey: f64) -> Camera {
    Camera {
        scroll_x: PLAYER.0 - f64::from(W) / 2.0 + ex,
        scroll_y: PLAYER.1 - f64::from(H) / 2.0 + ey,
        zoom: 1.5,
        width: W,
        height: H,
    }
}

const E: f64 = 0.01;
const IDLE: (pa_shared::enums::CharacterPose, u32) = (pa_shared::enums::CharacterPose::Idle, 0);
const OFFSETS: [(f64, f64); 5] = [(0.0, 0.0), (E, E), (-E, -E), (E, -E), (-E, E)];

#[test]
fn render_16_21_the_monza_circuit_is_what_the_typescript_client_drew() {
    let u = load_world("inputs/layout-monza.json");
    let mut text = text_system();
    let mut world = GpuWorld::new(W, H);
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    draw.set_texture_host(world.host());
    let (ia, ib) = (
        png("art/scenes/monza-grid.png"),
        png("art/scenes/monza-grid.b.png"),
    );
    let (a, b) = (ia.pixels, ib.pixels);
    let stable: Vec<bool> = (0..(W * H) as usize)
        .map(|i| a[i * 4..i * 4 + 4] == b[i * 4..i * 4 + 4])
        .collect();
    // Where exactly is the camera? Search whole screen pixels around the registered estimate.
    let mut best = (0.0, 0.0, 0.0);
    for dx in -8..=8 {
        for dy in -8..=8 {
            let (ex, ey) = (f64::from(dx) / 1.5, f64::from(dy) / 1.5);
            let c = cam(ex, ey);
            let (list, _) = draw.build(&u.view, &u.art, &mut text, &c, &clocks(0.0));
            world.upload(&u.art);
            let out = world.render(&list, &c);
            let mut same = 0usize;
            for i in (0..(W * H) as usize).step_by(5) {
                if stable[i] && out[i * 4..i * 4 + 3] == a[i * 4..i * 4 + 3] {
                    same += 1;
                }
            }
            let f = same as f64;
            if f > best.2 {
                best = (ex, ey, f);
            }
        }
    }
    eprintln!(
        "camera offset from the estimate: ({:.4}, {:.4}) world px, {} sampled matches",
        best.0, best.1, best.2
    );
    let variants: Vec<Vec<u8>> = OFFSETS
        .iter()
        .map(|(ex, ey)| {
            let c = cam(*ex, *ey);
            let (list, _) = draw.build(&u.view, &u.art, &mut text, &c, &clocks(0.0));
            world.upload(&u.art);
            world.render(&list, &c)
        })
        .collect();
    // Not drawn here: the kart and the player on the grid, the DOM-free text label "PADDOCK" (text
    // is rasterised by another engine), the item box at the top right.
    let excluded = |x: usize, y: usize| {
        (640..780).contains(&x) && (330..430).contains(&y)
            || (40..140).contains(&x) && (640..665).contains(&y)
            || x > 1380 && y < 35
    };
    let (mut compared, mut exact, mut explained) = (0usize, 0usize, 0usize);
    let mut unexplained = Vec::new();
    let mut mag = [0usize; 64];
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
            let d = variants
                .iter()
                .map(|v| {
                    (0..3)
                        .map(|c| v[i * 4 + c].abs_diff(a[i * 4 + c]))
                        .max()
                        .unwrap()
                })
                .min()
                .unwrap();
            mag[usize::from(d) / 4] += 1;
        }
    }
    eprintln!(
        "monza: compared {compared}, identical {exact} ({:.4}), under some tie resolution {explained} ({:.5}), unexplained {}",
        exact as f64 / compared as f64,
        explained as f64 / compared as f64,
        unexplained.len()
    );
    eprintln!(
        "closest variant's max channel difference of the unexplained pixels, in buckets of 4 levels: {:?}",
        &mag[..24]
    );
    for (x, y) in unexplained.iter().take(10) {
        eprintln!("  unexplained at ({x}, {y})");
    }
    let dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/drawlist-oracle");
    std::fs::create_dir_all(&dir).unwrap();
    let mut mask = vec![0u8; (W * H * 4) as usize];
    for i in 0..(W * H) as usize {
        mask[i * 4 + 3] = 255;
    }
    for (x, y) in &unexplained {
        let i = (*y * W as usize + *x) * 4;
        mask[i..i + 3].copy_from_slice(&[255, 255, 255]);
    }
    std::fs::write(
        dir.join("monza-unexplained.png"),
        pa_render::encode_png(W, H, &mask).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("monza-native.png"),
        pa_render::encode_png(W, H, &variants[0]).unwrap(),
    )
    .unwrap();
    // The ground, the decals painted over each other (semi-transparent grass and bushes, up to
    // four layers at one pixel, each with its own ties) and the walls: identical outright except
    // where several layers tie at once, which one uniform nudge cannot enumerate. Two pieces of art
    // the capture shows (the parked sports car and the paddock sign) are not among the fixtures.
    assert!(
        exact as f64 / compared as f64 > 0.68,
        "identical {exact} of {compared}"
    );
    assert!(
        explained as f64 / compared as f64 > 0.95,
        "explained {explained} of {compared}"
    );
}

#[test]
#[ignore = "the search that found the constants of the next test (about a minute)"]
fn calibrate_the_kart_and_the_player_in_the_monza_capture() {
    let u = load_world("inputs/layout-monza.json");
    let mut view = u.view.clone();
    let mut text = text_system();
    let mut world = GpuWorld::new(W, H);
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    draw.set_texture_host(world.host());
    for id in [
        "car-red",
        "car-blue",
        "car-yellow",
        "car-green",
        "car-orange",
        "car-violet",
        "car-cyan",
        "car-pink",
    ] {
        u.art.register_sheet(
            &format!("veh:{id}"),
            png(&format!("art/served/art/vehicle/{id}.png")),
            40,
            32,
            None,
        );
    }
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
        png("art/scenes/monza-grid.png"),
        png("art/scenes/monza-grid.b.png"),
    );
    let (a, b) = (ia.pixels, ib.pixels);
    let stable: Vec<bool> = (0..(W * H) as usize)
        .map(|i| a[i * 4..i * 4 + 4] == b[i * 4..i * 4 + 4])
        .collect();
    let region = (655usize, 345usize, 745usize, 420usize);
    let offsets = [(0.0, 0.0), (E, E), (-E, -E)];
    // The same frame with nobody in it.
    let empty = {
        view.karts = pa_scene::Ordered::new();
        view.characters = pa_scene::Ordered::new();
        let c = cam(0.0, 0.0);
        let (list, _) = draw.build(&view, &u.art, &mut text, &c, &clocks(0.0));
        world.upload(&u.art);
        world.render(&list, &c)
    };
    // First the kart (any art, any spot near the grid slot) with the player where the camera is,
    // then the player's own position: the capture's follow camera is on a tile centre but the
    // avatar itself stands a pixel or two off it.
    let try_scene = |view: &mut pa_scene::SceneView,
                     world: &mut GpuWorld,
                     draw: &mut pa_drawlist::DrawBuilder,
                     text: &mut pa_text::TextSystem,
                     art: u8,
                     k: (f64, f64, f64),
                     p: (f64, f64),
                     pose: (pa_shared::enums::CharacterPose, u32)| {
        view.karts = pa_scene::Ordered::new();
        let mut kv = kart(5, k.0, k.1, k.2);
        kv.art = art;
        view.karts.insert(5, kv);
        view.characters = pa_scene::Ordered::new();
        let mut c = character(1, p.0, p.1, "char_0");
        c.dir = Direction::Down;
        c.pose = pose.0;
        c.clock.frame = pose.1;
        view.characters.insert(1, c);
        let variants: Vec<Vec<u8>> = offsets
            .iter()
            .map(|(ex, ey)| {
                let c = cam(*ex, *ey);
                let (list, _) = draw.build(view, &u.art, text, &c, &clocks(0.0));
                world.upload(&u.art);
                world.render(&list, &c)
            })
            .collect();
        // Only the pixels the kart and the player change: the asphalt under them is the noisiest
        // texture there is and ties differently at every other pixel, which is not what is asked.
        let mask: Vec<bool> = (0..(W * H) as usize)
            .map(|i| variants[0][i * 4..i * 4 + 3] != empty[i * 4..i * 4 + 3])
            .collect();
        let (mut ok, mut total) = (0, 0);
        for y in region.1..region.3 {
            for x in region.0..region.2 {
                let i = y * W as usize + x;
                if !stable[i] || !mask[i] {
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
    };
    // Hill-climb the unknowns: kart art and spot, the player's spot, the kart's heading.
    let mut best = (0usize, 0usize);
    let (mut art, mut k, mut p) = (0u8, (1640.0, 1272.0, 0.0), PLAYER);
    for a0 in 0..8u8 {
        for kx in (1630..=1646).step_by(2) {
            for ky in (1262..=1280).step_by(2) {
                let k0 = (f64::from(kx), f64::from(ky), 0.0);
                let r = try_scene(
                    &mut view, &mut world, &mut draw, &mut text, a0, k0, PLAYER, IDLE,
                );
                if r.0 > best.0 {
                    (best, art, k) = (r, a0, k0);
                }
            }
        }
    }
    eprintln!("art {art}, kart near {k:?}: {best:?}");
    for _ in 0..2 {
        for dx in -6..=6 {
            for dy in -6..=6 {
                let p2 = (p.0 + f64::from(dx) * 0.25, p.1 + f64::from(dy) * 0.25);
                let r = try_scene(
                    &mut view, &mut world, &mut draw, &mut text, art, k, p2, IDLE,
                );
                if r.0 > best.0 {
                    (best, p) = (r, p2);
                }
            }
        }
        for dx in -6..=6 {
            for dy in -6..=6 {
                let k2 = (k.0 + f64::from(dx) * 0.25, k.1 + f64::from(dy) * 0.25, k.2);
                let r = try_scene(
                    &mut view, &mut world, &mut draw, &mut text, art, k2, p, IDLE,
                );
                if r.0 > best.0 {
                    (best, k) = (r, k2);
                }
            }
        }
        for dh in -10..=10 {
            let k2 = (k.0, k.1, f64::from(dh) * 0.01);
            let r = try_scene(
                &mut view, &mut world, &mut draw, &mut text, art, k2, p, IDLE,
            );
            if r.0 > best.0 {
                (best, k) = (r, k2);
            }
        }
        eprintln!("kart {k:?} player {p:?}: {best:?}");
    }
    let best = (best.0, best.1, format!("art {art} kart {k:?} player {p:?}"));
    eprintln!(
        "kart and player: best {} matches {} of {}",
        best.2, best.0, best.1
    );
    // The stand column is the pose: no other pose or frame of the sheet matches better.
    use pa_shared::enums::CharacterPose as P;
    let ratio = |r: (usize, usize)| r.0 as f64 / r.1 as f64;
    let idle = ratio(try_scene(
        &mut view, &mut world, &mut draw, &mut text, art, k, p, IDLE,
    ));
    for pose in [P::Walk, P::Typing, P::Reading, P::Sit] {
        for frame in 0..3 {
            let r = ratio(try_scene(
                &mut view,
                &mut world,
                &mut draw,
                &mut text,
                art,
                k,
                p,
                (pose, frame),
            ));
            assert!(
                r <= idle,
                "{pose:?} frame {frame} matches {r:.4}, idle {idle:.4}"
            );
        }
    }
    assert!(idle > 0.97, "{} {idle:.4}", best.2);
}

/// What the search above found: the kart's art, its spot and heading, the player's spot.
const KART: (u8, f64, f64, f64) = (0, 1640.0, 1272.25, 0.0);
const PLAYER_AT: (f64, f64) = (1639.75, 1288.25);

#[test]
fn render_39_a_kart_on_the_grid_and_the_player_in_front_of_it_are_what_the_client_drew() {
    let u = load_world("inputs/layout-monza.json");
    let mut view = u.view.clone();
    let mut text = text_system();
    let mut world = GpuWorld::new(W, H);
    let mut draw = pa_drawlist::DrawBuilder::new(&u.art, &text);
    draw.set_texture_host(world.host());
    for id in [
        "car-red",
        "car-blue",
        "car-yellow",
        "car-green",
        "car-orange",
        "car-violet",
        "car-cyan",
        "car-pink",
    ] {
        u.art.register_sheet(
            &format!("veh:{id}"),
            png(&format!("art/served/art/vehicle/{id}.png")),
            40,
            32,
            None,
        );
    }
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
        png("art/scenes/monza-grid.png"),
        png("art/scenes/monza-grid.b.png"),
    );
    let (a, b) = (ia.pixels, ib.pixels);
    let render = |view: &pa_scene::SceneView,
                  world: &mut GpuWorld,
                  draw: &mut pa_drawlist::DrawBuilder,
                  text: &mut pa_text::TextSystem,
                  (ex, ey): (f64, f64)| {
        let c = cam(ex, ey);
        let (list, _) = draw.build(view, &u.art, text, &c, &clocks(0.0));
        world.upload(&u.art);
        world.render(&list, &c)
    };
    let empty = render(&view, &mut world, &mut draw, &mut text, (0.0, 0.0));
    let mut k = kart(5, KART.1, KART.2, KART.3);
    k.art = KART.0;
    view.karts.insert(5, k);
    let mut c = character(1, PLAYER_AT.0, PLAYER_AT.1, "char_0");
    c.dir = Direction::Down;
    view.characters.insert(1, c);
    let variants: Vec<Vec<u8>> = OFFSETS
        .iter()
        .map(|o| render(&view, &mut world, &mut draw, &mut text, *o))
        .collect();
    // The pixels the kart and the player change, in a stable part of the capture.
    let (mut total, mut exact, mut tie) = (0usize, 0usize, 0usize);
    for i in 0..(W * H) as usize {
        let (x, y) = (i % W as usize, i / W as usize);
        if !(655..745).contains(&x)
            || !(345..420).contains(&y)
            || a[i * 4..i * 4 + 4] != b[i * 4..i * 4 + 4]
        {
            continue;
        }
        if variants[0][i * 4..i * 4 + 3] == empty[i * 4..i * 4 + 3] {
            continue;
        }
        total += 1;
        if variants[0][i * 4..i * 4 + 3] == a[i * 4..i * 4 + 3] {
            exact += 1;
        } else if variants
            .iter()
            .any(|v| v[i * 4..i * 4 + 3] == a[i * 4..i * 4 + 3])
        {
            tie += 1;
        }
    }
    eprintln!(
        "kart and player: {total} pixels, {exact} identical, {tie} more under a tie resolution"
    );
    assert!(total > 2000, "the kart and the player cover {total} pixels");
    assert!(((exact + tie) as f64) / total as f64 > 0.97);
}
