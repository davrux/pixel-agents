//! Helpers the ported pet tests share: an open floor, a pet placed ready to decide, ticking, and
//! a decider from a plain function.
#![allow(dead_code)]

use std::sync::Arc;

use pa_sim::engine::pets::{PetAffordances, create_pet};
use pa_sim::rng::Rng;
use pa_sim::types::*;
use pa_sim::{FurnitureCatalog, OfficeState};
use pa_world::layout::{Layout, PlacedFurniture, Walls};

/// `{ cols, rows, tiles: all 1, walls: { horizontal: [], vertical: [] }, furniture }`.
pub fn open_layout(cols: i32, rows: i32) -> Layout {
    Layout {
        version: 3,
        cols,
        rows,
        tiles: vec![1; (cols * rows) as usize],
        walls: Some(Walls::default()),
        ..Layout::default()
    }
}

pub fn empty_catalog() -> Arc<FurnitureCatalog> {
    Arc::new(FurnitureCatalog::default())
}

pub fn world(cols: i32, rows: i32) -> OfficeState {
    OfficeState::new(Some(open_layout(cols, rows)), empty_catalog(), 7)
}

pub fn world_from(layout: Layout, seed: u64) -> OfficeState {
    OfficeState::new(Some(layout), empty_catalog(), seed)
}

pub fn world_with(layout: Layout, catalog: Arc<FurnitureCatalog>) -> OfficeState {
    OfficeState::new(Some(layout), catalog, 7)
}

/// `createPet` + IDLE, no fade, deciding on the next tick.
pub fn place(os: &mut OfficeState, id: i32, kind: PetKind, col: i32, row: i32) {
    place_variant(os, id, kind, 0, col, row);
}

pub fn place_variant(os: &mut OfficeState, id: i32, kind: PetKind, variant: u32, col: i32, row: i32) {
    let mut rng = Rng::constant(0.5);
    let mut pet = create_pet(id, kind, variant, Tile::new(col, row), &mut rng);
    pet.state = PetState::Idle;
    pet.effect = None;
    pet.wander_timer = 0.0;
    os.insert_pet(pet);
}

pub fn pet(os: &OfficeState, id: i32) -> &Pet {
    &os.pets[&id]
}

pub fn pet_mut(os: &mut OfficeState, id: i32) -> &mut Pet {
    os.pets.get_mut(&id).expect("pet")
}

/// `os.update(step)` for `seconds`.
pub fn tick(os: &mut OfficeState, seconds: f64) {
    let step = 1.0 / 20.0;
    for _ in 0..(seconds / step).round() as usize {
        os.update(step, 0.0);
    }
}

/// `setPetDecider((pet) => f(pet))`.
pub fn decide(os: &mut OfficeState, f: fn(&Pet) -> PetAction) {
    os.set_pet_decider(Some(Box::new(move |p, _: PetAffordances, _: &mut Rng| f(p))));
}

pub fn chebyshev(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

pub fn tile_of(p: &Pet) -> (i32, i32) {
    (p.tile_col, p.tile_row)
}

pub fn placed(cat: &FurnitureCatalog, id: &str, col: i32, row: i32) -> PlacedFurniture {
    let e = cat.get(id).unwrap_or_else(|| panic!("{id} is not in the catalog"));
    PlacedFurniture {
        uid: format!("{id}-{col}-{row}"),
        id: id.to_owned(),
        col,
        row,
        width: Some(e.width),
        height: Some(e.height),
        ..PlacedFurniture::default()
    }
}
