//! Per-frame cost of `render()` with a uponu-sized static layer (run with
//! `cargo test -p pa-render --release --test bench -- --ignored --nocapture`;
//! `BENCH_COLS`/`BENCH_ROWS` size the ground, default 56x57).
//!
//! About 3 300 statics (most of them ground, plus walls and standing furniture) and ten moving
//! sprites, camera fixed. Measured 2026-12-01 (RADV Phoenix, release, 1280x720, 2 000 frames) with
//! temporary timers around the two phases, since removed: the static merge loop was min 0.017 /
//! median 0.024 ms and `write_buffer` min 0.005 / median 0.014 ms, i.e. 0.03-0.04 ms together,
//! under the 0.10 ms that would justify splitting the ground out; a 168x120 map (20 160 statics,
//! the cull leaves 4 024) measured 0.03-0.05 ms and 0.02 ms. The cull bounds the merge, which is why
//! it does not grow with the map. The frame cost therefore lies elsewhere (encoding, submit).

mod common;

use common::*;
use pa_render::{DisplayList, Renderer, SpriteKind, Target};
use std::time::Instant;

fn scene(page: pa_render::PageId) -> DisplayList {
    // 56 x 57 ground cells = 3192, plus 100 wall pieces and 60 furniture pieces.
    let mut statics = ground(
        page,
        std::env::var("BENCH_COLS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(56),
        std::env::var("BENCH_ROWS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(57),
    );
    let mut id = 10_000;
    for i in 0..100u32 {
        let (x, y) = ((i % 50) as f32 * 16.0, (i / 50) as f32 * 16.0 + 32.0);
        statics.push(sprite(
            page,
            TILE_B,
            x,
            y,
            y as f64 - 0.5,
            SpriteKind::Wall,
            id,
        ));
        id += 1;
    }
    for i in 0..60u32 {
        let (x, y) = ((i % 30) as f32 * 24.0, (i / 30) as f32 * 40.0 + 100.0);
        statics.push(sprite(
            page,
            FIGURE_C,
            x,
            y,
            y as f64 + 32.0,
            SpriteKind::Furniture,
            id,
        ));
        id += 1;
    }
    DisplayList {
        statics,
        statics_generation: 1,
        sorted: Vec::new(),
    }
}

#[test]
#[ignore = "benchmark"]
fn merge_and_upload_cost() {
    let gpu = gpu();
    let (pages, page) = atlas(&gpu);
    let mut r = Renderer::new(&gpu, 1280, 720, None);
    let mut list = scene(page);
    let c = cam(1.0, 0.0, 0.0, 1280, 720);
    let mut whole = Vec::new();
    for f in 0..2200u32 {
        list.sorted.clear();
        for k in 0..10u32 {
            let x = 40.0 + k as f32 * 60.0 + (f % 40) as f32;
            let y = 120.0 + k as f32 * 20.0 + (f % 17) as f32;
            list.sorted.push(sprite(
                page,
                FIGURE_C,
                x,
                y,
                y as f64 + 32.0,
                SpriteKind::Character,
                k as u64,
            ));
        }
        let t = Instant::now();
        let st = r.render(&gpu, &pages, &list, &c, Target::Offscreen);
        let w = t.elapsed().as_secs_f64() * 1e3;
        assert!(!st.skipped);
        if f == 0 {
            eprintln!("drawn {} culled {}", st.drawn, st.culled);
        }
        if f >= 200 {
            whole.push(w);
        }
    }
    let stat = |name: &str, v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        eprintln!(
            "{name:>8}: min {:.4} ms  median {:.4} ms",
            v[0],
            v[v.len() / 2]
        );
    };
    stat("render", &mut whole);
}
