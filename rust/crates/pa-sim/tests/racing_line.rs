//! server/src/racingLine.int.test.ts — the computer driver on both committed circuits: quick,
//! on the road, ordered by skill, never warned; gates and grid read their own legs.

mod common;
mod race_support;

use std::collections::HashSet;
use std::f64::consts::PI;

use pa_race::constants::KART_MAX_SPEED_PX_PER_SEC;
use pa_race::jsmath::{atan2, cos, hypot, sin};
use pa_race::kart::{KartInput, KartState, KartWorld};
use pa_race::race_state::{RacePhase, RaceRecords};
use pa_race::racer_driver::{RacerSkill, racer_input};
use pa_race::track::{RaceTrack, gate_behind, is_rough, wrap_angle};
use pa_sim::OfficeState;
use pa_sim::engine::office_state::RaceSetupPatch;
use pa_sim::types::Tile;
use pa_world::layout::{Action, SurfaceKind};
use race_support::*;

const TRACKS: [&str; 2] = ["raceway", "monza"];
const TILE: f64 = 16.0;
const NO_RECORDS: RaceRecords = RaceRecords {
    lap_ms: 0.0,
    race_ms: 0.0,
};

fn racer(os: &OfficeState, track: &RaceTrack, k: i32, level: f64) -> KartInput {
    let w = KartWorld {
        tile_map: &os.tile_map,
        blocked_tiles: &os.blocked_tiles,
        walls: os.walls(),
        track,
    };
    racer_input(&os.karts[&k], &w, RacerSkill { level })
}

/// A lone driver, in a race of one, lights still red.
fn alone(zone: &str, name: &str) -> (OfficeState, RaceTrack, i32) {
    let mut os = world(zone);
    let track = os.race_track().expect("a track").clone();
    let (_, k) = driver(&mut os, name);
    os.set_race_setup(&RaceSetupPatch {
        bots: Some(0.0),
        ..Default::default()
    });
    assert!(os.start_race(None, NO_RECORDS), "the race would not start");
    (os, track, k)
}

struct Run {
    finished: bool,
    seconds: f64,
    mean_speed: f64,
    falls: u32,
    wrong_way_sec: f64,
    rescues: u32,
    off_road_sec: f64,
}

/// One race of one driven by the computer driver at `level` (`drive`).
fn drive(zone: &str, level: f64) -> Run {
    let (mut os, track, k) = alone(zone, &format!("Line-{zone}-{level}"));
    let (mut n, mut falls, mut sum, mut samples, mut wrong, mut off, mut rescues) = (0usize, 0, 0.0, 0usize, 0, 0, 0);
    let mut was_rescued = false;
    let mut last = kart(&os, k).state;
    let max = (240.0 / DT).round() as usize;
    while !kart(&os, k).finished && n < max {
        if os.race_info().phase != RacePhase::Countdown {
            let input = racer(&os, &track, k, level);
            kart_mut(&mut os, k).input = input;
            let kt = kart(&os, k);
            sum += hypot(kt.vx, kt.vy);
            samples += 1;
        }
        tick(&mut os);
        let kt = kart(&os, k);
        if kt.state == KartState::Fall && last != KartState::Fall {
            falls += 1;
        }
        if kt.wrong_way {
            wrong += 1;
        }
        if kt.rescue_ms > 0.0 && !was_rescued {
            rescues += 1;
        }
        was_rescued = kt.rescue_ms > 0.0;
        if is_rough(&track, (kt.x / TILE).floor() as i32, (kt.y / TILE).floor() as i32) {
            off += 1;
        }
        last = kt.state;
        n += 1;
    }
    Run {
        finished: kart(&os, k).finished,
        seconds: n as f64 * DT,
        mean_speed: sum / samples.max(1) as f64,
        falls,
        wrong_way_sec: wrong as f64 * DT,
        rescues,
        off_road_sec: off as f64 * DT,
    }
}

/// A quick driver carries most of the car through every committed track.
#[test]
fn a_quick_driver_carries_most_of_the_car_through_every_committed_track() {
    for zone in TRACKS {
        let run = drive(zone, 1.0);
        let share = run.mean_speed / KART_MAX_SPEED_PX_PER_SEC;
        assert!(run.finished, "{zone}: never finished ({} s)", run.seconds);
        assert_eq!(run.falls, 0, "{zone}: fell off {} time(s)", run.falls);
        assert!(share > 0.9, "{zone}: averaged only {:.0} % of top speed", share * 100.0);
    }
}

/// A quick driver never has to use the grass.
#[test]
fn a_quick_driver_never_has_to_use_the_grass() {
    for zone in TRACKS {
        let run = drive(zone, 1.0);
        assert!(run.finished);
        assert_eq!(
            format!("{:.1}", run.off_road_sec),
            "0.0",
            "{zone}: {} s off the road",
            run.off_road_sec
        );
    }
}

/// Skill orders the field, and the cautious one still gets round.
#[test]
fn skill_orders_the_field_and_the_cautious_one_still_gets_round() {
    for zone in TRACKS {
        let (quick, middling, slow) = (drive(zone, 1.0), drive(zone, 0.6), drive(zone, 0.3));
        for (name, run) in [("middling", &middling), ("slow", &slow)] {
            assert!(run.finished, "{zone}: the {name} driver never finished");
            assert_eq!(run.falls, 0, "{zone}: the {name} driver fell off");
        }
        assert!(
            quick.seconds < middling.seconds && middling.seconds < slow.seconds,
            "{zone}: skill did not order the field — {} / {} / {}",
            quick.seconds,
            middling.seconds,
            slow.seconds
        );
        assert!(slow.seconds < quick.seconds * 1.5, "{zone}: the slow driver crawled");
    }
}

/// The wrong-way warning never fires on a lap driven properly.
#[test]
fn the_wrong_way_warning_never_fires_on_a_lap_driven_properly() {
    for zone in TRACKS {
        let run = drive(zone, 1.0);
        assert!(run.finished);
        assert_eq!(
            format!("{:.1}", run.wrong_way_sec),
            "0.0",
            "{zone}: warned for {} s",
            run.wrong_way_sec
        );
        assert_eq!(
            run.rescues, 0,
            "{zone}: put back on track {} time(s) on a clean lap",
            run.rescues
        );
    }
}

/// A car parked anywhere round the lap sets off without a warning.
#[test]
fn a_car_parked_anywhere_round_the_lap_sets_off_without_a_warning() {
    for zone in TRACKS {
        let track = world(zone).race_track().unwrap().clone();
        for gate in &track.gates {
            let mut os = world(zone);
            let to = &track.gates[(gate.index + 1) % track.gates.len()];
            let at = Tile::new(
                ((gate.x + to.x) / 2.0 / TILE).floor() as i32,
                ((gate.y + to.y) / 2.0 / TILE).floor() as i32,
            );
            let d = os.add_player(
                Some("char_0"),
                Some("Parked"),
                Some(at),
                Some(&format!("parked-{zone}-{}", gate.index)),
            );
            let k = kart_of_owner(&os, d);
            let (kx, ky, kg) = (kart(&os, k).x, kart(&os, k).y, kart(&os, k).gate);
            assert_eq!(
                kg,
                gate_behind(&track, kx, ky),
                "{zone}: the car at gate {} is on another leg",
                gate.index
            );
            (
                os.characters.get_mut(&d).unwrap().x,
                os.characters.get_mut(&d).unwrap().y,
            ) = (kx, ky);
            assert!(
                os.board_kart(d, None, None),
                "{zone}: could not board at gate {}",
                gate.index
            );
            let (mut warned, mut rescued) = (0, 0);
            for _ in 0..(4.0 / DT).round() as usize {
                let input = racer(&os, &track, k, 1.0);
                kart_mut(&mut os, k).input = input;
                tick(&mut os);
                if kart(&os, k).wrong_way {
                    warned += 1;
                }
                if kart(&os, k).rescue_ms > 0.0 {
                    rescued += 1;
                }
            }
            assert_eq!(warned, 0, "{zone}: gate {} — warned on a clean start", gate.index);
            assert_eq!(
                rescued, 0,
                "{zone}: gate {} — put back on a track it never left",
                gate.index
            );
        }
    }
}

/// A gate cell reads its own leg, and no grid slot has passed the line.
#[test]
fn a_gate_cell_reads_its_own_leg_and_no_grid_slot_has_passed_the_line() {
    for zone in TRACKS {
        let os = world(zone);
        let track = os.race_track().unwrap();
        for g in &track.gates {
            assert_eq!(
                gate_behind(track, g.x, g.y),
                g.index,
                "{zone}: gate {} is not its own leg",
                g.index
            );
        }
        for s in &track.grid {
            assert_ne!(
                gate_behind(track, s.0, s.1),
                0,
                "{zone}: a grid slot has crossed the line"
            );
        }
    }
}

/// A car driven backwards is still warned.
#[test]
fn a_car_driven_backwards_is_still_warned() {
    let (mut os, track, k) = alone("raceway", "Backwards");
    until_lights_out(&mut os);
    for _ in 0..(3.0 / DT).round() as usize {
        let input = racer(&os, &track, k, 1.0);
        kart_mut(&mut os, k).input = input;
        tick(&mut os);
    }
    assert!(
        !kart(&os, k).wrong_way,
        "three clean seconds already tripped the warning"
    );
    {
        let kt = kart_mut(&mut os, k);
        kt.heading = wrap_angle(kt.heading + PI);
        (kt.vx, kt.vy) = (0.0, 0.0);
    }
    for _ in 0..(4.0 / DT).round() as usize {
        kart_mut(&mut os, k).input = KartInput { throttle: 1, steer: 0 };
        tick(&mut os);
        if kart(&os, k).wrong_way {
            break;
        }
    }
    assert!(
        kart(&os, k).wrong_way,
        "a kart driven back down the course was not warned"
    );
}

/// Every circuit has boost pads, on its road and clear of its grid.
#[test]
fn every_circuit_has_boost_pads_on_its_road_and_clear_of_its_grid() {
    for zone in TRACKS {
        let os = world(zone);
        let l = &os.layout;
        let pads: Vec<u32> = l
            .surfaces
            .as_ref()
            .and_then(|s| s.get(&SurfaceKind::Boost))
            .cloned()
            .unwrap_or_default();
        assert!(pads.len() >= 8, "{zone}: only {} boost cells", pads.len());
        let track = os.race_track().unwrap();
        let cols = l.cols as u32;
        for &cell in &pads {
            let (c, r) = ((cell % cols) as i32, (cell / cols) as i32);
            assert!(
                !is_rough(track, c, r),
                "{zone}: a pad at ({c}, {r}) is off the racing surface"
            );
        }
        let slots: Vec<(i32, i32)> = l
            .tile_actions()
            .iter()
            .enumerate()
            .filter(|(_, a)| matches!(a, Some(Action::RaceStart { .. })))
            .map(|(i, _)| (i as i32 % l.cols, i as i32 / l.cols))
            .collect();
        assert!(!slots.is_empty(), "{zone}: no grid to measure against");
        let mut nearest = f64::INFINITY;
        for &cell in &pads {
            let (c, r) = ((cell % cols) as i32, (cell / cols) as i32);
            for s in &slots {
                nearest = nearest.min(hypot((s.0 - c) as f64, (s.1 - r) as f64));
            }
        }
        assert!(
            nearest > 12.0,
            "{zone}: a boost pad is {nearest:.0} tiles from a grid slot"
        );
    }
}

/// Every gate is one cell thick and still unbroken.
#[test]
fn every_gate_is_one_cell_thick_and_still_unbroken() {
    for zone in TRACKS {
        let os = world(zone);
        let track = os.race_track().unwrap();
        for (i, gate) in track.gates.iter().enumerate() {
            let cells = &gate.tiles;
            assert!(cells.len() > 3, "{zone} gate {i} is only {} cells wide", cells.len());
            let have: HashSet<(i32, i32)> = cells.iter().copied().collect();
            let mut seen: HashSet<(i32, i32)> = HashSet::from([cells[0]]);
            let mut queue = vec![cells[0]];
            while let Some((c, r)) = queue.pop() {
                for (dc, dr) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let k = (c + dc, r + dr);
                    if have.contains(&k) && seen.insert(k) {
                        queue.push(k);
                    }
                }
            }
            assert_eq!(
                seen.len(),
                have.len(),
                "{zone} gate {i} is in pieces a kart could pass between"
            );
            let n = cells.len() as f64;
            let mx = cells.iter().map(|p| p.0 as f64).sum::<f64>() / n;
            let my = cells.iter().map(|p| p.1 as f64).sum::<f64>() / n;
            let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
            for &(c, r) in cells {
                let (dx, dy) = (c as f64 - mx, r as f64 - my);
                sxx += dx * dx;
                sxy += dx * dy;
                syy += dy * dy;
            }
            let th = 0.5 * atan2(2.0 * sxy, sxx - syy);
            let (ax, ay) = (cos(th), sin(th));
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for &(c, r) in cells {
                let across = (c as f64 - mx) * -ay + (r as f64 - my) * ax;
                lo = lo.min(across);
                hi = hi.max(across);
            }
            assert!(
                hi - lo < 1.6,
                "{zone} gate {i} is {:.2} tiles thick — drawn twice?",
                hi - lo
            );
        }
    }
}

/// A lap driven on the verge still passes every gate.
#[test]
fn a_lap_driven_on_the_verge_still_passes_every_gate() {
    for zone in TRACKS {
        let (mut os, track, k) = alone(zone, &format!("Wide-{zone}"));
        until_lights_out(&mut os);
        let n = track.gates.len();
        for g in 1..=n {
            let gate = &track.gates[g % n];
            let on_verge = gate.tiles.iter().copied().find(|&(c, r)| is_rough(&track, c, r));
            let drivable =
                |os: &OfficeState, c: i32, r: i32| os.tile_map.get(c, r) != -1 && !os.blocked_tiles.contains(c, r);
            let to = match on_verge {
                None => {
                    let escape = gate.tiles.iter().any(|&(c, r)| {
                        [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dc, dr)| {
                            drivable(&os, c + dc, r + dr)
                                && !gate.tiles.contains(&(c + dc, r + dr))
                                && is_rough(&track, c + dc, r + dr)
                        })
                    });
                    assert!(
                        !escape,
                        "{zone}: gate {} has no verge but there is verge beside it",
                        gate.index
                    );
                    (gate.x, gate.y)
                }
                Some((c, r)) => (c as f64 * 16.0 + 8.0, r as f64 * 16.0 + 8.0),
            };
            {
                let kt = kart_mut(&mut os, k);
                (kt.x, kt.y, kt.vx, kt.vy) = (to.0, to.1, 0.0, 0.0);
                kt.input = KartInput { throttle: 0, steer: 0 };
            }
            tick(&mut os);
            assert_eq!(
                kart(&os, k).gate,
                gate.index,
                "{zone}: crossing gate {} did not count",
                gate.index
            );
        }
        assert_eq!(
            kart(&os, k).lap,
            1,
            "{zone}: a full lap on the verge did not complete a lap"
        );
    }
}
