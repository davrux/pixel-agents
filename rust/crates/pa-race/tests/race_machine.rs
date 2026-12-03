//! The pure race-machine tests of `server/src/race.int.test.ts` (no OfficeState), plus the pure
//! tests of `championship`, `helmet` and `kartItems`.

mod common;

use pa_race::championship::{POINTS, points_for};
use pa_race::constants::*;
use pa_race::helmets::{DEFAULT_HELMET, helmet_style, helmets, is_helmet_id};
use pa_race::items::{KART_ITEMS, KartItem, draw_item};
use pa_race::race_state::*;
use pa_race::track::{RaceTrack, race_progress, race_track};
use pa_world::layout::{Action, Layout};

fn raceway() -> RaceTrack {
    race_track(&common::layout("raceway")).unwrap()
}

fn humans(ids: &[i32]) -> Vec<Entrant> {
    ids.iter().map(|&kart_id| Entrant { kart_id, human: true }).collect()
}

fn go(race: &mut Race) {
    while race.phase == RacePhase::Countdown {
        tick_race(race, 100.0);
    }
}

fn start(race: &mut Race, t: &RaceTrack, ids: &[i32]) -> bool {
    start_race(race, t, &humans(ids), RaceRecords::default(), StartOpts::default())
}

/// A stage built by hand: six one-cell gates along a row and a finish past the last.
fn straight_stage() -> Layout {
    let (cols, rows) = (40, 20);
    let mut a: Vec<Option<Action>> = vec![None; (cols * rows) as usize];
    for g in 0..6 {
        a[(10 * cols + 6 + g * 3) as usize] = Some(Action::RaceGate { gate: g as u32 });
    }
    a[(10 * cols + 6 + 18) as usize] = Some(Action::RaceFinish);
    a[(10 * cols + 3) as usize] = Some(Action::RaceStart { slot: 0, dir: 0.0 });
    Layout {
        version: 3,
        cols,
        rows,
        tiles: vec![0; (cols * rows) as usize],
        tile_actions: Some(a),
        laps: Some(3),
        ..Default::default()
    }
}

#[test]
fn the_phase_order_on_the_wire_is_append_only() {
    let names: Vec<&str> = RACE_PHASES.iter().map(|p| p.as_str()).collect();
    assert_eq!(names, ["idle", "countdown", "racing", "done"]);
}

#[test]
fn lights_count_down_and_the_last_one_is_green() {
    let t = raceway();
    let mut race = create_race();
    assert_eq!(lights(&race).0, 0);
    start(&mut race, &t, &[1]);
    let mut seen = Vec::new();
    let mut ms = 0.0;
    while ms < RACE_COUNTDOWN_MS {
        let (lit, g) = lights(&race);
        seen.push(format!("{lit}{}", if g { "g" } else { "" }));
        tick_race(&mut race, 100.0);
        ms += 100.0;
    }
    assert_eq!(seen[0], "1");
    assert!(seen.iter().any(|s| s == "2") && seen.iter().any(|s| s == "3"));
    assert!(seen.iter().any(|s| s == "3g"), "the light never went green");
    let lit: Vec<u32> = seen.iter().map(|s| s[..1].parse().unwrap()).collect();
    assert!(lit.windows(2).all(|w| w[1] >= w[0]), "lamps went out again");
}

#[test]
fn a_race_refuses_to_start_twice_or_with_nobody_in_it() {
    let t = raceway();
    let mut race = create_race();
    assert!(!start(&mut race, &t, &[]));
    assert!(start(&mut race, &t, &[1, 2]));
    assert!(!start(&mut race, &t, &[3]));
    assert_eq!(race.entries.len(), 2);
}

#[test]
fn laps_are_timed_from_the_lights_and_the_best_one_is_kept() {
    let t = raceway();
    let mut race = create_race();
    start(&mut race, &t, &[1]);
    go(&mut race);
    assert_eq!(race.phase, RacePhase::Racing);
    assert_eq!(race.timer_ms, 0.0);
    tick_race(&mut race, 30_000.0);
    complete_lap(&mut race, 1, 1);
    assert_eq!(race.entry(1).unwrap().last_lap_ms, 30_000.0);
    assert_eq!(race.entry(1).unwrap().best_lap_ms, 30_000.0);
    tick_race(&mut race, 25_000.0);
    complete_lap(&mut race, 1, 2);
    assert_eq!(race.entry(1).unwrap().last_lap_ms, 25_000.0);
    assert_eq!(race.entry(1).unwrap().best_lap_ms, 25_000.0);
    tick_race(&mut race, 40_000.0);
    let laps = race.laps as i32;
    assert!(complete_lap(&mut race, 1, laps));
    let e = race.entry(1).unwrap();
    assert_eq!(e.best_lap_ms, 25_000.0);
    assert_eq!(e.place, 1);
    assert_eq!(e.finished_ms, Some(95_000.0));
}

#[test]
fn places_are_handed_out_in_finishing_order_and_the_rest_sorted_live() {
    let t = raceway();
    let mut race = create_race();
    start(&mut race, &t, &[1, 2, 3]);
    go(&mut race);
    tick_race(&mut race, 10_000.0);
    let laps = race.laps as i32;
    complete_lap(&mut race, 2, laps);
    assert_eq!(race.entry(2).unwrap().place, 1);
    standings(&mut race, |id| if id == 3 { 5.5 } else { 2.1 });
    assert_eq!(race.entry(3).unwrap().place, 2);
    assert_eq!(race.entry(1).unwrap().place, 3);
    standings(&mut race, |id| if id == 2 { 0.0 } else { 9.0 });
    assert_eq!(
        race.entry(2).unwrap().place,
        1,
        "a finisher lost its place to a live sort"
    );
}

#[test]
fn a_race_ends_when_everyone_is_home_and_when_the_clock_runs_out() {
    let t = raceway();
    let mut home = create_race();
    start(&mut home, &t, &[1]);
    go(&mut home);
    let laps = home.laps as i32;
    complete_lap(&mut home, 1, laps);
    assert!(tick_race(&mut home, 16.0).ended);
    assert_eq!(home.phase, RacePhase::Done);
    tick_race(&mut home, RACE_RESULTS_MS + 1.0);
    assert_eq!(home.phase, RacePhase::Idle);
    assert!(home.entries.is_empty());

    let mut stalled = create_race();
    start(&mut stalled, &t, &[1, 2]);
    go(&mut stalled);
    tick_race(&mut stalled, RACE_MAX_MS);
    assert_eq!(stalled.phase, RacePhase::Done);
}

#[test]
fn stop_race_is_safe_from_any_phase() {
    let t = raceway();
    for phase_ticks in [0, 1, 50] {
        let mut race = create_race();
        if phase_ticks > 0 {
            start(&mut race, &t, &[1]);
            for _ in 0..phase_ticks {
                tick_race(&mut race, 100.0);
            }
        }
        stop_race(&mut race);
        assert_eq!(race.phase, RacePhase::Idle);
        assert!(race.entries.is_empty());
    }
}

#[test]
fn the_flag_comes_out_for_the_leader_and_stays_out() {
    let t = raceway();
    let mut race = create_race();
    start(&mut race, &t, &[1]);
    go(&mut race);
    mark_final_lap(&mut race, 0, 0.99);
    assert!(!race.final_lap);
    let last = race.laps as i32 - 1;
    mark_final_lap(&mut race, last, 0.2);
    assert!(!race.final_lap);
    mark_final_lap(&mut race, last, FINAL_LAP_AT);
    assert!(race.final_lap);
    assert!(
        take_notices(&mut race)
            .iter()
            .any(|n| n.kind == RaceNoticeKind::FinalLap)
    );
    mark_final_lap(&mut race, 0, 0.0);
    assert!(race.final_lap, "the flag went away again");
}

#[test]
fn on_a_stage_the_flag_waits_for_the_line() {
    let t = race_track(&straight_stage()).unwrap();
    assert!(t.sprint);
    let mut race = create_race();
    start(&mut race, &t, &[1]);
    go(&mut race);
    assert_eq!(race.laps, 1);
    mark_final_lap(&mut race, 0, 0.2);
    assert!(!race.final_lap);
    mark_final_lap(&mut race, 0, FINAL_LAP_AT);
    assert!(race.final_lap);

    let mut one_lap_layout = common::layout("raceway");
    one_lap_layout.laps = Some(1);
    let circuit = race_track(&one_lap_layout).unwrap();
    assert!(!circuit.sprint);
    let mut one = create_race();
    start(&mut one, &circuit, &[1]);
    go(&mut one);
    mark_final_lap(&mut one, 0, 0.0);
    assert!(
        one.final_lap,
        "a one-lap circuit stopped flying the flag from the green"
    );
}

#[test]
fn a_record_is_measured_against_what_stood_and_announced_once() {
    let t = raceway();
    let mut race = create_race();
    start_race(
        &mut race,
        &t,
        &humans(&[1]),
        RaceRecords {
            lap_ms: 30_000.0,
            race_ms: 100_000.0,
        },
        StartOpts::default(),
    );
    go(&mut race);
    let count = |race: &mut Race, k: RaceNoticeKind| take_notices(race).iter().filter(|n| n.kind == k).count();
    tick_race(&mut race, 31_000.0);
    complete_lap(&mut race, 1, 1);
    assert_eq!(count(&mut race, RaceNoticeKind::LapRecord), 0);
    tick_race(&mut race, 25_000.0);
    complete_lap(&mut race, 1, 2);
    assert_eq!(count(&mut race, RaceNoticeKind::LapRecord), 1);
    tick_race(&mut race, 26_000.0);
    let laps = race.laps as i32;
    complete_lap(&mut race, 1, laps);
    let last = take_notices(&mut race);
    assert_eq!(last.iter().filter(|n| n.kind == RaceNoticeKind::LapRecord).count(), 0);
    assert!(last.iter().any(|n| n.kind == RaceNoticeKind::Won));
    assert!(last.iter().any(|n| n.kind == RaceNoticeKind::RaceRecord));
}

#[test]
fn a_running_order_is_by_progress_and_monotone_within_a_leg() {
    let t = raceway();
    let g = &t.gates;
    let at0 = race_progress(&t, 0, 0, g[0].x, g[0].y);
    let near1 = race_progress(&t, 0, 0, g[1].x, g[1].y);
    assert!(near1 > at0);
    assert!(near1 <= at0 + 1.0001);
    let wild = race_progress(&t, 0, 0, g[1].x + 2000.0, g[1].y + 2000.0);
    assert!(wild >= at0 && wild <= at0 + 1.0001, "progress escaped its leg: {wild}");
    assert!(race_progress(&t, 1, 0, g[0].x, g[0].y) > near1);
}

#[test]
fn the_winner_starts_a_clock() {
    let t = raceway();
    let mut race = create_race();
    start(&mut race, &t, &[1, 2]);
    go(&mut race);
    tick_race(&mut race, 60_000.0);
    let laps = race.laps as i32;
    complete_lap(&mut race, 1, laps);
    assert_eq!(race.phase, RacePhase::Racing);
    tick_race(&mut race, RACE_GRACE_MS - 1000.0);
    assert_eq!(race.phase, RacePhase::Racing);
    tick_race(&mut race, 2000.0);
    assert_eq!(race.phase, RacePhase::Done);
    assert_eq!(race.entry(2).unwrap().finished_ms, None);
    assert_eq!(race.entry(1).unwrap().place, 1);
}

#[test]
fn the_race_ends_when_the_people_are_home_not_the_last_computer_driver() {
    let t = raceway();
    let mut race = create_race();
    let entrants = [
        Entrant {
            kart_id: 1,
            human: true,
        },
        Entrant {
            kart_id: 2,
            human: false,
        },
    ];
    start_race(&mut race, &t, &entrants, RaceRecords::default(), StartOpts::default());
    go(&mut race);
    let laps = race.laps as i32;
    complete_lap(&mut race, 1, laps);
    assert!(tick_race(&mut race, 16.0).ended);
    // With nobody human every entry has to be home.
    let mut demo = create_race();
    let bots = [
        Entrant {
            kart_id: 1,
            human: false,
        },
        Entrant {
            kart_id: 2,
            human: false,
        },
    ];
    start_race(&mut demo, &t, &bots, RaceRecords::default(), StartOpts::default());
    go(&mut demo);
    complete_lap(&mut demo, 1, laps);
    assert!(!tick_race(&mut demo, 16.0).ended);
    complete_lap(&mut demo, 2, laps);
    assert!(tick_race(&mut demo, 16.0).ended);
}

#[test]
fn a_retired_kart_leaves_the_race_but_a_finisher_keeps_its_place() {
    let t = raceway();
    let mut race = create_race();
    start(&mut race, &t, &[1, 2]);
    go(&mut race);
    let laps = race.laps as i32;
    complete_lap(&mut race, 1, laps);
    retire_kart(&mut race, 1);
    assert!(race.has_entry(1), "a finisher was retired");
    retire_kart(&mut race, 2);
    assert!(!race.has_entry(2));
    assert!(
        tick_race(&mut race, 16.0).ended,
        "the race could not end once the last driver left"
    );
}

#[test]
fn points_reward_finishing_and_finishing_well() {
    assert_eq!(points_for(1), 25);
    assert_eq!(points_for(10), 1);
    assert_eq!(points_for(11), 0);
    assert_eq!(points_for(0), 0);
    assert_eq!(points_for(-3), 0);
    assert!(POINTS[0] - POINTS[1] > POINTS[7] - POINTS[8]);
}

#[test]
fn the_helmet_choice_is_a_grid() {
    let hs = helmets();
    assert!(hs.len() >= 40);
    let ids: std::collections::HashSet<&str> = hs.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids.len(), hs.len(), "two helmets share an id");
    for h in hs {
        let (a, b) = h.id.split_once('-').expect("<shell>-<pattern>");
        assert!(!a.is_empty() && !b.is_empty() && a.chars().chain(b.chars()).all(|c| c.is_ascii_lowercase()));
        assert!(!h.label.is_empty());
        assert_ne!(h.shell, h.trim);
    }
}

#[test]
fn the_empty_helmet_id_means_my_own_colours() {
    assert!(is_helmet_id(DEFAULT_HELMET));
    assert!(helmet_style(DEFAULT_HELMET).is_none());
    assert!(helmet_style("no-such-helmet").is_none());
}

#[test]
fn the_draw_covers_the_whole_table_and_nothing_outside_it() {
    let all: Vec<KartItem> = KART_ITEMS.iter().map(|i| i.kind).collect();
    let seen: std::collections::HashSet<KartItem> = (0..300).map(|i| draw_item(f64::from(i) / 300.0, &all)).collect();
    assert_eq!(seen.len(), KART_ITEMS.len());
    assert!(!seen.contains(&KartItem::None));
    assert_eq!(draw_item(0.0, &all), KART_ITEMS[0].kind);
    assert_eq!(draw_item(0.999999, &all), KART_ITEMS[2].kind);
    assert_eq!(draw_item(1.0, &all), KART_ITEMS[2].kind);
    for i in 0..20 {
        assert_eq!(draw_item(f64::from(i) / 20.0, &[KartItem::Shield]), KartItem::Shield);
    }
    assert_eq!(draw_item(0.5, &[]), KartItem::None);
}
