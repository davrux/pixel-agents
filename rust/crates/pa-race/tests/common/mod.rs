//! Fixture loading shared by the golden tests.
#![allow(dead_code)]

use pa_race::grid::{GroundMap, TileSet};
use pa_world::layout::Layout;
use serde_json::Value;

pub fn fixture(rel: &str) -> Value {
    let path = format!("{}/tests/fixtures/{rel}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

pub fn layout(zone: &str) -> Layout {
    serde_json::from_value(fixture(&format!("layouts/{zone}.json"))).unwrap()
}

/// The engine's kart world for a committed map: its ground and OfficeState's blocked cells.
pub fn world(zone: &str) -> (Layout, GroundMap, TileSet) {
    let layout = layout(zone);
    let w = fixture(&format!("worlds/{zone}.json"));
    let cols = w["cols"].as_i64().unwrap() as i32;
    let rows = w["rows"].as_i64().unwrap() as i32;
    let tiles: Vec<i32> = w["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap() as i32)
        .collect();
    assert_eq!(
        tiles, layout.tiles,
        "{zone}: the engine's ground map is not the layout's tiles"
    );
    let mut blocked = TileSet::new(cols, rows);
    for c in w["blocked"].as_array().unwrap() {
        let c = c.as_i64().unwrap() as i32;
        blocked.insert(c % cols, c / cols);
    }
    (layout, GroundMap::new(cols, rows, tiles), blocked)
}

pub fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

pub fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * (1.0 + b.abs())
}
