//! Golden checks against the TypeScript (`tools/warp-fixture.mts` → `tools/fixtures/warp.json`).

use serde_json::Value;

use super::helmet::derived_helmet;
use super::warp::{
    NO_TRANSFORM, WarpState, warp_band_scroll_x, warp_band_scroll_y, warp_body_alpha, warp_body_transform,
    warp_overlay_alpha,
};

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../tools/fixtures/warp.json")).expect("fixture")
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0)
}

#[test]
fn warp_curves_match_the_typescript() {
    let f = fixture();
    for row in f["warp"].as_array().unwrap() {
        let r = row.as_array().unwrap();
        let n = |i: usize| r[i].as_f64().unwrap();
        let w = WarpState {
            style: r[0].as_str().unwrap(),
            effect: r[1].as_str().unwrap(),
            timer: n(2),
            id: n(3) as i32,
        };
        let t = warp_body_transform(&w).unwrap_or(NO_TRANSFORM);
        let got = [
            warp_body_alpha(&w),
            warp_overlay_alpha(&w),
            t.scale_x,
            t.scale_y,
            t.angle,
            t.darken,
        ];
        for (k, g) in got.iter().enumerate() {
            assert!(close(*g, n(4 + k)), "{row}: field {k} = {g}");
        }
    }
    for row in f["bands"].as_array().unwrap() {
        let n = |i: usize| row[i].as_f64().unwrap();
        assert!(close(warp_band_scroll_y(n(0), n(1), 28.0), n(2)));
        assert!(close(warp_band_scroll_y(n(0), n(1), 40.0), n(3)));
    }
    for row in f["scrollX"].as_array().unwrap() {
        let n = |i: usize| row[i].as_f64().unwrap();
        assert_eq!(warp_band_scroll_x(n(0) as i32, n(1) as u32) as f64, n(2), "{row}");
    }
}

#[test]
fn derived_helmet_matches_the_typescript() {
    let hex = |s: &str| u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap();
    for row in fixture()["helmets"].as_array().unwrap() {
        let grid: Vec<Vec<Option<u32>>> = row[0]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                l.as_array()
                    .unwrap()
                    .iter()
                    .map(|c| c.as_str().filter(|s| !s.is_empty()).map(hex))
                    .collect()
            })
            .collect();
        let d = derived_helmet(&grid);
        assert_eq!(
            (d.shell, d.trim),
            (hex(row[1].as_str().unwrap()), hex(row[2].as_str().unwrap())),
            "{row}"
        );
    }
}
