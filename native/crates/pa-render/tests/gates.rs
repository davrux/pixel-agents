//! The release benchmark of the frame build (gate S1, which needs a process of its own, is in s1.rs).

mod common;

use common::*;
use pa_render::{AtlasPages, Camera, DisplayList, Renderer, SpriteKind, Target};

fn bench_setup(gpu: &pa_render::Gpu) -> (AtlasPages, DisplayList) {
    let (pages, page) = atlas(gpu);
    // 160 x 125 = 20 000 statics; the camera below shows about 2 000 of them.
    let list = DisplayList {
        statics: ground(page, 160, 125),
        statics_generation: 1,
        sorted: Vec::new(),
    };
    (pages, list)
}

fn min_cpu_ms(
    gpu: &pa_render::Gpu,
    r: &mut Renderer,
    pages: &AtlasPages,
    list: &DisplayList,
    mut cam_of: impl FnMut(u32) -> Camera,
) -> (f64, u32, u32) {
    // Warm up (pipeline caches, buffer growth), then the minimum of many frames: the mean is
    // dominated by GC-like noise and the OS (AGENTS.md, "Measuring performance").
    let mut best = f64::MAX;
    let (mut drawn, mut culled) = (0, 0);
    for i in 0..400u32 {
        let stats = r.render(gpu, pages, list, &cam_of(i), Target::Offscreen);
        assert!(!stats.skipped);
        if i >= 40 {
            best = best.min(stats.cpu_ms);
        }
        drawn = stats.drawn;
        culled = stats.culled;
        // Do not let the GPU queue grow without bound.
        if i % 8 == 0 {
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
    }
    (best, drawn, culled)
}

/// Release benchmark: building and submitting a 20 000-sprite frame with 2 000 visible costs at
/// most 0.3 ms of CPU. Three shapes: a still camera (the cached projection), a camera that
/// crosses a cull quantum every frame (cull recompute over all 20 000 boxes plus a re-projection),
/// and 500 dynamic sprites on top of the still case.
#[test]
fn bench_20000_sprites_with_2000_visible_cost_at_most_0_3_ms() {
    let gpu = gpu();
    let (pages, list) = bench_setup(&gpu);
    let (w, h) = (736u32, 688u32); // 46 x 43 tiles = 1 978 visible at zoom 1 (+ padding)
    let mut r = Renderer::new(&gpu, w, h, None);
    let still = |_: u32| cam_at(1.0, 400.0, 400.0, w, h);
    let (still_ms, drawn, culled) = min_cpu_ms(&gpu, &mut r, &pages, &list, still);
    assert!(
        culled > 17_000 && (1_900..=2_400).contains(&drawn),
        "drawn {drawn}, culled {culled}"
    );

    let mut r2 = Renderer::new(&gpu, w, h, None);
    // 16 px per frame: every frame crosses a quantum, so every frame recomputes and re-projects.
    let moving = |i: u32| cam_at(1.0, 400.0 + f64::from(i % 200) * 16.0, 400.0, w, h);
    let (moving_ms, ..) = min_cpu_ms(&gpu, &mut r2, &pages, &list, moving);

    let (pages2, page) = atlas(&gpu);
    let mut with_dyn = list.clone();
    for i in 0..500u32 {
        // Scattered input order, depths all different.
        let k = (i * 7919) % 500;
        with_dyn.sorted.push(sprite(
            page,
            FIGURE_C,
            400.0 + (k % 40) as f32 * 16.0,
            400.0 + (k / 40) as f32 * 20.0,
            f64::from(k) + 0.5,
            SpriteKind::Furniture,
            u64::from(k),
        ));
    }
    let mut r3 = Renderer::new(&gpu, w, h, None);
    let (dyn_ms, d3, _) = min_cpu_ms(&gpu, &mut r3, &pages2, &with_dyn, still);
    let report = format!(
        "pa-render bench (min CPU ms per frame, build + submit, {}):\n  still camera, 2 000 of 20 000 visible: {still_ms:.4} (drawn {drawn})\n  camera crossing a cull quantum every frame: {moving_ms:.4}\n  still + 500 dynamic sprites ({d3} drawn): {dyn_ms:.4}\n",
        if cfg!(debug_assertions) {
            "DEBUG build"
        } else {
            "release"
        }
    );
    eprintln!("{report}");
    let dir = format!("{}/../../target/gates", env!("CARGO_MANIFEST_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        format!(
            "{dir}/bench-pa-render-{}.txt",
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
        ),
        &report,
    )
    .unwrap();
    if cfg!(debug_assertions) {
        eprintln!("(debug build: the 0.3 ms bound is asserted only by `cargo test --release`)");
        return;
    }
    for (name, ms) in [
        ("still", still_ms),
        ("moving", moving_ms),
        ("dynamic", dyn_ms),
    ] {
        assert!(
            ms <= 0.3,
            "{name}: {ms:.4} ms exceeds the 0.3 ms budget\n{report}"
        );
    }
}
