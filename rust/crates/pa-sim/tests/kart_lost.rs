//! server/src/kartLost.int.test.ts — a car getting nowhere is put back on the road; a car driving
//! well is never touched. Driven through OfficeState on both committed circuits.

mod common;
mod race_support;

use std::f64::consts::PI;

use pa_race::constants::{KART_LOST_SEC, KART_RESCUE_NOTICE_SEC, KART_WRONG_WAY_SEC, TILE_SIZE};
use pa_race::jsmath::{atan2, hypot};
use pa_race::kart::{KartInput, KartState, KartWorld};
use pa_race::race_state::{RacePhase, RaceRecords};
use pa_race::racer_driver::{RacerSkill, racer_input};
use pa_race::track::{RaceTrack, gate_behind, is_rough, next_point};
use pa_sim::OfficeState;
use pa_sim::engine::office_state::RaceSetupPatch;
use pa_sim::layout::tile_map::is_walkable;
use race_support::*;

const TRACKS: [&str; 2] = ["raceway", "monza"];

struct Sim {
    os: OfficeState,
    track: RaceTrack,
    k: i32,
}

impl Sim {
    fn kart(&self) -> &pa_race::kart::Kart {
        &self.os.karts[&self.k]
    }
    fn kart_mut(&mut self) -> &mut pa_race::kart::Kart {
        self.os.karts.get_mut(&self.k).unwrap()
    }
    fn tick(&mut self) {
        tick(&mut self.os);
    }
    /// The computer driver's input for this car, as the tests drive with it.
    fn racer(&self, level: f64) -> KartInput {
        let w = KartWorld {
            tile_map: &self.os.tile_map,
            blocked_tiles: &self.os.blocked_tiles,
            walls: self.os.walls(),
            track: &self.track,
        };
        racer_input(self.kart(), &w, RacerSkill { level })
    }
}

/// One person in their car on the grid of `zone`, a race of one under way (`seated`).
fn seated(zone: &str) -> Sim {
    let mut os = world(zone);
    let track = os.race_track().expect("a track").clone();
    let (_, k) = driver(&mut os, &format!("Lost-{zone}"));
    os.set_race_setup(&RaceSetupPatch {
        bots: Some(0.0),
        ..Default::default()
    });
    assert!(
        os.start_race(
            None,
            RaceRecords {
                lap_ms: 0.0,
                race_ms: 0.0
            }
        ),
        "the race would not start"
    );
    until_lights_out(&mut os);
    Sim { os, track, k }
}

/// Hold an input; the time at which the car JUMPED (> 2 tiles in one tick), or -1.
fn hold_until_moved(sim: &mut Sim, input: KartInput, seconds: f64) -> f64 {
    let mut last = (sim.kart().x, sim.kart().y);
    for i in 0..(seconds / DT).round() as usize {
        sim.kart_mut().input = input;
        sim.tick();
        let k = sim.kart();
        if hypot(k.x - last.0, k.y - last.1) > TILE_SIZE * 2.0 {
            return i as f64 * DT;
        }
        last = (k.x, k.y);
    }
    -1.0
}

fn on_road(sim: &Sim, x: f64, y: f64) -> bool {
    let (c, r) = ((x / TILE_SIZE).floor() as i32, (y / TILE_SIZE).floor() as i32);
    is_walkable(c, r, &sim.os.tile_map, &sim.os.blocked_tiles) && !is_rough(&sim.track, c, r)
}

/// A walkable cell next to something solid, near the grid, facing into it (`barrierNear`).
fn barrier_near(sim: &Sim) -> (f64, f64, f64) {
    let (fc, fr) = (
        (sim.kart().x / TILE_SIZE).floor() as i32,
        (sim.kart().y / TILE_SIZE).floor() as i32,
    );
    let w = |c, r| is_walkable(c, r, &sim.os.tile_map, &sim.os.blocked_tiles);
    for r in 2..40i32 {
        for dr in -r..=r {
            for dc in -r..=r {
                if dc.abs().max(dr.abs()) != r {
                    continue;
                }
                let (c, rw) = (fc + dc, fr + dr);
                if !w(c, rw) {
                    continue;
                }
                for (ox, oy, h) in [(1, 0, 0.0), (-1, 0, PI), (0, 1, PI / 2.0), (0, -1, -PI / 2.0)] {
                    if w(c + ox, rw + oy) {
                        continue;
                    }
                    return (
                        c as f64 * TILE_SIZE + TILE_SIZE / 2.0,
                        rw as f64 * TILE_SIZE + TILE_SIZE / 2.0,
                        h,
                    );
                }
            }
        }
    }
    panic!("no barrier anywhere near the grid to wedge a car against");
}

fn wedge(sim: &mut Sim) {
    let (x, y, h) = barrier_near(sim);
    let k = sim.kart_mut();
    (k.x, k.y, k.heading, k.vx, k.vy) = (x, y, h, 0.0, 0.0);
}

/// A car wedged against a barrier with the throttle down is put back on the road.
#[test]
fn a_car_wedged_against_a_barrier_with_the_throttle_down_is_put_back_on_the_road() {
    for zone in TRACKS {
        let mut sim = seated(zone);
        wedge(&mut sim);
        let moved = hold_until_moved(&mut sim, KartInput { throttle: 1, steer: 0 }, KART_LOST_SEC + 1.5);
        assert!(moved >= 0.0, "{zone}: never recovered");
        assert!(
            (KART_LOST_SEC - 3.0 * DT..=KART_LOST_SEC + 1.0).contains(&moved),
            "{zone}: recovered after {moved}"
        );
        assert!(
            on_road(&sim, sim.kart().x, sim.kart().y),
            "{zone}: put back onto rough ground"
        );
        assert_eq!(
            sim.kart().lost_ms,
            0.0,
            "{zone}: the counter was not cleared with the rescue"
        );
    }
}

/// A car driven back down the road is warned, then put back facing the right way.
#[test]
fn a_car_driven_back_down_the_road_is_warned_then_put_back_facing_the_right_way() {
    let mut sim = seated("monza");
    let g = sim.kart().gate;
    let gate = (sim.track.gates[g].x, sim.track.gates[g].y);
    let target = next_point(&sim.track, g);
    {
        let k = sim.kart_mut();
        (k.x, k.y) = gate;
        k.heading = atan2(gate.1 - target.1, gate.0 - target.0);
    }
    let gap_before = hypot(target.0 - gate.0, target.1 - gate.1);
    let (mut warned_at, mut rescued_at, mut peak) = (-1.0, -1.0, 0.0f64);
    for i in 0..((KART_LOST_SEC + 1.5) / DT).round() as usize {
        let back = next_point(&sim.track, sim.kart().gate);
        let k = sim.kart();
        let away = atan2(k.y - back.1, k.x - back.0);
        let off = ((away - k.heading + PI * 3.0) % (PI * 2.0)) - PI;
        let steer = if off.abs() < 0.05 {
            0
        } else if off > 0.0 {
            1
        } else {
            -1
        };
        sim.kart_mut().input = KartInput { throttle: 1, steer };
        sim.tick();
        let t = i as f64 * DT;
        if warned_at < 0.0 && sim.kart().wrong_way {
            warned_at = t;
        }
        if rescued_at < 0.0 && peak >= (KART_LOST_SEC - 2.0 * DT) * 1000.0 && sim.kart().lost_ms == 0.0 {
            rescued_at = t;
        }
        peak = peak.max(sim.kart().lost_ms);
        if rescued_at >= 0.0 {
            break;
        }
    }
    assert!(warned_at >= 0.0, "never called the wrong way");
    assert!(
        warned_at >= KART_WRONG_WAY_SEC * 0.8,
        "the warning came after only {warned_at}"
    );
    assert!(rescued_at >= 0.0, "never put back");
    assert!(rescued_at >= KART_LOST_SEC - 3.0 * DT, "put back after {rescued_at}");
    assert!(!sim.kart().wrong_way, "the warning survived the rescue");
    assert!(on_road(&sim, sim.kart().x, sim.kart().y), "put back onto rough ground");
    let next = next_point(&sim.track, sim.kart().gate);
    let k = sim.kart();
    let want = atan2(next.1 - k.y, next.0 - k.x);
    let off = (((k.heading - want + PI * 3.0) % (PI * 2.0)) - PI).abs();
    assert!(
        off < 0.05,
        "put back facing {}° away from the next gate",
        off * 180.0 / PI
    );
    let gap_after = hypot(next.0 - k.x, next.1 - k.y);
    assert!(gap_after >= gap_before - TILE_SIZE, "the rescue gained ground");
}

/// Skipping a checkpoint does not turn the car round in the eyes of the warning.
#[test]
fn skipping_a_checkpoint_does_not_turn_the_car_round_in_the_eyes_of_the_warning() {
    for zone in TRACKS {
        let mut sim = seated(zone);
        let (mut stale, mut steepest) = (0, 0.0f64);
        let n = sim.track.gates.len();
        for gi in 0..n {
            let skipped = (sim.track.gates[gi].index + 1) % n;
            let from = (sim.track.gates[skipped].x, sim.track.gates[skipped].y);
            let to = next_point(&sim.track, skipped);
            let len = hypot(to.0 - from.0, to.1 - from.1);
            {
                let k = sim.kart_mut();
                k.x = from.0 + (to.0 - from.0) / len * TILE_SIZE * 3.0;
                k.y = from.1 + (to.1 - from.1) / len * TILE_SIZE * 3.0;
                k.heading = atan2(to.1 - from.1, to.0 - from.0);
                k.gate = gi;
                (k.vx, k.vy, k.lost_ms, k.wrong_ms, k.wrong_way, k.rescue_ms) = (0.0, 0.0, 0.0, 0.0, false, 0.0);
                (k.anchor_x, k.anchor_y) = (k.x, k.y);
            }
            if gate_behind(&sim.track, sim.kart().x, sim.kart().y) == sim.kart().gate {
                continue;
            }
            stale += 1;
            let stuck_at = gi;
            let mut warned = 0;
            for _ in 0..(4.0 / DT).round() as usize {
                let input = sim.racer(1.0);
                sim.kart_mut().input = input;
                sim.tick();
                let k = sim.kart();
                if k.wrong_way {
                    warned += 1;
                }
                let speed = hypot(k.vx, k.vy);
                if speed > 120.0 {
                    let og = &sim.track.gates[stuck_at];
                    let oa = next_point(&sim.track, stuck_at);
                    let (lx, ly) = (oa.0 - og.x, oa.1 - og.y);
                    let c = (k.vx * lx + k.vy * ly) / (speed * hypot(lx, ly));
                    steepest = steepest.max(c.clamp(-1.0, 1.0).acos());
                }
            }
            assert_eq!(
                warned, 0,
                "{zone}: a car that skipped gate {skipped} was warned while driving on"
            );
        }
        assert!(stale >= 8, "{zone}: only {stale} gates could be skipped");
        assert!(
            steepest > 110.0 * PI / 180.0,
            "{zone}: the stale reference was never worse than {steepest}"
        );
    }
}

/// A car that keeps twitching against the barrier is still rescued.
#[test]
fn a_car_that_keeps_twitching_against_the_barrier_is_still_rescued() {
    let mut sim = seated("raceway");
    wedge(&mut sim);
    let mut rescued = -1.0;
    let mut last = (sim.kart().x, sim.kart().y);
    for i in 0..(25.0 / DT).round() as usize {
        let t = (i as f64 * DT) % 0.65;
        sim.kart_mut().input = KartInput {
            throttle: if t < 0.5 { 1 } else { 0 },
            steer: 0,
        };
        sim.tick();
        let k = sim.kart();
        if hypot(k.x - last.0, k.y - last.1) > TILE_SIZE * 2.0 {
            rescued = i as f64 * DT;
            break;
        }
        last = (k.x, k.y);
    }
    assert!(rescued >= 0.0, "a car twitching against a barrier was never rescued");
    assert!(on_road(&sim, sim.kart().x, sim.kart().y), "put back onto rough ground");
}

/// A car that is put back says so, briefly.
#[test]
fn a_car_that_is_put_back_says_so_briefly() {
    let mut sim = seated("monza");
    assert_eq!(sim.kart().rescue_ms, 0.0);
    wedge(&mut sim);
    let moved = hold_until_moved(&mut sim, KartInput { throttle: 1, steer: 0 }, KART_LOST_SEC + 1.5);
    assert!(moved >= 0.0, "the wedged car was never put back");
    assert!(sim.kart().rescue_ms > 0.0, "the car was put back without a word");
    for _ in 0..((KART_RESCUE_NOTICE_SEC + 0.5) / DT).round() as usize {
        sim.kart_mut().input = KartInput { throttle: 0, steer: 0 };
        sim.tick();
    }
    assert_eq!(sim.kart().rescue_ms, 0.0, "the notice never cleared");
}

/// A short reverse is not being lost.
#[test]
fn a_short_reverse_is_not_being_lost() {
    let mut sim = seated("raceway");
    let moved = hold_until_moved(&mut sim, KartInput { throttle: -1, steer: 0 }, KART_LOST_SEC * 0.8);
    assert_eq!(moved, -1.0, "a car reversing for a moment was put back after {moved}");
}

/// The field is never picked up off the grid while the lights are still red.
#[test]
fn the_field_is_never_picked_up_off_the_grid_while_the_lights_are_still_red() {
    let mut os = world("monza");
    driver(&mut os, "Grid");
    assert!(os.start_race(
        None,
        RaceRecords {
            lap_ms: 0.0,
            race_ms: 0.0
        }
    ));
    let before: Vec<(i32, f64, f64)> = os.karts.values().map(|k| (k.id, k.x, k.y)).collect();
    let mut held = 0;
    while os.race_info().phase == RacePhase::Countdown && (held as f64) < 30.0 / DT {
        for k in os.karts.values_mut() {
            k.input = KartInput { throttle: 1, steer: 0 };
        }
        tick(&mut os);
        held += 1;
        if os.race_info().phase != RacePhase::Countdown {
            break;
        }
        for &(id, x, y) in &before {
            let k = &os.karts[&id];
            assert!(hypot(k.x - x, k.y - y) < 1.0, "kart {id} moved while the grid was held");
            assert_eq!(k.lost_ms, 0.0, "kart {id} was counted as lost on the grid");
        }
    }
    assert!(held as f64 * DT > 1.0, "nothing was held");
}

/// A clean run is never rescued — the only jumps are the falls.
#[test]
fn a_clean_run_is_never_rescued_the_only_jumps_are_the_falls() {
    for zone in TRACKS {
        for level in [2.0, 0.0] {
            let mut sim = seated(zone);
            let (mut jumps, mut falls, mut wrong) = (0, 0, 0);
            let mut last = (sim.kart().x, sim.kart().y);
            let mut was_falling = false;
            for _ in 0..(90.0 / DT).round() as usize {
                let input = sim.racer(level);
                sim.kart_mut().input = input;
                sim.tick();
                let k = sim.kart();
                if hypot(k.x - last.0, k.y - last.1) > TILE_SIZE * 3.0 {
                    jumps += 1;
                }
                if k.state == KartState::Fall && !was_falling {
                    falls += 1;
                }
                if k.wrong_way {
                    wrong += 1;
                }
                was_falling = k.state == KartState::Fall;
                last = (k.x, k.y);
            }
            assert_eq!(
                jumps, falls,
                "{zone} at skill {level}: {jumps} teleports against {falls} falls"
            );
            assert_eq!(wrong, 0, "{zone} at skill {level}: the warning came up on a clean run");
            assert!(sim.kart().lap >= 1, "{zone} at skill {level}: no lap completed");
        }
    }
}
