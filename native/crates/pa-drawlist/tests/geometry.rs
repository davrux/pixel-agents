//! The geometry oracle (render.md 8.3): the quads the TypeScript client hands to its WebGL batch for a scene,
//! a camera and a clock (`oracle/capture-geometry.mjs`, committed under `tests/fixtures/geometry`), against
//! the quads this crate's draw list and pa-render's sort, snap and cull produce for the same inputs.
//!
//! What is compared, per quad: which picture (the content of its rectangle, not where an atlas put it), the
//! four screen corners after the camera and `roundPixels`, mirroring, tint and alpha bytes. Per run of equal
//! depth: in order, except where something moves (a kart, a pawn, an effect), which compares as a set
//! because Phaser's order inside such a run is history (DEV-23).
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use std::sync::{Arc, Mutex};

use common::geometry::{Capture, compare, load, to_quad};
use common::gpu::GpuWorld;
use common::real::load_world;
use common::{Atlas, HostLog, clocks};
use pa_drawlist::TextureHost;
use pa_render::{Camera, Sampling, TextureId};

/// A texture host that creates the GPU texture and remembers the pixels, so a quad's picture can be named.
struct Both {
    gpu: Box<dyn TextureHost>,
    log: Arc<Mutex<HostLog>>,
}

impl TextureHost for Both {
    fn create(&mut self, w: u32, h: u32, rgba: &[u8], sampling: Sampling) -> Option<TextureId> {
        let id = self.gpu.create(w, h, rgba, sampling)?;
        let mut g = self.log.lock().unwrap();
        g.created.push((id, w, h, sampling));
        g.pixels.push(rgba.to_vec());
        Some(id)
    }
    fn remove(&mut self, id: TextureId) {
        self.gpu.remove(id);
        self.log.lock().unwrap().removed.push(id);
    }
}

fn layout_file(zone: &str) -> String {
    format!("inputs/layout-{zone}.json")
}

/// Runs every capture of one scene file and returns (name, report) per capture.
fn run_scene(name: &str, pos_tol: f64) -> Vec<(String, common::geometry::Report)> {
    run_scene_with(
        name,
        pos_tol,
        (
            common::geometry::TEXT_CENTRE_TOL,
            common::geometry::TEXT_SIZE_TOL,
        ),
    )
}

fn run_scene_with(
    name: &str,
    pos_tol: f64,
    text_tol: (f64, f64),
) -> Vec<(String, common::geometry::Report)> {
    let doc = load(name);
    let w = load_world(&layout_file(&doc.zone));
    let mut text = common::text_system();
    let mut gpu = GpuWorld::new(1400, 812);
    let log = Arc::new(Mutex::new(HostLog::default()));
    let mut draw = pa_drawlist::DrawBuilder::new(&w.art, &text);
    draw.set_texture_host(Box::new(Both {
        gpu: gpu.host(),
        log: log.clone(),
    }));
    let mut atlas = Atlas::default();
    let mut out = Vec::new();
    // A television the page was given a picture for: the same PNG, the same glass, delivered before the first
    // frame that draws it (the page's first draw was at the clock the scene names).
    let tv = Arc::new(Mutex::new(pa_assets::TvPictures::default()));
    let mut tv_view = None;
    if !doc.tv.is_null() {
        draw.set_tv_source(Box::new(tv.clone()));
        let t = &doc.tv["target"];
        let n = |k: &str| t[k].as_f64().unwrap();
        let spec = &doc.tv["spec"];
        tv_view = Some(pa_scene::TvView {
            key: t["key"].as_str().unwrap().to_owned(),
            src: spec["src"].as_str().unwrap().to_owned(),
            frame_w: spec["frameW"].as_u64().unwrap() as u32,
            frame_h: spec["frameH"].as_u64().unwrap() as u32,
            delays: spec["delays"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d.as_u64().unwrap() as u32)
                .collect(),
            target: Some(pa_scene::TvTarget {
                key: t["key"].as_str().unwrap().to_owned(),
                x: n("x"),
                y: n("y"),
                w: n("w"),
                h: n("h"),
                depth: n("depth"),
            }),
        });
    }
    let mut template_view = w.view.clone();
    common::script::register_pawn_art(&w.art, &mut template_view);
    if !doc.layout.is_null() {
        // The page was given another map: parse it as a `layoutLoaded` would be.
        let layout = pa_shared::layout::accept_layout(&doc.layout)
            .expect("the synthetic layout is version 3");
        template_view.layout = Some(layout);
        template_view.layout_generation += 1;
    }
    let mut tv_started = tv_view.is_none();
    for cap in &doc.captures {
        let mut view = template_view.clone();
        common::script::apply(&mut view, &doc.script);
        if let Some(t) = &tv_view {
            view.tvs = vec![t.clone()];
            if !tv_started {
                // First build asks for the picture; once it is delivered the next one draws it, and the
                // clock the television counts from is that one (the page's `scene.time.now` then).
                let cam = Camera {
                    scroll_x: 0.0,
                    scroll_y: 0.0,
                    zoom: 1.5,
                    width: 1400,
                    height: 812,
                };
                let _ = draw.build(
                    &view,
                    &w.art,
                    &mut text,
                    &cam,
                    &clocks(doc.tv["start"].as_f64().unwrap()),
                );
                let png = common::geometry::b64(doc.tv["png"].as_str().unwrap());
                let img = pa_media::png::decode_png(
                    &png,
                    pa_media::png::DecodeOpts {
                        premultiply_quantise: false,
                    },
                )
                .unwrap();
                assert!(tv.lock().unwrap().deliver(&t.src, Ok(img)));
                let _ = draw.build(
                    &view,
                    &w.art,
                    &mut text,
                    &cam,
                    &clocks(doc.tv["start"].as_f64().unwrap()),
                );
                tv_started = true;
            }
        }
        // The ON set the page had at that frame (a seated agent's monitor, a clicked piece).
        let on: std::collections::HashSet<String> = cap.raw["on"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_u64())
                    .filter_map(|i| view.layout.as_ref()?.furniture.get(i as usize))
                    .map(|f| f.uid.clone())
                    .collect()
            })
            .unwrap_or_default();
        if let (Some(l), Some(c)) = (&view.layout, &view.catalog)
            && let Some(b) = pa_shared::layout::rebuild_furniture(l, c, &on)
        {
            view.placements = b.placements;
            view.furniture = b.instances;
        }
        out.push((
            cap.name.clone(),
            one(
                &mut draw,
                &mut gpu,
                &mut atlas,
                &log,
                &w.art,
                &mut text,
                &view,
                cap,
                pos_tol,
                !doc.layout.is_null(),
                text_tol,
            ),
        ));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn one(
    draw: &mut pa_drawlist::DrawBuilder,
    gpu: &mut GpuWorld,
    atlas: &mut Atlas,
    log: &Arc<Mutex<HostLog>>,
    art: &pa_assets::ArtStore,
    text: &mut pa_text::TextSystem,
    view: &pa_scene::SceneView,
    cap: &Capture,
    pos_tol: f64,
    sets_only: bool,
    text_tol: (f64, f64),
) -> common::geometry::Report {
    let cam = Camera {
        scroll_x: cap.scroll.0,
        scroll_y: cap.scroll.1,
        zoom: cap.zoom,
        width: cap.size.0,
        height: cap.size.1,
    };
    // Settle like the capture: two frames, then the one that counts.
    let mut list = pa_render::DisplayList::default();
    let times = if cap.settle {
        vec![cap.now - 32.0, cap.now - 16.0, cap.now]
    } else {
        vec![cap.now, cap.now]
    };
    for t in times {
        list = draw.build(view, art, text, &cam, &clocks(t)).0;
        let ups = art.take_uploads();
        atlas.apply(ups.clone());
        gpu.apply_uploads(ups);
    }
    gpu.renderer.set_cull_enabled(!cap.cull_off);
    gpu.renderer.set_capture(true);
    let _ = gpu.render(&list, &cam);
    let quads = gpu.renderer.capture_geometry();
    let host = log.lock().unwrap();
    let rs: Vec<_> = quads.iter().map(|q| to_quad(q, atlas, &host)).collect();
    if let Ok(want) = std::env::var("PA_DUMP")
        && want == cap.name
    {
        let line = |q: &common::geometry::Quad| {
            format!(
                "{:.2?} {} fx{} fy{} a{} {:?} d{}",
                q.q, q.sig, q.fx, q.fy, q.alpha, q.tint, q.depth
            )
        };
        for q in &cap.quads {
            eprintln!("TS {} {}", q.who, line(q));
        }
        for q in &rs {
            eprintln!("RS {} {}", q.who, line(q));
        }
    }
    compare(&cap.quads, &rs, pos_tol, sets_only, text_tol)
}

fn report(rows: &[(String, common::geometry::Report)]) -> usize {
    let mut bad = 0;
    for (name, r) in rows {
        eprintln!(
            "{name}: TS {} RS {} mismatches {} (half-pixel snaps {})",
            r.ts, r.rs, r.mismatches, r.snap_known
        );
        for l in &r.first {
            eprintln!("    {l}");
        }
        bad += r.mismatches;
    }
    bad
}

macro_rules! scene_test {
    ($fn:ident, $scene:literal, $tol:expr) => {
        #[test]
        fn $fn() {
            let rows = run_scene($scene, $tol);
            assert_eq!(
                report(&rows),
                0,
                "{} differs from the TypeScript capture",
                $scene
            );
        }
    };
}

scene_test!(render_16_25_uponu_static_geometry, "uponu-static", 0.011);
/// The half-pixel snap the web client applies when zoom times a piece's own scale is exactly 1. The synthetic map
/// has one resized piece (a 32 px monitor drawn at 16 px) that meets it at zoom 2, and no other scene has any.
#[test]
fn render_07_a_scaled_piece_snaps_when_zoom_times_scale_is_one_the_one_known_pa_render_gap() {
    let rows = run_scene("uponu-synthetic", 0.011);
    assert_eq!(report(&rows), 0);
    // Only where the camera puts that piece's edges on a half pixel, and never at zoom 1 or 1.5.
    let mut at_zoom_2 = 0;
    for (name, r) in &rows {
        assert!(r.snap_known <= 1, "{name}: at most the 16 px monitor");
        if name.starts_with("z2-") {
            at_zoom_2 += r.snap_known;
        } else {
            assert_eq!(r.snap_known, 0, "{name}: no half-pixel snap outside zoom 2");
        }
    }
    assert!(
        at_zoom_2 >= 1,
        "the gap this test documents is still there: if pa-render now snaps it, delete the allowance"
    );
    for scene in [
        "uponu-static",
        "monza-static",
        "raceway-static",
        "uponu-poses",
        "uponu-pets",
        "uponu-warps",
        "monza-karts",
    ] {
        for (name, r) in run_scene(scene, 0.011) {
            assert_eq!(r.snap_known, 0, "{scene}/{name}");
        }
    }
}
scene_test!(
    render_45_television_wide_picture_geometry,
    "uponu-tv-wide",
    0.011
);
scene_test!(
    render_45_television_square_picture_geometry,
    "uponu-tv-square",
    0.011
);
scene_test!(render_27_pose_grid_geometry, "uponu-poses", 0.011);
scene_test!(
    render_33_38_markers_and_bubbles_geometry,
    "uponu-markers",
    0.011
);
scene_test!(render_28_pets_geometry, "uponu-pets", 0.011);
scene_test!(render_31_36_scuffles_geometry, "uponu-scuffles", 0.011);
scene_test!(render_34_35_warps_geometry, "uponu-warps", 0.011);
scene_test!(render_16_21_monza_static_geometry, "monza-static", 0.011);
scene_test!(render_39_42_karts_geometry, "monza-karts", 0.011);
scene_test!(render_16_raceway_static_geometry, "raceway-static", 0.011);

/// Labels in the three families with no bundled font: Chromium resolves `monospace`, `sans-serif` and `serif` to
/// whatever fonts the machine has, and this test's text system has only the pixel font, so how wide and tall the
/// string is cannot be compared. What the font cannot change is the anchor: a label is anchored at its bottom
/// centre, so the middle of the bottom edge of every unturned label must be where the TypeScript client put it
/// (DEV-DRAWLIST-9).
#[test]
fn render_21_labels_in_system_font_families_hang_from_the_same_anchor() {
    let doc = load("uponu-label-families");
    let w = load_world(&layout_file(&doc.zone));
    let mut text = common::text_system();
    let mut gpu = GpuWorld::new(1400, 812);
    let log = Arc::new(Mutex::new(HostLog::default()));
    let mut draw = pa_drawlist::DrawBuilder::new(&w.art, &text);
    draw.set_texture_host(Box::new(Both {
        gpu: gpu.host(),
        log: log.clone(),
    }));
    let mut atlas = Atlas::default();
    let mut view = w.view.clone();
    view.layout = Some(pa_shared::layout::accept_layout(&doc.layout).unwrap());
    view.layout_generation += 1;
    let mut checked = 0;
    for cap in &doc.captures {
        let cam = Camera {
            scroll_x: cap.scroll.0,
            scroll_y: cap.scroll.1,
            zoom: cap.zoom,
            width: cap.size.0,
            height: cap.size.1,
        };
        let mut list = pa_render::DisplayList::default();
        for t in [cap.now - 32.0, cap.now - 16.0, cap.now] {
            list = draw.build(&view, &w.art, &mut text, &cam, &clocks(t)).0;
            let ups = w.art.take_uploads();
            atlas.apply(ups.clone());
            gpu.apply_uploads(ups);
        }
        gpu.renderer.set_capture(true);
        let _ = gpu.render(&list, &cam);
        let host = log.lock().unwrap();
        let rs: Vec<_> = gpu
            .renderer
            .capture_geometry()
            .iter()
            .map(|q| common::geometry::to_quad(q, &atlas, &host))
            .collect();
        let anchor = |q: &common::geometry::Quad| ((q.q[0] + q.q[2]) / 2.0, q.q[5]);
        let axis_aligned = |q: &common::geometry::Quad| q.q[1] == q.q[3] && q.q[0] == q.q[6];
        for t in cap.quads.iter().filter(|q| q.text && axis_aligned(q)) {
            let (tx, ty) = anchor(t);
            let best = rs
                .iter()
                .filter(|q| q.text && axis_aligned(q))
                .map(|q| {
                    let (x, y) = anchor(q);
                    (x - tx).abs().max((y - ty).abs())
                })
                .fold(f64::MAX, f64::min);
            assert!(
                best <= 1.0,
                "{}: a label anchored at ({tx:.1}, {ty:.1}) has no partner within a pixel ({best:.1})",
                cap.name
            );
            checked += 1;
        }
    }
    assert!(checked >= 9, "three families at three zooms: {checked}");
}

// ---- pixels ---------------------------------------------------------------------------------------------------------

/// The TypeScript client's own screenshots (`--disable-gpu`, SwiftShader, 1400x812, DOM chrome hidden) against this
/// renderer's offscreen pixels for the same camera, clock and scene.
///
/// Compared: every pixel outside the boxes of strings and markers (their rasters are Skia's against swash's).
/// Exact at integer zoom, where no texel boundary sits on a pixel centre; at zoom 1.5 half of them do and which
/// neighbour the rasteriser then samples is a float tie (DEV-DRAWLIST-6), so there the bound is the measured one.
fn pixel_report(scene: &str, shot: &str) -> (usize, usize, f64) {
    let doc = load(scene);
    let w = load_world(&layout_file(&doc.zone));
    let mut text = common::text_system();
    let mut gpu = GpuWorld::new(1400, 812);
    let log = Arc::new(Mutex::new(HostLog::default()));
    let mut draw = pa_drawlist::DrawBuilder::new(&w.art, &text);
    draw.set_texture_host(Box::new(Both {
        gpu: gpu.host(),
        log: log.clone(),
    }));
    let mut atlas = Atlas::default();
    let mut view = w.view.clone();
    common::script::register_pawn_art(&w.art, &mut view);
    if !doc.layout.is_null() {
        view.layout = Some(pa_shared::layout::accept_layout(&doc.layout).unwrap());
        view.layout_generation += 1;
    }
    let mut diffs = (0usize, 0usize, 0.0f64);
    for cap in doc.captures.iter().filter(|c| c.name == shot) {
        common::script::apply(&mut view, &doc.script);
        let on: std::collections::HashSet<String> = cap.raw["on"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_u64())
                    .filter_map(|i| view.layout.as_ref()?.furniture.get(i as usize))
                    .map(|f| f.uid.clone())
                    .collect()
            })
            .unwrap_or_default();
        if let (Some(l), Some(c)) = (&view.layout, &view.catalog)
            && let Some(b) = pa_shared::layout::rebuild_furniture(l, c, &on)
        {
            view.placements = b.placements;
            view.furniture = b.instances;
        }
        let cam = Camera {
            scroll_x: cap.scroll.0,
            scroll_y: cap.scroll.1,
            zoom: cap.zoom,
            width: cap.size.0,
            height: cap.size.1,
        };
        let mut list = pa_render::DisplayList::default();
        for t in [cap.now - 32.0, cap.now - 16.0, cap.now] {
            list = draw.build(&view, &w.art, &mut text, &cam, &clocks(t)).0;
            let ups = w.art.take_uploads();
            atlas.apply(ups.clone());
            gpu.apply_uploads(ups);
        }
        gpu.renderer.set_capture(true);
        gpu.renderer.set_cull_enabled(true);
        let ours = gpu.render(&list, &cam);
        let rs: Vec<_> = {
            let host = log.lock().unwrap();
            gpu.renderer
                .capture_geometry()
                .iter()
                .map(|q| common::geometry::to_quad(q, &atlas, &host))
                .collect()
        };
        let file = cap.raw["png"].as_str().expect("this shot has a screenshot");
        let theirs = common::real::png_at(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/geometry")
                .join(file),
        );
        assert_eq!((theirs.width, theirs.height), (1400, 812));
        let bbox = |q: &common::geometry::Quad| {
            let xs = [q.q[0], q.q[2], q.q[4], q.q[6]];
            let ys = [q.q[1], q.q[3], q.q[5], q.q[7]];
            (
                xs.iter().cloned().fold(f64::MAX, f64::min),
                ys.iter().cloned().fold(f64::MAX, f64::min),
                xs.iter().cloned().fold(f64::MIN, f64::max),
                ys.iter().cloned().fold(f64::MIN, f64::max),
            )
        };
        let mut mask = vec![false; 1400 * 812];
        let mut mark = |x0: f64, y0: f64, x1: f64, y1: f64, m: f64| {
            for y in ((y0 - m).max(0.0) as usize)..((y1 + m).min(811.0) as usize + 1) {
                for x in ((x0 - m).max(0.0) as usize)..((x1 + m).min(1399.0) as usize + 1) {
                    mask[y * 1400 + x] = true;
                }
            }
        };
        // Strings and markers: their rasters are Skia's against swash's.
        for q in cap.quads.iter().filter(|q| q.text || q.marker) {
            let (x0, y0, x1, y1) = bbox(q);
            mark(x0, y0, x1, y1, 3.0);
        }
        // Where two different KINDS of thing at one depth overlap: the order is whatever Phaser's display list
        // held, a history we do not keep (DEV-23); here it is kind, then id.
        let mut i = 0;
        while i < rs.len() {
            let mut j = i + 1;
            while j < rs.len() && (rs[j].depth - rs[i].depth).abs() < 1e-9 {
                j += 1;
            }
            for a in i..j {
                for b in a + 1..j {
                    if rs[a].kind == rs[b].kind {
                        continue;
                    }
                    let (p, q) = (bbox(&rs[a]), bbox(&rs[b]));
                    let (x0, y0, x1, y1) = (p.0.max(q.0), p.1.max(q.1), p.2.min(q.2), p.3.min(q.3));
                    if x0 < x1 && y0 < y1 {
                        mark(x0, y0, x1, y1, 1.0);
                    }
                }
            }
            i = j;
        }
        let (mut bad, mut total, mut worst) = (0usize, 0usize, 0.0f64);
        for i in 0..1400 * 812 {
            if mask[i] {
                continue;
            }
            total += 1;
            let d = (0..3)
                .map(|c| (i32::from(ours[i * 4 + c]) - i32::from(theirs.pixels[i * 4 + c])).abs())
                .max()
                .unwrap();
            // One level is the blend: SwiftShader and the GPU round a translucent pixel's product differently
            // (render.md 8.4 item 1, DEV-DRAWLIST-10).
            if d > 1 {
                bad += 1;
            }
            worst = worst.max(f64::from(d));
        }
        if let Ok(dir) = std::env::var("PA_DIFF_DIR") {
            let mut diff = vec![0u8; 1400 * 812 * 4];
            for i in 0..1400 * 812 {
                let d = (0..3)
                    .map(|c| {
                        (i32::from(ours[i * 4 + c]) - i32::from(theirs.pixels[i * 4 + c])).abs()
                    })
                    .max()
                    .unwrap();
                let v = if mask[i] {
                    [0, 0, 120, 255]
                } else if d > 0 {
                    [255, 0, 0, 255]
                } else {
                    [
                        theirs.pixels[i * 4] / 3,
                        theirs.pixels[i * 4 + 1] / 3,
                        theirs.pixels[i * 4 + 2] / 3,
                        255,
                    ]
                };
                diff[i * 4..i * 4 + 4].copy_from_slice(&v);
            }
            let _ = std::fs::write(
                format!("{dir}/{scene}.{shot}.diff.png"),
                pa_render::renderer::encode_png(1400, 812, &diff).unwrap(),
            );
            let _ = std::fs::write(
                format!("{dir}/{scene}.{shot}.ours.png"),
                pa_render::renderer::encode_png(1400, 812, &ours).unwrap(),
            );
        }
        eprintln!(
            "{scene}/{shot}: {bad} of {total} pixels differ ({:.4} %), worst channel delta {worst}",
            100.0 * bad as f64 / total as f64
        );
        diffs = (bad, total, worst);
    }
    diffs
}

macro_rules! pixel_test {
    ($fn:ident, $scene:literal, $shot:literal, $max_pct:expr) => {
        #[test]
        fn $fn() {
            let (bad, total, _) = pixel_report($scene, $shot);
            assert!(total > 100_000);
            let pct = 100.0 * bad as f64 / total as f64;
            assert!(
                pct <= $max_pct,
                "{}/{}: {pct:.4} % of the pixels differ, the bound is {} %",
                $scene,
                $shot,
                $max_pct
            );
        }
    };
}

// Bounds are the measured figures with a little room, and each says what the remaining pixels are.
//
// * 12 px (uponu, zoom 1) and 9 px (zoom 2): the placed logo, drawn at half size, so every pixel centre sits on a
//   texel boundary and the web client's rasteriser and ours pick different neighbours.
// * Monza and the raceway at zoom 2: nothing but a one-level blend difference (excluded above), over 1.1 M pixels.
// * Pose grid, pets, warps: the same logo, plus the rain and beam sheets scrolled by whole fractions of a texel.
// * Turned pieces and karts: a sprite at an arbitrary angle has no aligned texel grid at all, so every pixel is a
//   nearest-neighbour tie of the rasteriser's own making.
// * Zoom 1.5: every second texel boundary is a tie (DEV-DRAWLIST-6). Nudging the camera by a few thousandths in
//   any of the four diagonals moved the figure by at most a tenth, so it is not one bias the renderer could adopt.
pixel_test!(
    render_16_pixels_uponu_zoom_1,
    "uponu-static",
    "z1-t1234",
    0.003
);
pixel_test!(
    render_16_pixels_uponu_zoom_2,
    "uponu-static",
    "z2-t1234",
    0.003
);
pixel_test!(
    render_16_pixels_uponu_zoom_1_5,
    "uponu-static",
    "z1.5-t1234",
    1.5
);
pixel_test!(
    render_16_pixels_monza_zoom_1,
    "monza-static",
    "z1-paddock",
    0.01
);
pixel_test!(
    render_16_pixels_monza_zoom_2,
    "monza-static",
    "z2-paddock",
    0.0
);
pixel_test!(
    render_16_pixels_monza_zoom_1_5,
    "monza-static",
    "z1.5-paddock",
    15.0
);
pixel_test!(
    render_16_pixels_raceway_zoom_2,
    "raceway-static",
    "z2-mid",
    0.0
);
pixel_test!(
    render_27_pixels_pose_grid_zoom_1,
    "uponu-poses",
    "z1-t1000",
    0.003
);
pixel_test!(
    render_27_pixels_pose_grid_zoom_2,
    "uponu-poses",
    "z2-t1000",
    0.003
);
pixel_test!(
    render_28_pixels_pets_zoom_1,
    "uponu-pets",
    "z1-t1000",
    0.003
);
pixel_test!(
    render_31_pixels_scuffle_zoom_1_5,
    "uponu-scuffles",
    "t100",
    2.0
);
pixel_test!(
    render_34_pixels_warps_zoom_1,
    "uponu-warps",
    "z1-t1000",
    0.01
);
pixel_test!(
    render_34_pixels_warps_zoom_2,
    "uponu-warps",
    "z2-t1000",
    0.01
);
pixel_test!(
    render_17_pixels_synthetic_zoom_1,
    "uponu-synthetic",
    "z1-north",
    0.12
);
pixel_test!(
    render_17_pixels_synthetic_zoom_2,
    "uponu-synthetic",
    "z2-north",
    1.2
);
pixel_test!(render_39_pixels_karts_zoom_1, "monza-karts", "z1", 0.2);
pixel_test!(render_39_pixels_karts_zoom_2, "monza-karts", "z2", 0.35);
