//! Gate S1 (memory): in a test binary of its own, because PSS is a property of the PROCESS and any
//! other test running beside it in the same process would be counted too.

mod common;

use common::*;
use pa_render::{AtlasPages, Camera, DisplayList, Rect, Renderer, Target};

/// Proportional set size of this process in KiB, from `/proc/self/smaps_rollup` (Linux only).
fn pss_kib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
    text.lines().find_map(|l| {
        l.strip_prefix("Pss:")?
            .trim()
            .strip_suffix("kB")?
            .trim()
            .parse()
            .ok()
    })
}

/// S1: a headless wgpu device, one 1024² page and a 1400×813 world target; PSS recorded at each
/// step into `native/target/gates/s1-pa-render.txt`. The budget for the WHOLE world is 150 MB, of
/// which this is the GPU driver's share; the lever if it is over is the GL backend (risk 3).
#[test]
fn gate_s1_records_pss_of_a_headless_device_one_page_and_a_world_target() {
    let Some(base) = pss_kib() else {
        eprintln!("S1: no /proc/self/smaps_rollup on this platform; PSS not recorded");
        return;
    };
    let gpu = gpu();
    let after_device = pss_kib().unwrap();
    let mut pages = AtlasPages::new();
    let page = pages.alloc_page(&gpu);
    pages.upload(
        &gpu,
        page,
        Rect {
            x: 0,
            y: 0,
            w: 16,
            h: 16,
        },
        &vec![200u8; 16 * 16 * 4],
    );
    let after_page = pss_kib().unwrap();
    let mut r = Renderer::new(&gpu, 1400, 813, None);
    let list = DisplayList {
        statics: ground(page, 87, 51),
        statics_generation: 1,
        ..Default::default()
    };
    let cam = Camera {
        scroll_x: 0.0,
        scroll_y: 0.0,
        zoom: 1.0,
        width: 1400,
        height: 813,
    };
    let stats = r.render(&gpu, &pages, &list, &cam, Target::Offscreen);
    assert!(!stats.skipped);
    let _ = r.read_back_rgba(&gpu).unwrap();
    let after_frame = pss_kib().unwrap();
    let report = format!(
        "S1 pa-render, adapter {:?} / {}\nPSS before any GPU: {} KiB\nafter headless device: {} KiB (+{})\nafter 1024x1024 page + upload: {} KiB (+{})\nafter 1400x813 target + a 4437-sprite frame + readback: {} KiB (+{} over the baseline)\n",
        gpu.adapter_info.backend,
        gpu.adapter_info.name,
        base,
        after_device,
        after_device - base,
        after_page,
        after_page.saturating_sub(after_device),
        after_frame,
        after_frame.saturating_sub(base)
    );
    eprintln!("{report}");
    let dir = format!("{}/../../target/gates", env!("CARGO_MANIFEST_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(format!("{dir}/s1-pa-render.txt"), report).unwrap();
    // A sanity bound only (the gate RECORDS; the owner decides on the number): half a gigabyte
    // would mean something is retained that must not be.
    assert!(
        after_frame - base < 512 * 1024,
        "{} KiB over baseline",
        after_frame - base
    );
}
