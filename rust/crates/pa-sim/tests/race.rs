//! The OfficeState half of server/src/race.int.test.ts — the race as the ENGINE runs it on the
//! committed raceway (and a hand-built stage). The pure race-machine tests live in pa-race.

mod common;
mod race_support;

use pa_race::constants::{KART_WRONG_WAY_SEC, RACE_TICK_HZ, TILE_SIZE};
use pa_race::jsmath::{atan2, cos, hypot, sin};
use pa_race::kart::{KartInput, KartState, KartWorld, create_kart, update_lost};
use pa_race::race_state::{RACE_GREEN_MS, RacePhase, RaceRecords, racing};
use pa_race::track::race_track;
use pa_sim::OfficeState;
use pa_sim::types::ControllerKind;
use race_support::*;

const NO_RECORDS: RaceRecords = RaceRecords {
    lap_ms: 0.0,
    race_ms: 0.0,
};

fn start(os: &mut OfficeState) -> bool {
    os.start_race(None, NO_RECORDS)
}

/// Put the kart on a point and let one tick see it there (`carryTo`).
fn carry_to(os: &mut OfficeState, k: i32, p: (f64, f64)) {
    let kart = kart_mut(os, k);
    (kart.x, kart.y, kart.vx, kart.vy) = (p.0, p.1, 0.0, 0.0);
    kart.input = KartInput { throttle: 0, steer: 0 };
    tick(os);
}

/// The centre of one TILE a gate covers (`onGate`) — a gate's own centre may be off its tiles.
fn on_gate(os: &OfficeState, gate: usize) -> (f64, f64) {
    let (c, r) = os.race_track().unwrap().gates[gate].tiles[0];
    (c as f64 * TILE_SIZE + 8.0, r as f64 * TILE_SIZE + 8.0)
}

/// With no race running a kart laps for ever and finishes nothing.
#[test]
fn with_no_race_running_a_kart_laps_for_ever_and_finishes_nothing() {
    let mut os = world("raceway");
    let (_, k) = driver(&mut os, "Cruiser");
    assert_eq!(os.race_info().phase, RacePhase::Idle);
    let track = os.race_track().unwrap().clone();
    let circuits = track.laps as i32 + 2;
    for _ in 0..circuits {
        for g in &track.gates {
            carry_to(&mut os, k, (g.x, g.y));
        }
    }
    let kart = kart(&os, k);
    // Parked BEHIND the line, so the first visit to gate 0 closes the run up.
    assert_eq!(
        kart.gate,
        track.gates.len() - 1,
        "the car was not parked behind the line"
    );
    assert_eq!(kart.lap, circuits);
    assert!(kart.lap > track.laps as i32, "the lap limit still bit");
    assert!(!kart.finished, "a kart finished a race nobody started");
    assert_eq!(os.race_info().phase, RacePhase::Idle);
    assert!(!racing(os.race_info(), k));
}

/// Starting a race gathers every driven kart onto the grid and holds it there.
#[test]
fn starting_a_race_gathers_every_driven_kart_onto_the_grid_and_holds_it_there() {
    let mut os = world("raceway");
    let track = os.race_track().unwrap().clone();
    let karts: Vec<i32> = (0..3).map(|i| driver(&mut os, &format!("Racer{i}")).1).collect();
    {
        let k0 = kart_mut(&mut os, karts[0]);
        (k0.x, k0.y, k0.lap) = (track.gates[2].x, track.gates[2].y, 7);
    }
    assert!(start(&mut os));
    assert_eq!(os.race_info().phase, RacePhase::Countdown);
    let countdown_ms = os.race_info().timer_ms;
    assert_eq!(
        countdown_ms,
        os.race_setup().countdown_sec * 1000.0 + RACE_GREEN_MS,
        "the lights ignore the setting"
    );
    assert_eq!(os.race_info().entries.len(), 3 + os.race_setup().bots as usize);
    for &k in &karts {
        let kart = kart(&os, k);
        assert_eq!(kart.lap, 0, "a kart brought its old lap count into the race");
        assert!(
            track.grid.iter().any(|s| hypot(s.0 - kart.x, s.1 - kart.y) < 1.0),
            "not gathered onto the grid"
        );
    }
    for &k in &karts {
        kart_mut(&mut os, k).input = KartInput { throttle: 1, steer: 0 };
    }
    let before = (kart(&os, karts[0]).x, kart(&os, karts[0]).y);
    ticks(&mut os, ((countdown_ms / 1000.0 - 0.2) / DT).round() as usize);
    assert_eq!(os.race_info().phase, RacePhase::Countdown, "the countdown ended early");
    assert_eq!(
        (kart(&os, karts[0]).x, kart(&os, karts[0]).y),
        before,
        "a kart moved before the lights"
    );
    ticks(&mut os, (0.6 / DT).round() as usize);
    assert_eq!(os.race_info().phase, RacePhase::Racing);
    let k0 = kart(&os, karts[0]);
    assert!(
        hypot(k0.x - before.0, k0.y - before.1) > 4.0,
        "the lights went out and nobody moved"
    );
}

/// Calling a race off hands the track straight back.
#[test]
fn calling_a_race_off_hands_the_track_straight_back() {
    let mut os = world("raceway");
    let (_, k) = driver(&mut os, "Quitter");
    assert!(start(&mut os));
    kart_mut(&mut os, k).finished = true;
    os.abandon_race();
    assert_eq!(os.race_info().phase, RacePhase::Idle);
    assert!(
        !kart(&os, k).finished,
        "an abandoned race left a kart marked as finished"
    );
    assert!(start(&mut os), "the refusal is about a RUNNING race, not a cooldown");
}

/// A race is refused where there is no track.
#[test]
fn a_race_is_refused_where_there_is_no_track() {
    let mut l = common::layout("raceway");
    l.tile_actions = Some(vec![]);
    let mut plain = of_layout(l);
    assert!(plain.race_track().is_none());
    assert!(!start(&mut plain));
    assert_eq!(plain.race_info().phase, RacePhase::Idle);
}

/// Replacing the map ends a race that was running on the old one.
#[test]
fn replacing_the_map_ends_a_race_that_was_running_on_the_old_one() {
    let mut os = world("raceway");
    driver(&mut os, "Pusher");
    assert!(start(&mut os));
    let l = os.layout.clone();
    os.rebuild_from_layout(l, None);
    assert_eq!(os.race_info().phase, RacePhase::Idle);
    assert_eq!(os.race_info().entries.len(), 0);
}

/// The grid is filled with computer drivers, and they leave with the race.
#[test]
fn the_grid_is_filled_with_computer_drivers_and_they_leave_with_the_race() {
    let mut os = world("raceway");
    let slots = os.race_track().unwrap().grid.len();
    let (human, _) = driver(&mut os, "Human");
    let before = os.characters.len();
    let wanted = os.race_setup().bots as usize;
    assert!(
        wanted > 0 && wanted < slots,
        "the default field is {wanted} of {slots} slots"
    );
    assert!(start(&mut os));
    let field: Vec<i32> = os.karts.values().filter_map(|k| k.driver_id).collect();
    assert_eq!(field.len(), wanted + 1);
    assert_eq!(os.characters.len(), before + wanted, "the opponents were not spawned");
    let mut skills = Vec::new();
    for d in &field {
        let who = os.characters.get(d).expect("a kart has a driver that does not exist");
        if *d == human {
            continue;
        }
        assert_eq!(who.controller, ControllerKind::Racer);
        assert!(who.racer_skill.unwrap_or(0.0) > 0.0);
        skills.push(who.racer_skill.unwrap().to_bits());
    }
    skills.sort();
    skills.dedup();
    assert!(skills.len() > 1, "every opponent is exactly as quick as the others");
    os.abandon_race();
    assert_eq!(os.characters.len(), before, "the opponents outlived the race");
    assert_eq!(os.karts.values().filter(|k| k.driver_id.is_some()).count(), 1);
}

/// A computer driver gets round the circuit on its own.
#[test]
fn a_computer_driver_gets_round_the_circuit_on_its_own() {
    let mut os = world("raceway");
    let (human, k) = driver(&mut os, "Human");
    assert!(start(&mut os));
    let bots: Vec<i32> = os
        .karts
        .values()
        .filter(|b| b.driver_id.is_some() && b.driver_id != Some(human))
        .map(|b| b.id)
        .collect();
    assert!(bots.len() >= 4, "only {} opponents", bots.len());
    until_lights_out(&mut os);
    let mut places = Vec::new();
    let mut home = 0;
    for _ in 0..(200.0 / DT).round() as usize {
        kart_mut(&mut os, k).input = KartInput { throttle: 0, steer: 0 };
        tick(&mut os);
        let all = bots.iter().all(|b| os.karts.get(b).is_some_and(|k| k.finished));
        if os.race_info().phase != RacePhase::Racing || all {
            for b in &bots {
                if os.karts.get(b).is_some_and(|k| k.finished) {
                    home += 1;
                    places.push(os.race_info().entry(*b).map_or(0, |e| e.place));
                }
            }
            break;
        }
    }
    assert!(
        home >= bots.len().div_ceil(2),
        "only {home} of {} opponents finished",
        bots.len()
    );
    let mut uniq = places.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), places.len(), "two opponents share a place: {places:?}");
    assert_eq!(places.iter().min(), Some(&1), "nobody came first");
}

/// A driver who leaves mid-race retires, so the race can still end.
#[test]
fn a_driver_who_leaves_mid_race_retires_so_the_race_can_still_end() {
    let mut os = world("raceway");
    let (d, k) = driver(&mut os, "Leaver");
    assert!(start(&mut os));
    let field = os.race_info().entries.len();
    assert!(field > 1);
    until_lights_out(&mut os);
    os.remove_player(d);
    tick(&mut os);
    assert!(!os.race_info().has_entry(k), "the empty kart is still in the race");
    assert_eq!(os.race_info().entries.len(), field - 1);
    assert!(!os.karts.contains_key(&k), "the car outlived its driver");
    let cap = (180.0 / DT).round() as usize;
    let mut n = 0;
    while os.race_info().phase == RacePhase::Racing && n < cap {
        tick(&mut os);
        n += 1;
    }
    assert!(n < cap, "the race never ended after its only human left");
    while os.race_info().phase != RacePhase::Idle {
        tick(&mut os);
    }
    assert_eq!(
        os.characters
            .values()
            .filter(|c| c.controller == ControllerKind::Racer)
            .count(),
        0
    );
}

/// Driving backwards is warned about, and a hairpin taken correctly is not.
#[test]
fn driving_backwards_is_warned_about_and_a_hairpin_taken_correctly_is_not() {
    let dt = 1.0 / RACE_TICK_HZ;
    for zone in ["raceway", "monza"] {
        let os = world(zone);
        let track = race_track(&os.layout).unwrap();
        let w = KartWorld {
            tile_map: &os.tile_map,
            blocked_tiles: &os.blocked_tiles,
            walls: os.walls(),
            track: &track,
        };
        let car_at = |gate: usize, at: (f64, f64), heading: f64, speed: f64| {
            let mut k = create_kart(1, at.0, at.1, heading, None);
            k.driver_id = Some(1);
            k.state = KartState::Drive;
            k.gate = gate;
            k.vx = cos(heading) * speed;
            k.vy = sin(heading) * speed;
            k
        };
        let run = |k: &mut pa_race::kart::Kart, seconds: f64| {
            for _ in 0..(seconds / dt).round() as usize {
                k.x += k.vx * dt;
                k.y += k.vy * dt;
                update_lost(k, &w, dt);
            }
        };
        if zone == "raceway" {
            let (g, n) = (&track.gates[0], &track.gates[1]);
            let to_next = atan2(n.y - g.y, n.x - g.x);
            let mut fwd = car_at(0, (g.x, g.y), to_next, 150.0);
            run(&mut fwd, 2.0);
            assert!(!fwd.wrong_way, "driving towards the next gate counted as the wrong way");
            let mut back = car_at(0, (g.x, g.y), to_next + std::f64::consts::PI, 150.0);
            run(&mut back, KART_WRONG_WAY_SEC * 0.5);
            assert!(!back.wrong_way, "the warning fired before it could mean anything");
            run(&mut back, KART_WRONG_WAY_SEC);
            assert!(
                back.wrong_way,
                "driving away from the next gate was never the wrong way"
            );
            let mut crawl = car_at(0, (g.x, g.y), to_next + std::f64::consts::PI, 8.0);
            run(&mut crawl, 3.0);
            assert!(!crawl.wrong_way, "a car at walking pace was accused of turning round");
        }
        // The regression: the sharpest corner on the racing line is correct driving.
        let n = track.gates.len();
        let (mut sharpest, mut worst) = (0, 1.0);
        for i in 0..n {
            let (p, x, q) = (
                &track.gates[(i + n - 1) % n],
                &track.gates[i],
                &track.gates[(i + 1) % n],
            );
            let (ix, iy, ox, oy) = (x.x - p.x, x.y - p.y, q.x - x.x, q.y - x.y);
            let c = (ix * ox + iy * oy) / (hypot(ix, iy) * hypot(ox, oy));
            if c < worst {
                worst = c;
                sharpest = i;
            }
        }
        let p = &track.gates[(sharpest + n - 1) % n];
        let s = &track.gates[sharpest];
        let mut through = car_at(sharpest, (s.x, s.y), atan2(s.y - p.y, s.x - p.x), 150.0);
        run(&mut through, 0.5);
        assert!(
            !through.wrong_way,
            "{zone}: taking the sharpest corner was called the wrong way"
        );
    }
}

/// A stage is won at the line, and only after every gate.
#[test]
fn a_stage_is_won_at_the_line_and_only_after_every_gate() {
    let mut os = of_layout(straight_stage());
    let track = os.race_track().unwrap().clone();
    assert!(track.sprint, "the fixture stopped being a stage");
    let finish = track.finish.expect("a finish");
    let (_, k) = driver(&mut os, "Rally");
    assert!(start(&mut os));
    until_lights_out(&mut os);
    carry_to(&mut os, k, finish);
    assert!(
        !kart(&os, k).finished,
        "a stage was won by driving straight to the line"
    );
    assert_eq!(os.race_info().finished, 0);
    for g in 0..track.gates.len() {
        let p = on_gate(&os, g);
        carry_to(&mut os, k, p);
    }
    assert_eq!(
        kart(&os, k).gate,
        track.gates.len() - 1,
        "the gates were not walked in order"
    );
    assert!(!kart(&os, k).finished, "the last gate ended the race by itself");
    carry_to(&mut os, k, finish);
    assert!(
        kart(&os, k).finished,
        "crossing the line after every gate did not finish the stage"
    );
    assert_eq!(os.race_info().finished, 1);
}

/// Crossing the start line again never finishes a stage.
#[test]
fn crossing_the_start_line_again_never_finishes_a_stage() {
    let mut os = of_layout(straight_stage());
    let gates = os.race_track().unwrap().gates.len();
    let (_, k) = driver(&mut os, "Wanderer");
    assert!(start(&mut os));
    until_lights_out(&mut os);
    for g in 0..gates {
        let p = on_gate(&os, g);
        carry_to(&mut os, k, p);
    }
    let p = on_gate(&os, 0);
    carry_to(&mut os, k, p);
    assert_eq!(kart(&os, k).lap, 1, "the carry did not cross the line");
    assert!(
        !kart(&os, k).finished,
        "a stage was finished by recrossing the START line"
    );
    assert_eq!(os.race_info().finished, 0);
}
