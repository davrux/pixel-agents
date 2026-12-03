//! Helpers for the ported engine tests: placements from the real catalog and open-floor worlds.
#![allow(dead_code)]

use std::sync::Arc;

use pa_sim::{FurnitureCatalog, OfficeState};
use pa_world::layout::{Action, Layout, PlacedFurniture, Walls};

#[path = "../common/mod.rs"]
pub mod common;

#[allow(unused_imports)]
pub use common::{catalog, fixture, layout, lcg};

/// A placement of a catalog id at its own size (the TS tests' `place`).
pub fn place(id: &str, col: i32, row: i32, action: Option<Action>) -> PlacedFurniture {
    let cat = catalog();
    let e = cat.get(id).unwrap_or_else(|| panic!("{id} is not in the catalog"));
    PlacedFurniture {
        uid: format!("{id}-{col}-{row}"),
        id: id.to_owned(),
        col,
        row,
        width: Some(e.width),
        height: Some(e.height),
        action,
        ..PlacedFurniture::default()
    }
}

/// An open floor of `cols × rows` cells (tile id 1), no walls.
pub fn floor(cols: i32, rows: i32, furniture: Vec<PlacedFurniture>) -> Layout {
    Layout {
        version: 3,
        cols,
        rows,
        tiles: vec![1; (cols * rows) as usize],
        walls: Some(Walls::default()),
        furniture,
        ..Layout::default()
    }
}

pub fn world(furniture: Vec<PlacedFurniture>, cols: i32, rows: i32) -> OfficeState {
    OfficeState::new(Some(floor(cols, rows, furniture)), catalog(), 1)
}

pub fn world_of(layout: Layout) -> OfficeState {
    OfficeState::new(Some(layout), catalog(), 1)
}

pub fn cat() -> Arc<FurnitureCatalog> {
    catalog()
}

/// A fixed wall clock for `update`.
pub const NOW: f64 = 1_796_198_400_000.0;
