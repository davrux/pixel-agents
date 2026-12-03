//! Port of `server/src/raceSetup.int.test.ts`: which way a track starts (the beacon is a compass),
//! sprint vs circuit, and where a stage's last leg aims.

use pa_race::track::*;
use pa_world::layout::{Action, Layout};

const COLS: i32 = 20;
const ROWS: i32 = 20;

fn layout_with(actions: &[(i32, i32, Action)]) -> Layout {
    let mut tile_actions: Vec<Option<Action>> = vec![None; (COLS * ROWS) as usize];
    for (col, row, a) in actions {
        tile_actions[(row * COLS + col) as usize] = Some(a.clone());
    }
    Layout {
        version: 3,
        cols: COLS,
        rows: ROWS,
        tiles: vec![0; (COLS * ROWS) as usize],
        tile_actions: Some(tile_actions),
        laps: Some(3),
        ..Default::default()
    }
}

fn ring(dir: Option<f64>) -> Vec<(i32, i32, Action)> {
    vec![
        (10, 16, Action::RaceGate { gate: 0 }),
        (16, 10, Action::RaceGate { gate: 1 }),
        (10, 3, Action::RaceGate { gate: 2 }),
        (3, 10, Action::RaceGate { gate: 3 }),
        (
            8,
            16,
            Action::RaceStart {
                slot: 0,
                dir: dir.unwrap_or(-1.0),
            },
        ),
    ]
}

fn deg(rad: f64) -> i64 {
    pa_race::js_round(rad.to_degrees()) as i64 % 360
}

#[test]
fn with_no_beacon_the_gates_say_which_way_it_goes() {
    let t = race_track(&layout_with(&ring(None))).unwrap();
    let expected = pa_race::js_round((10.0f64 - 16.0).atan2(16.0 - 10.0).to_degrees()) as i64;
    assert_eq!(deg(t.start_heading), ((expected % 360) + 360) % 360);
}

#[test]
fn a_beacon_overrides_it_and_reads_as_a_compass() {
    for (bearing, name, dx, dy) in [
        (0.0, "north", 0.0, -1.0),
        (90.0, "east", 1.0, 0.0),
        (180.0, "south", 0.0, 1.0),
        (270.0, "west", -1.0, 0.0),
    ] {
        let t = race_track(&layout_with(&ring(Some(bearing)))).unwrap();
        assert!(
            (t.start_heading.cos() - dx).abs() < 1e-9 && (t.start_heading.sin() - dy).abs() < 1e-9,
            "a beacon of {bearing} should send the field {name}"
        );
    }
}

#[test]
fn a_beacon_is_honoured_even_when_it_disagrees_with_the_gates() {
    let t = race_track(&layout_with(&ring(Some(270.0)))).unwrap();
    assert!(t.start_heading.cos() < -0.99);
}

#[test]
fn a_finish_line_makes_it_a_sprint() {
    let circuit = race_track(&layout_with(&ring(Some(0.0)))).unwrap();
    assert!(!circuit.sprint);
    assert_eq!(circuit.laps, 3);
    let mut actions = ring(Some(0.0));
    actions.push((12, 3, Action::RaceFinish));
    let sprint = race_track(&layout_with(&actions)).unwrap();
    assert!(sprint.sprint);
    assert_eq!(sprint.laps, 3);
}

#[test]
fn a_map_with_one_gate_is_not_a_track() {
    let one = race_track(&layout_with(&[
        (10, 16, Action::RaceGate { gate: 0 }),
        (8, 16, Action::RaceStart { slot: 0, dir: 0.0 }),
    ]));
    assert!(one.is_none());
}

#[test]
fn a_stage_aims_at_its_line_after_the_last_gate() {
    let mut actions = ring(Some(0.0));
    actions.push((4, 10, Action::RaceFinish));
    let t = race_track(&layout_with(&actions)).unwrap();
    assert!(t.sprint);
    let finish = t.finish.expect("a sprint with no finish point");
    let last = t.gates.len() - 1;
    assert_eq!(next_point(&t, last), finish);
    for g in 0..last {
        let n = next_gate(&t, g);
        assert_eq!(next_point(&t, g), (n.x, n.y));
    }
    let circuit = race_track(&layout_with(&ring(Some(0.0)))).unwrap();
    assert_eq!(circuit.finish, None);
    for g in 0..circuit.gates.len() {
        let n = next_gate(&circuit, g);
        assert_eq!(next_point(&circuit, g), (n.x, n.y));
    }
}
