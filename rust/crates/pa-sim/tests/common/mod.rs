//! Shared loaders for the golden tests: the TypeScript catalog and the committed maps.
#![allow(dead_code)]

use std::sync::{Arc, OnceLock};

use pa_sim::{CatalogEntry, FurnitureCatalog};
use pa_world::layout::Layout;

pub fn fixture(rel: &str) -> serde_json::Value {
    let path = format!("{}/tests/fixtures/{rel}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).expect("json")
}

/// The catalog the TypeScript server builds from `assets/tiled`, as recorded.
pub fn catalog() -> Arc<FurnitureCatalog> {
    static CAT: OnceLock<Arc<FurnitureCatalog>> = OnceLock::new();
    CAT.get_or_init(|| {
        let entries: Vec<CatalogEntry> = serde_json::from_value(fixture("catalog.json")).expect("catalog entries");
        Arc::new(FurnitureCatalog::from_entries(entries))
    })
    .clone()
}

/// uponu from this crate's fixtures; raceway / monza from pa-race's.
pub fn layout(zone: &str) -> Layout {
    let path = if zone == "uponu" {
        format!("{}/tests/fixtures/layouts/uponu.json", env!("CARGO_MANIFEST_DIR"))
    } else {
        format!(
            "{}/../pa-race/tests/fixtures/layouts/{zone}.json",
            env!("CARGO_MANIFEST_DIR")
        )
    };
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).expect("layout")
}

/// The TypeScript LCG every fixture's randomness comes from.
pub fn lcg(seed: u32) -> impl FnMut() -> f64 + Send + 'static {
    let mut s = seed;
    move || {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        s as f64 / 4294967296.0
    }
}

pub fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()))
}
