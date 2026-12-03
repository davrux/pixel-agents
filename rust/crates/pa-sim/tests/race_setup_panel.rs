//! The engine half of server/src/raceSetupPanel.int.test.ts — the next race's settings live on
//! the world, are clamped where they arrive, and are what the race actually runs.

mod common;
mod race_support;

use pa_race::constants::{
    RACE_COUNTDOWN_CHOICES, RACE_DEFAULT_BOTS, RACE_DEFAULT_COUNTDOWN_SEC, RACE_MAX_LAPS, RACE_MIN_LAPS,
};
use pa_race::jsmath::hypot;
use pa_race::race_state::{RACE_GREEN_MS, RacePhase, RaceRecords};
use pa_race::racer_names::RaceDifficulty;
use pa_sim::OfficeState;
use pa_sim::engine::office_state::RaceSetupPatch;
use race_support::*;

const NO_RECORDS: RaceRecords = RaceRecords {
    lap_ms: 0.0,
    race_ms: 0.0,
};

fn seated() -> OfficeState {
    let mut os = world("raceway");
    driver(&mut os, "Setter");
    os
}

fn patch() -> RaceSetupPatch {
    RaceSetupPatch::default()
}

/// The map is the default, not the rule.
#[test]
fn the_map_is_the_default_not_the_rule() {
    let os = world("raceway");
    let track = os.race_track().unwrap();
    let setup = os.race_setup();
    assert_eq!(
        setup.laps, track.laps,
        "the lap count did not start at what the mapper drew"
    );
    assert_eq!(setup.bots as f64, RACE_DEFAULT_BOTS.min(track.grid.len() as f64 - 1.0));
    assert!(
        track.grid.len() as f64 - 1.0 > RACE_DEFAULT_BOTS,
        "this map is too small for the cap to mean anything"
    );
    assert_eq!(setup.countdown_sec, RACE_DEFAULT_COUNTDOWN_SEC);
    assert_eq!(setup.difficulty, RaceDifficulty::Medium);
}

/// Every number is clamped where it arrives, not where it is shown.
#[test]
fn every_number_is_clamped_where_it_arrives_not_where_it_is_shown() {
    let mut os = world("raceway");
    let slots = os.race_track().unwrap().grid.len() as u32;
    let laps = |os: &mut OfficeState, v: f64| {
        os.set_race_setup(&RaceSetupPatch {
            laps: Some(v),
            ..patch()
        })
        .laps as f64
    };
    assert_eq!(laps(&mut os, 0.0), RACE_MIN_LAPS, "zero laps was accepted");
    assert_eq!(laps(&mut os, 9999.0), RACE_MAX_LAPS);
    assert_eq!(laps(&mut os, 4.7), 4.0, "a fractional lap count");
    assert_eq!(laps(&mut os, f64::NAN), RACE_MIN_LAPS, "NaN laps");
    assert_eq!(
        os.set_race_setup(&RaceSetupPatch {
            bots: Some(-3.0),
            ..patch()
        })
        .bots,
        0
    );
    assert_eq!(
        os.set_race_setup(&RaceSetupPatch {
            bots: Some(500.0),
            ..patch()
        })
        .bots,
        slots
    );
    let cd = |os: &mut OfficeState, v: f64| {
        os.set_race_setup(&RaceSetupPatch {
            countdown_sec: Some(v),
            ..patch()
        })
        .countdown_sec
    };
    assert_eq!(cd(&mut os, 7.0), RACE_DEFAULT_COUNTDOWN_SEC);
    for c in RACE_COUNTDOWN_CHOICES {
        assert_eq!(cd(&mut os, c), c);
    }
    let diff = |os: &mut OfficeState, v: &str| {
        os.set_race_setup(&RaceSetupPatch {
            difficulty: Some(v.into()),
            ..patch()
        })
        .difficulty
    };
    assert_eq!(diff(&mut os, "impossible"), RaceDifficulty::Medium);
    assert_eq!(diff(&mut os, "hard"), RaceDifficulty::Hard);
}

/// A patch changes one field and leaves the others alone.
#[test]
fn a_patch_changes_one_field_and_leaves_the_others_alone() {
    let mut os = world("raceway");
    os.set_race_setup(&RaceSetupPatch {
        laps: Some(7.0),
        difficulty: Some("hard".into()),
        ..patch()
    });
    let after = os.set_race_setup(&RaceSetupPatch {
        bots: Some(2.0),
        ..patch()
    });
    assert_eq!((after.laps, after.difficulty, after.bots), (7, RaceDifficulty::Hard, 2));
}

/// The settings are what the race actually runs.
#[test]
fn the_settings_are_what_the_race_actually_runs() {
    let mut os = seated();
    os.set_race_setup(&RaceSetupPatch {
        laps: Some(6.0),
        bots: Some(3.0),
        countdown_sec: Some(10.0),
        ..patch()
    });
    assert!(os.start_race(None, NO_RECORDS));
    let race = os.race_info();
    assert_eq!(race.laps, 6, "the race ran the map's laps instead of the setting");
    assert_eq!(race.entries.len(), 4, "the grid was filled past what was asked for");
    assert_eq!(
        race.timer_ms,
        10.0 * 1000.0 + RACE_GREEN_MS,
        "the lights ignored the setting"
    );
}

/// Nought computer drivers is a race, and it is just you.
#[test]
fn nought_computer_drivers_is_a_race_and_it_is_just_you() {
    let mut os = seated();
    os.set_race_setup(&RaceSetupPatch {
        bots: Some(0.0),
        ..patch()
    });
    assert!(os.start_race(None, NO_RECORDS));
    assert_eq!(os.race_info().entries.len(), 1);
    assert_eq!(os.karts.values().filter(|k| k.driver_id.is_some()).count(), 1);
}

/// A race already under way cannot be reconfigured underneath itself.
#[test]
fn a_race_already_under_way_cannot_be_reconfigured_underneath_itself() {
    let mut os = seated();
    os.set_race_setup(&RaceSetupPatch {
        laps: Some(4.0),
        ..patch()
    });
    assert!(os.start_race(None, NO_RECORDS));
    ticks(&mut os, 30);
    let ignored = os.set_race_setup(&RaceSetupPatch {
        laps: Some(20.0),
        bots: Some(0.0),
        ..patch()
    });
    assert_eq!(ignored.laps, 4, "the lap count changed during a countdown");
    assert_eq!(os.race_info().laps, 4);
}

/// A fresh track brings its own defaults, and drops the last one's.
#[test]
fn a_fresh_track_brings_its_own_defaults_and_drops_the_last_ones() {
    let mut os = world("raceway");
    os.set_race_setup(&RaceSetupPatch {
        laps: Some(11.0),
        bots: Some(1.0),
        countdown_sec: Some(3.0),
        difficulty: Some("hard".into()),
        gadgets: None,
    });
    os.rebuild_from_layout(common::layout("monza"), None);
    let setup = os.race_setup();
    let track = os.race_track().unwrap();
    assert_eq!(setup.laps, track.laps);
    assert_eq!(setup.bots as f64, RACE_DEFAULT_BOTS.min(track.grid.len() as f64 - 1.0));
    assert_eq!(setup.countdown_sec, RACE_DEFAULT_COUNTDOWN_SEC);
    assert_eq!(setup.difficulty, RaceDifficulty::Medium);
}

/// Only the field is on the grid: one car per driver, and none left over.
#[test]
fn only_the_field_is_on_the_grid_one_car_per_driver_and_none_left_over() {
    let mut os = seated();
    assert_eq!(
        os.karts.len(),
        1,
        "one person on the track left {} cars parked",
        os.karts.len()
    );
    os.set_race_setup(&RaceSetupPatch {
        bots: Some(2.0),
        ..patch()
    });
    assert!(os.start_race(None, NO_RECORDS));
    assert_eq!(os.karts.len(), 3);
    assert!(
        os.karts.values().all(|k| k.driver_id.is_some()),
        "an empty car stayed on the grid"
    );
    os.abandon_race();
    ticks(&mut os, 5);
    assert_eq!(os.race_info().phase, RacePhase::Idle);
    assert_eq!(
        os.karts.len(),
        1,
        "the track kept {} cars for one person",
        os.karts.len()
    );
    for s in &os.race_track().unwrap().grid {
        let here = os.karts.values().filter(|k| hypot(k.x - s.0, k.y - s.1) < 16.0).count();
        assert!(here <= 1, "a grid slot ended up with more than one car on it");
    }
}
