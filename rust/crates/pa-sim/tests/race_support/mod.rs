//! Helpers shared by the race tests that drive OfficeState (the TS tests repeat these inline).
#![allow(dead_code)]

use pa_race::constants::RACE_TICK_HZ;
use pa_race::kart::Kart;
use pa_sim::OfficeState;
use pa_world::layout::{Action, Layout};

use crate::common::{catalog, layout};

pub const DT: f64 = 1.0 / RACE_TICK_HZ;
pub const NOW: f64 = 1_796_234_400_000.0;

pub fn world(zone: &str) -> OfficeState {
    OfficeState::new(Some(layout(zone)), catalog(), 7)
}

pub fn of_layout(l: Layout) -> OfficeState {
    OfficeState::new(Some(l), catalog(), 7)
}

pub fn tick(os: &mut OfficeState) {
    os.update(DT, NOW);
}

pub fn ticks(os: &mut OfficeState, n: usize) {
    for _ in 0..n {
        tick(os);
    }
}

/// The id of the car spawned for `owner`.
pub fn kart_of_owner(os: &OfficeState, owner: i32) -> i32 {
    os.karts
        .values()
        .find(|k| k.owner_id == Some(owner))
        .expect("a car per person")
        .id
}

pub fn kart(os: &OfficeState, id: i32) -> &Kart {
    &os.karts[&id]
}

pub fn kart_mut(os: &mut OfficeState, id: i32) -> &mut Kart {
    os.karts.get_mut(&id).expect("kart")
}

/// A player standing on their own car (the TS: addPlayer, then `ch.x = kart.x`). Returns (player, kart).
pub fn player_at_car(os: &mut OfficeState, name: &str) -> (i32, i32) {
    let id = os.add_player(Some("char_0"), Some(name), None, Some(&name.to_lowercase()));
    let k = kart_of_owner(os, id);
    let (x, y) = (os.karts[&k].x, os.karts[&k].y);
    let ch = os.characters.get_mut(&id).expect("player");
    ch.x = x;
    ch.y = y;
    (id, k)
}

/// A player in their own car.
pub fn driver(os: &mut OfficeState, name: &str) -> (i32, i32) {
    let (id, k) = player_at_car(os, name);
    assert!(os.board_kart(id, None, None), "{name} could not get in");
    (id, k)
}

pub fn until_lights_out(os: &mut OfficeState) {
    while os.race_info().phase == pa_race::race_state::RacePhase::Countdown {
        tick(os);
    }
}

/// The hand-built stage of race.int.test.ts: a straight road, six gates, a finish past the last.
pub fn straight_stage() -> Layout {
    let (cols, rows) = (40, 20);
    let mut acts: Vec<Option<Action>> = vec![None; (cols * rows) as usize];
    let mut put = |c: i32, r: i32, a: Action| acts[(r * cols + c) as usize] = Some(a);
    for g in 0..6 {
        put(6 + g * 3, 10, Action::RaceGate { gate: g as u32 });
    }
    put(6 + 6 * 3, 10, Action::RaceFinish);
    put(3, 10, Action::RaceStart { slot: 0, dir: 0.0 });
    Layout {
        version: 3,
        cols,
        rows,
        laps: Some(3),
        tiles: vec![0; (cols * rows) as usize],
        tile_actions: Some(acts),
        ..Layout::default()
    }
}
