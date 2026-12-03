//! The engine half of server/src/kartItems.int.test.ts — boxes, the three items, oil on the road,
//! the per-race gadget setting and the per-account kart spec, through OfficeState. (The bump with
//! a shield and the draw table are pure and live in pa-race.)

mod common;
mod race_support;

use pa_race::constants::{ITEM_OIL_SEC, ITEM_SHIELD_SEC, ITEM_SPIN_SEC, TILE_SIZE};
use pa_race::items::KartItem;
use pa_race::jsmath::{cos, sin};
use pa_race::kart::{Kart, KartInput, KartWorld};
use pa_race::race_state::{RacePhase, RaceRecords};
use pa_race::racer_driver::racer_uses_item;
use pa_race::track::is_rough;
use pa_sim::OfficeState;
use pa_sim::engine::office_state::RaceSetupPatch;
use race_support::*;

const TRACKS: [&str; 2] = ["raceway", "monza"];
const NO_RECORDS: RaceRecords = RaceRecords {
    lap_ms: 0.0,
    race_ms: 0.0,
};

struct Sim {
    os: OfficeState,
    k: i32,
    driver: i32,
}

impl Sim {
    fn kart(&self) -> &Kart {
        &self.os.karts[&self.k]
    }
    fn kart_mut(&mut self) -> &mut Kart {
        self.os.karts.get_mut(&self.k).unwrap()
    }
    fn use_item(&mut self) -> bool {
        self.os.use_kart_item(self.driver)
    }
}

/// One driver alone in a race on `zone`, lights out (`seated`).
fn seated(zone: &str, owner: &str, gadgets: Option<Vec<f64>>) -> Sim {
    let mut os = world(zone);
    let driver = os.add_player(Some("char_0"), Some("Item"), None, Some(owner));
    let k = kart_of_owner(&os, driver);
    let (x, y) = (os.karts[&k].x, os.karts[&k].y);
    (
        os.characters.get_mut(&driver).unwrap().x,
        os.characters.get_mut(&driver).unwrap().y,
    ) = (x, y);
    assert!(
        os.board_kart(driver, None, None),
        "could not board the kart on the grid"
    );
    os.set_race_setup(&RaceSetupPatch {
        bots: Some(0.0),
        gadgets,
        ..Default::default()
    });
    assert!(os.start_race(None, NO_RECORDS), "the race would not start");
    until_lights_out(&mut os);
    Sim { os, k, driver }
}

/// Teleport onto a cell and let one tick see it there (`stepOnto`).
fn step_onto(sim: &mut Sim, (c, r): (i32, i32)) {
    let k = sim.kart_mut();
    k.x = c as f64 * TILE_SIZE + TILE_SIZE / 2.0;
    k.y = r as f64 * TILE_SIZE + TILE_SIZE / 2.0;
    k.input = KartInput { throttle: 0, steer: 0 };
    tick(&mut sim.os);
}

fn first_box(os: &OfficeState) -> (i32, i32) {
    os.race_track().unwrap().item_box.iter().next().expect("item boxes")
}

/// A box hands out an item, and only to a driver with empty hands.
#[test]
fn a_box_hands_out_an_item_and_only_to_a_driver_with_empty_hands() {
    for zone in TRACKS {
        let mut sim = seated(zone, &format!("box-{zone}"), None);
        let b = first_box(&sim.os);
        step_onto(&mut sim, b);
        assert_ne!(
            sim.kart().item,
            KartItem::None,
            "{zone}: driving over a box handed out nothing"
        );
        sim.kart_mut().item = KartItem::Shield;
        step_onto(&mut sim, b);
        assert_eq!(
            sim.kart().item,
            KartItem::Shield,
            "{zone}: a second box overwrote what was held"
        );
    }
}

/// Every circuit puts its boxes on the road and clear of the grid.
#[test]
fn every_circuit_puts_its_boxes_on_the_road_and_clear_of_the_grid() {
    for zone in TRACKS {
        let os = world(zone);
        let track = os.race_track().unwrap();
        assert!(
            track.item_box.len() >= 3,
            "{zone} has only {} item boxes",
            track.item_box.len()
        );
        let grid: Vec<(i32, i32)> = track
            .grid
            .iter()
            .map(|g| ((g.0 / TILE_SIZE).floor() as i32, (g.1 / TILE_SIZE).floor() as i32))
            .collect();
        for (c, r) in track.item_box.iter() {
            assert!(
                !is_rough(track, c, r),
                "{zone}: a box at {c},{r} is off the racing surface"
            );
            assert!(
                !grid.contains(&(c, r)),
                "{zone}: a box at {c},{r} sits on a starting slot"
            );
        }
    }
}

/// The three items each do what they say, and spending one empties the slot.
#[test]
fn the_three_items_each_do_what_they_say_and_spending_one_empties_the_slot() {
    let mut boost = seated("monza", "i-boost", None);
    boost.kart_mut().item = KartItem::Boost;
    assert!(boost.use_item());
    assert!(boost.kart().boost_ms > 0.0, "a boost was spent and nothing was boosted");
    assert_eq!(boost.kart().item, KartItem::None, "the slot was not emptied");

    let mut shield = seated("monza", "i-shield", None);
    shield.kart_mut().item = KartItem::Shield;
    assert!(shield.use_item());
    assert!(shield.kart().shield_ms > ITEM_SHIELD_SEC * 900.0);

    let mut oil = seated("monza", "i-oil", None);
    oil.kart_mut().item = KartItem::Oil;
    assert!(oil.os.oil_slicks().is_empty(), "the road started with oil on it");
    assert!(oil.use_item());
    assert_eq!(oil.os.oil_slicks().len(), 1, "dropping oil left none on the road");
    let (c, r) = oil.os.oil_slicks()[0];
    let k = oil.kart();
    let ahead = cos(k.heading) * (c as f64 * TILE_SIZE + TILE_SIZE / 2.0 - k.x)
        + sin(k.heading) * (r as f64 * TILE_SIZE + TILE_SIZE / 2.0 - k.y);
    assert!(ahead < 0.0, "the oil landed {ahead} px AHEAD of the car");

    let mut empty = seated("monza", "i-empty", None);
    assert!(!empty.use_item());
}

/// Oil spins the next car through it, once, and a shield walks over it.
#[test]
fn oil_spins_the_next_car_through_it_once_and_a_shield_walks_over_it() {
    let mut sim = seated("monza", "i-spin", None);
    sim.kart_mut().item = KartItem::Oil;
    assert!(sim.use_item());
    let cell = sim.os.oil_slicks()[0];
    step_onto(&mut sim, cell);
    assert!(
        sim.kart().spin_ms > ITEM_SPIN_SEC * 900.0,
        "driving through oil did not spin the car"
    );
    assert!(sim.os.oil_slicks().is_empty(), "the oil survived the car it caught");

    let mut safe = seated("monza", "i-safe", None);
    safe.kart_mut().item = KartItem::Oil;
    safe.use_item();
    let at = safe.os.oil_slicks()[0];
    safe.kart_mut().shield_ms = 3000.0;
    step_onto(&mut safe, at);
    assert_eq!(safe.kart().spin_ms, 0.0, "a shielded car spun on oil anyway");
    assert_eq!(safe.os.oil_slicks().len(), 1, "a shielded car mopped the oil up");
}

/// Oil dries, and the clock is the one the constant names.
#[test]
fn oil_dries_and_the_clock_is_the_one_the_constant_names() {
    let mut sim = seated("monza", "i-dry", None);
    sim.kart_mut().item = KartItem::Oil;
    sim.use_item();
    sim.kart_mut().x += TILE_SIZE * 8.0;
    ticks(&mut sim.os, ((ITEM_OIL_SEC - 1.0) / DT).round() as usize);
    assert_eq!(sim.os.oil_slicks().len(), 1, "the oil dried early");
    ticks(&mut sim.os, (2.0 / DT).round() as usize);
    assert!(sim.os.oil_slicks().is_empty(), "the oil never dried");
}

/// Nothing can be spent while the lights are still red.
#[test]
fn nothing_can_be_spent_while_the_lights_are_still_red() {
    let mut os = world("monza");
    let (d, k) = driver(&mut os, "Grid");
    assert!(os.start_race(None, NO_RECORDS));
    kart_mut(&mut os, k).item = KartItem::Boost;
    assert_eq!(os.race_info().phase, RacePhase::Countdown);
    assert!(!os.use_kart_item(d), "an item was spent before the lights went out");
    assert_eq!(kart(&os, k).item, KartItem::Boost, "the slot was emptied anyway");
}

/// What you were holding stays in the car you got out of.
#[test]
fn what_you_were_holding_stays_in_the_car_you_got_out_of() {
    let mut sim = seated("monza", "i-out", None);
    sim.kart_mut().item = KartItem::Boost;
    sim.kart_mut().shield_ms = 5000.0;
    assert!(sim.os.board_kart(sim.driver, None, None), "could not get out");
    assert_eq!(sim.kart().item, KartItem::None, "the item survived the driver leaving");
    assert_eq!(sim.kart().shield_ms, 0.0, "the shield survived the driver leaving");
}

/// What a car IS is decided when somebody gets in, from their account.
#[test]
fn what_a_car_is_is_decided_when_somebody_gets_in_from_their_account() {
    let mut os = world("monza");
    os.set_kart_pref("spec-owner", "gripper");
    let d = os.add_player(Some("char_0"), Some("Spec"), None, Some("spec-owner"));
    let k = kart_of_owner(&os, d);
    let (x, y) = (kart(&os, k).x, kart(&os, k).y);
    (
        os.characters.get_mut(&d).unwrap().x,
        os.characters.get_mut(&d).unwrap().y,
    ) = (x, y);
    assert!(os.board_kart(d, None, None));
    assert_eq!(
        kart(&os, k).spec,
        "gripper",
        "the kart did not take the account's choice"
    );
    let (other, theirs) = player_at_car(&mut os, "plain-owner");
    assert_ne!(theirs, k, "two players were given the same car");
    assert!(os.board_kart(other, None, None));
    assert_eq!(
        kart(&os, theirs).spec,
        "balanced",
        "the second car took the first driver's choice"
    );
}

/// A computer driver spends what it picks up.
#[test]
fn a_computer_driver_spends_what_it_picks_up() {
    let mut sim = seated("monza", "i-bot", None);
    let track = sim.os.race_track().unwrap().clone();
    let ask = |sim: &Sim| {
        let w = KartWorld {
            tile_map: &sim.os.tile_map,
            blocked_tiles: &sim.os.blocked_tiles,
            walls: sim.os.walls(),
            track: &track,
        };
        racer_uses_item(sim.kart(), &w)
    };
    sim.kart_mut().item = KartItem::Shield;
    assert!(ask(&sim), "a driver sat on a shield");
    sim.kart_mut().item = KartItem::Oil;
    assert!(ask(&sim), "a driver sat on its oil");
    sim.kart_mut().item = KartItem::Boost;
    sim.kart_mut().boost_ms = 1500.0;
    assert!(!ask(&sim), "a driver boosted while already boosting");
    sim.kart_mut().boost_ms = 0.0;
    sim.kart_mut().item = KartItem::None;
    assert!(!ask(&sim), "a driver used an item it did not have");
}

/// A box only hands out what the race allows, and nothing when none is allowed.
#[test]
fn a_box_only_hands_out_what_the_race_allows_and_nothing_when_none_is_allowed() {
    let mut sim = seated("monza", "i-allow", Some(vec![KartItem::Oil as u8 as f64]));
    let b = first_box(&sim.os);
    for _ in 0..50 {
        sim.kart_mut().item = KartItem::None;
        step_onto(&mut sim, b);
        assert_eq!(
            sim.kart().item,
            KartItem::Oil,
            "a box handed out {:?} with only oil allowed",
            sim.kart().item
        );
    }
    let mut off = seated("monza", "i-off", Some(vec![]));
    let b = first_box(&off.os);
    for _ in 0..10 {
        off.kart_mut().item = KartItem::None;
        step_onto(&mut off, b);
        assert_eq!(
            off.kart().item,
            KartItem::None,
            "a box handed something out with the gadgets off"
        );
    }
    let mut clean = world("monza");
    clean.set_race_setup(&RaceSetupPatch {
        gadgets: Some(vec![99.0, KartItem::Shield as u8 as f64]),
        ..Default::default()
    });
    assert_eq!(
        clean.race_setup().gadgets,
        vec![KartItem::Shield],
        "an unknown gadget was stored"
    );
}

/// Choosing a kart changes the one you are sitting in, except mid-race.
#[test]
fn choosing_a_kart_changes_the_one_you_are_sitting_in_except_mid_race() {
    let mut os = world("monza");
    let d = os.add_player(Some("char_0"), Some("Now"), None, Some("now-owner"));
    let k = kart_of_owner(&os, d);
    let (x, y) = (kart(&os, k).x, kart(&os, k).y);
    (
        os.characters.get_mut(&d).unwrap().x,
        os.characters.get_mut(&d).unwrap().y,
    ) = (x, y);
    assert!(os.board_kart(d, None, None));
    assert_eq!(kart(&os, k).spec, "balanced");
    os.set_kart_pref("now-owner", "sprinter");
    assert_eq!(
        kart(&os, k).spec,
        "sprinter",
        "the car they are sitting in did not change"
    );
    os.set_race_setup(&RaceSetupPatch {
        bots: Some(0.0),
        ..Default::default()
    });
    assert!(os.start_race(None, NO_RECORDS));
    os.set_kart_pref("now-owner", "gripper");
    assert_eq!(kart(&os, k).spec, "sprinter", "a car was swapped during a race");
    assert!(os.board_kart(d, None, None), "could not get out");
    assert!(os.board_kart(d, None, None), "could not get back in");
    assert_eq!(
        kart(&os, k).spec,
        "gripper",
        "the choice made during the race was forgotten"
    );
}
