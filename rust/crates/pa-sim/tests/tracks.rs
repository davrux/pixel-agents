//! server/src/tracks.int.test.ts — every committed track is shaped like one and a computer
//! driver gets round it. The committed track maps are raceway and monza (uponu is not a track).

mod common;
mod race_support;

use pa_race::kart::KartWorld;
use pa_race::racer_driver::{RacerSkill, racer_input};
use pa_race::track::race_track;
use race_support::*;

const TRACKS: [&str; 2] = ["raceway", "monza"];

/// There is more than one circuit — and uponu is not one.
#[test]
fn there_is_more_than_one_circuit() {
    let n = TRACKS
        .iter()
        .filter(|z| race_track(&common::layout(z)).is_some())
        .count();
    assert!(n >= 2, "only {n} tracks");
    assert!(race_track(&common::layout("uponu")).is_none());
}

/// Every track is shaped like one.
#[test]
fn every_track_is_shaped_like_one() {
    for id in TRACKS {
        let t = race_track(&common::layout(id)).expect("a track");
        assert!(t.gates.len() >= 3, "{id} has only {} gates", t.gates.len());
        assert!(t.grid.len() >= 2, "{id} has {} grid slots", t.grid.len());
        assert!(t.laps >= 1);
        for g in &t.gates {
            assert!(
                g.tiles.len() >= 3,
                "{id} gate {} is {} tiles wide",
                g.index,
                g.tiles.len()
            );
        }
        if t.sprint {
            assert!(t.finish.is_some(), "{id} is a sprint with no finish line");
        } else {
            assert!(t.finish.is_none(), "{id} is a circuit with a finish line");
        }
    }
}

/// A computer driver gets round every track, and the grid fits.
#[test]
fn a_computer_driver_gets_round_every_track_and_the_grid_fits() {
    for id in TRACKS {
        let mut os = world(id);
        let track = os.race_track().unwrap().clone();
        assert!(track.grid.len() > 1);
        for s in &track.grid {
            let (c, r) = ((s.0 / 16.0).floor() as i32, (s.1 / 16.0).floor() as i32);
            assert!(
                os.tile_map.in_bounds(c, r) && os.tile_map.get(c, r) != -1,
                "{id} has a grid slot off the road"
            );
        }
        let (_, k) = driver(&mut os, "Tester");
        let last_gate = track.gates.len() - 1;
        let home = |os: &pa_sim::OfficeState| {
            let kart = &os.karts[&k];
            if track.sprint {
                kart.gate == last_gate
            } else {
                kart.lap >= track.laps as i32
            }
        };
        let cap = (300.0 / DT).round() as usize;
        let mut n = 0;
        while !home(&os) && n < cap {
            let input = {
                let w = KartWorld {
                    tile_map: &os.tile_map,
                    blocked_tiles: &os.blocked_tiles,
                    walls: os.walls(),
                    track: &track,
                };
                racer_input(&os.karts[&k], &w, RacerSkill { level: 0.8 })
            };
            kart_mut(&mut os, k).input = input;
            tick(&mut os);
            n += 1;
        }
        assert!(
            home(&os),
            "{id}: only reached lap {} of {} in {:.0} s",
            os.karts[&k].lap,
            track.laps,
            n as f64 * DT
        );
        assert!(
            n as f64 * DT > 5.0,
            "{id}: finished too quickly — the gates cannot be in order"
        );
    }
}
