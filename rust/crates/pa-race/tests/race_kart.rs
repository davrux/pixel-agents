//! Port of `server/src/raceKart.int.test.ts`: a kart drives, slides, falls, laps and shoves — the
//! whole movement model, headless, on a hand-built ring road (VOID infield, BLOCKED outer barrier).

use pa_race::constants::*;
use pa_race::grid::{GroundMap, TileSet, VOID};
use pa_race::kart::*;
use pa_race::track::*;
use pa_world::layout::{Action, Layout};

const COLS: i32 = 24;
const ROWS: i32 = 16;
const DT: f64 = 1.0 / 60.0;

fn oval_layout() -> Layout {
    let mut tiles = vec![VOID; (COLS * ROWS) as usize];
    for row in 0..ROWS {
        for col in 0..COLS {
            let outer = (2..=21).contains(&col) && (2..=13).contains(&row);
            let infield = (5..=18).contains(&col) && (5..=10).contains(&row);
            if outer && !infield {
                tiles[(row * COLS + col) as usize] = 1;
            }
        }
    }
    let mut actions: Vec<Option<Action>> = vec![None; (COLS * ROWS) as usize];
    let mut gate =
        |col: i32, row: i32, gate: u32| actions[(row * COLS + col) as usize] = Some(Action::RaceGate { gate });
    for row in 11..=13 {
        gate(12, row, 0);
    }
    for col in 19..=21 {
        gate(col, 8, 1);
    }
    for row in 2..=4 {
        gate(12, row, 2);
    }
    for col in 2..=4 {
        gate(col, 8, 3);
    }
    actions[(12 * COLS + 10) as usize] = Some(Action::RaceStart { slot: 0, dir: -1.0 });
    actions[(12 * COLS + 9) as usize] = Some(Action::RaceStart { slot: 1, dir: -1.0 });
    Layout {
        version: 3,
        cols: COLS,
        rows: ROWS,
        tiles,
        tile_actions: Some(actions),
        laps: Some(2),
        ..Default::default()
    }
}

struct Oval {
    tiles: GroundMap,
    blocked: TileSet,
    track: RaceTrack,
    layout: Layout,
}

impl Oval {
    fn new() -> Oval {
        let layout = oval_layout();
        let track = race_track(&layout).expect("the hand-built oval is not recognised as a track");
        let mut tiles = GroundMap::new(COLS, ROWS, layout.tiles.clone());
        let mut blocked = TileSet::new(COLS, ROWS);
        for row in 1..=14 {
            for col in 1..=22 {
                if col == 1 || col == 22 || row == 1 || row == 14 {
                    blocked.insert(col, row);
                    tiles.set(col, row, 1);
                }
            }
        }
        Oval {
            tiles,
            blocked,
            track,
            layout,
        }
    }

    fn world(&self) -> KartWorld<'_> {
        KartWorld {
            tile_map: &self.tiles,
            blocked_tiles: &self.blocked,
            walls: None,
            track: &self.track,
        }
    }
}

fn at(col: i32, row: i32) -> (f64, f64) {
    (
        f64::from(col) * TILE_SIZE + TILE_SIZE / 2.0,
        f64::from(row) * TILE_SIZE + TILE_SIZE / 2.0,
    )
}

fn kart_at(id: i32, p: (f64, f64), heading: f64) -> Kart {
    create_kart(id, p.0, p.1, heading, None)
}

fn ticks(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

/// Build speed without covering ground — the position is restored each tick.
fn spin_up(kart: &mut Kart, w: &KartWorld, seconds: f64, throttle: i8, steer: i8) {
    let (x, y) = (kart.x, kart.y);
    kart.input = KartInput { throttle, steer };
    for _ in 0..ticks(seconds) {
        update_kart(kart, DT, w);
        kart.x = x;
        kart.y = y;
    }
}

fn drive(kart: &mut Kart, w: &KartWorld, seconds: f64, throttle: i8, steer: i8) -> (u32, u32) {
    kart.input = KartInput { throttle, steer };
    let (mut laps, mut falls) = (0, 0);
    for _ in 0..ticks(seconds) {
        let out = update_kart(kart, DT, w);
        laps += u32::from(out.lapped);
        falls += u32::from(out.fell);
    }
    (laps, falls)
}

fn speed(k: &Kart) -> f64 {
    k.vx.hypot(k.vy)
}

#[test]
fn the_oval_is_read_as_a_track() {
    let o = Oval::new();
    let t = &o.track;
    assert_eq!(t.gates.len(), 4);
    assert_eq!(t.gates.iter().map(|g| g.index).collect::<Vec<_>>(), [0, 1, 2, 3]);
    assert_eq!(t.grid.len(), 2);
    assert_eq!(t.laps, 2, "the map property was ignored");
    assert_eq!(t.gates[0].tiles.len(), 3);
    assert!(
        gate_at(t, 12, 12).is_some(),
        "the finish line is not where it was painted"
    );
    assert!(gate_at(t, 12, 8).is_none(), "the infield carries a gate");
}

#[test]
fn a_map_with_no_gates_is_not_a_track() {
    let o = Oval::new();
    let mut bare = o.layout.clone();
    bare.tile_actions = Some(vec![None; (COLS * ROWS) as usize]);
    assert!(race_track(&bare).is_none());
    let mut one = bare.clone();
    let a = one.tile_actions.as_mut().unwrap();
    a[(12 * COLS + 12) as usize] = Some(Action::RaceGate { gate: 0 });
    a[(12 * COLS + 10) as usize] = Some(Action::RaceStart { slot: 0, dir: -1.0 });
    assert!(race_track(&one).is_none());
}

#[test]
fn a_kart_goes_where_it_points_and_tops_out() {
    let o = Oval::new();
    let w = o.world();
    let mut kart = kart_at(1, at(3, 12), 0.0);
    kart.driver_id = Some(42);
    let start_x = kart.x;
    drive(&mut kart, &w, 0.9, 1, 0);
    assert!(kart.x > start_x + 40.0, "barely moved: {}", kart.x - start_x);
    assert!(
        (kart.y - at(3, 12).1).abs() < 0.001,
        "drifted sideways with no steering input"
    );
    let s = speed(&kart);
    assert!(s <= KART_MAX_SPEED_PX_PER_SEC + 0.001, "over the speed limit: {s}");
    assert!(s > KART_MAX_SPEED_PX_PER_SEC * 0.75, "never got going: {s}");

    let coasting = speed(&kart);
    drive(&mut kart, &w, 0.3, 0, 0);
    let after = speed(&kart);
    assert!(after < coasting, "coasting did not slow it at all");
    assert!(
        after > coasting * 0.8,
        "coasting scrubbed too much speed: {coasting} -> {after}"
    );
    let mut braked = kart_at(2, at(3, 12), 0.0);
    braked.driver_id = Some(42);
    braked.vx = coasting;
    braked.state = KartState::Drive;
    drive(&mut braked, &w, 0.3, -1, 0);
    assert!(speed(&braked) < after * 0.8, "braking is no better than lifting");
}

#[test]
fn a_wall_is_slid_along_not_stopped_at() {
    let o = Oval::new();
    let w = o.world();
    let mut kart = kart_at(1, at(8, 13), 0.5);
    kart.driver_id = Some(42);
    let start = (kart.x, kart.y);
    drive(&mut kart, &w, 1.2, 1, 0);
    assert_eq!(kart.state, KartState::Drive, "scraping a wall should not be a fall");
    assert!(
        kart.x > start.0 + 25.0,
        "did not slide along the wall: {}",
        kart.x - start.0
    );
    assert!(kart.y < 14.0 * TILE_SIZE, "ended up inside the barrier");
}

#[test]
fn driving_off_the_road_is_a_fall_and_the_respawn_is_where_you_left_it() {
    let o = Oval::new();
    let w = o.world();
    let t = &o.track;
    let mut kart = create_kart(1, t.gates[0].x, t.gates[0].y, -std::f64::consts::FRAC_PI_2, None);
    kart.driver_id = Some(42);
    kart.gate = 0;
    let (_, falls) = drive(&mut kart, &w, 0.8, 1, 0);
    assert_eq!(falls, 1, "the kart stayed on a road that is not there");
    assert_eq!(kart.state, KartState::Fall);
    let fell = (kart.x, kart.y);
    drive(&mut kart, &w, KART_FALL_SEC + 0.2, 0, 0);
    assert_ne!(kart.state, KartState::Fall, "never came back");
    assert_eq!(speed(&kart), 0.0, "kept its speed through the fall");
    let moved = (kart.x - fell.0).hypot(kart.y - fell.1) / TILE_SIZE;
    assert!(
        moved <= KART_RESPAWN_REACH_TILES,
        "put back {moved} tiles from where it fell"
    );
    let (col, row) = ((kart.x / TILE_SIZE).floor() as i32, (kart.y / TILE_SIZE).floor() as i32);
    assert!(!is_rough(t, col, row));
    let target = next_point(t, kart.gate);
    assert!(
        (target.0 - kart.x).hypot(target.1 - kart.y) >= (target.0 - fell.0).hypot(target.1 - fell.1) - 0.001,
        "the respawn gained ground on the next gate"
    );
    let want = (target.1 - kart.y).atan2(target.0 - kart.x);
    assert!(
        (wrap_angle(kart.heading) - wrap_angle(want)).abs() < 0.001,
        "respawned facing the wrong way"
    );
}

#[test]
fn only_the_next_gate_counts() {
    let o = Oval::new();
    let w = o.world();
    let t = &o.track;
    let mut kart = kart_at(1, at(12, 12), 0.0);
    kart.driver_id = Some(42);
    kart.gate = 0;
    let put = |kart: &mut Kart, i: usize| {
        kart.x = t.gates[i].x;
        kart.y = t.gates[i].y;
        update_kart(kart, DT, &w)
    };
    put(&mut kart, 2);
    assert_eq!(kart.gate, 0, "a gate out of order counted");
    assert_eq!(kart.lap, 0);
    put(&mut kart, 0);
    assert_eq!(kart.lap, 0, "crossing the finish line without a lap scored one");
    for i in [1, 2, 3, 0] {
        put(&mut kart, i);
    }
    assert_eq!(kart.gate, 0);
    assert_eq!(kart.lap, 1, "a full lap in order did not count");
    assert!(!kart.finished, "the model decided a race was over");
    let mut lapped = false;
    for i in [1, 2, 3, 0] {
        lapped = put(&mut kart, i).lapped || lapped;
    }
    assert_eq!(kart.lap, 2);
    assert!(lapped, "the second lap was not reported");
    assert!(!kart.finished);
}

#[test]
fn standings_come_from_the_gate_and_the_distance_to_the_next() {
    let o = Oval::new();
    let t = &o.track;
    let just_started = race_progress(t, 0, 0, t.gates[0].x, t.gates[0].y);
    let about_to_lap = race_progress(t, 0, 3, t.gates[3].x, t.gates[3].y);
    assert!(about_to_lap > just_started);
    let next_lap = race_progress(t, 1, 0, t.gates[0].x, t.gates[0].y);
    assert!(next_lap > about_to_lap);
}

#[test]
fn a_bump_is_a_trade_and_a_shove_from_the_side_puts_a_kart_off_the_road() {
    let o = Oval::new();
    let w = o.world();
    let mut runner = kart_at(1, at(8, 12), 0.0);
    runner.driver_id = Some(42);
    drive(&mut runner, &w, 0.7, 1, 0);
    assert!(speed(&runner) > 100.0, "the runner never got up to speed");
    let mut parked = create_kart(2, runner.x + KART_RADIUS_PX * 2.0 - 1.0, runner.y, 0.0, None);
    let before = speed(&runner);
    assert!(
        bump_karts(&mut runner, &mut parked),
        "two karts a pixel apart did not touch"
    );
    assert!(speed(&parked) > 20.0, "the parked kart was not shoved");
    assert!(speed(&runner) < before, "ramming cost the rammer nothing");
    assert!(parked.vx > 0.0, "shoved the wrong way down the straight");

    let mut victim = kart_at(3, at(8, 11), 0.0);
    victim.driver_id = Some(7);
    let mut rammer = kart_at(4, at(8, 13), -std::f64::consts::FRAC_PI_2);
    rammer.driver_id = Some(8);
    spin_up(&mut rammer, &w, 0.45, 1, 0);
    rammer.x = victim.x;
    rammer.y = victim.y + KART_RADIUS_PX * 2.0 - 1.0;
    assert!(rammer.vy < -20.0, "the rammer is not moving north: {}", rammer.vy);
    bump_karts(&mut rammer, &mut victim);
    assert!(victim.vy < -15.0, "not pushed north: {}", victim.vy);
    let (_, falls) = drive(&mut victim, &w, 0.8, 0, 0);
    assert_eq!(falls, 1, "a kart shoved towards the pit stayed on the map");
}

#[test]
fn the_same_inputs_give_the_same_numbers() {
    let run = || {
        let o = Oval::new();
        let w = o.world();
        let mut kart = kart_at(1, at(8, 12), 0.0);
        kart.driver_id = Some(42);
        drive(&mut kart, &w, 1.0, 1, 1);
        drive(&mut kart, &w, 1.0, 1, -1);
        (kart.x, kart.y, kart.heading, kart.vx, kart.vy, kart.gate, kart.lap)
    };
    assert_eq!(run(), run());
}

#[test]
fn a_heading_stays_inside_one_turn() {
    let o = Oval::new();
    let w = o.world();
    let mut kart = kart_at(1, at(8, 12), 0.0);
    kart.driver_id = Some(42);
    drive(&mut kart, &w, 12.0, 1, 1);
    assert!(
        kart.heading >= 0.0 && kart.heading < std::f64::consts::TAU,
        "heading ran away: {}",
        kart.heading
    );
    let on_wire = (kart.heading * 100.0).round();
    assert!((0.0..=65535.0).contains(&on_wire));
    assert_eq!(
        format!("{:.4}", wrap_angle(-std::f64::consts::FRAC_PI_2)),
        format!("{:.4}", 3.0 * std::f64::consts::FRAC_PI_2)
    );
    assert_eq!(wrap_angle(0.0), 0.0);
}

#[test]
fn a_driver_faces_the_way_the_kart_points() {
    let deg = |d: f64| facing_from_heading(d * std::f64::consts::PI / 180.0);
    assert_eq!(deg(0.0), 2);
    assert_eq!(deg(90.0), 0);
    assert_eq!(deg(180.0), 1);
    assert_eq!(deg(270.0), 3);
    assert_eq!(deg(30.0), 2);
    assert_eq!(deg(150.0), 1);
    assert_eq!(deg(-30.0), 2);
    for d in (0..720).step_by(3) {
        assert!(deg(f64::from(d)) <= 3);
    }
}

fn open_field(side: i32) -> (GroundMap, TileSet) {
    (GroundMap::filled(side, side, 0), TileSet::new(side, side))
}

#[test]
fn too_much_gas_runs_a_corner_wide_lifting_makes_it() {
    let o = Oval::new();
    const SIDE: i32 = 80;
    let (tiles, blocked) = open_field(SIDE);
    let w = KartWorld {
        tile_map: &tiles,
        blocked_tiles: &blocked,
        walls: None,
        track: &o.track,
    };
    let circle = |throttle: i8| -> (f64, f64) {
        let mut kart = kart_at(1, at(SIDE / 2, SIDE / 2), 0.0);
        kart.driver_id = Some(42);
        kart.vx = KART_MAX_SPEED_PX_PER_SEC;
        kart.state = KartState::Drive;
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        let mut slip = 0.0f64;
        for _ in 0..120 {
            kart.input = KartInput { throttle, steer: 1 };
            update_kart(&mut kart, DT, &w);
            xs.push(kart.x);
            ys.push(kart.y);
            let (hx, hy) = (kart.heading.cos(), kart.heading.sin());
            let along = kart.vx * hx + kart.vy * hy;
            let side = -kart.vx * hy + kart.vy * hx;
            if along.abs() > 20.0 {
                slip = slip.max(side.atan2(along.abs()).abs());
            }
        }
        let span = |v: &[f64]| v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min);
        ((span(&xs) + span(&ys)) / 4.0, slip.to_degrees())
    };
    let flat = circle(1);
    let lifted = circle(0);
    assert!(
        flat.0 > lifted.0 * 1.15,
        "flat out did not run wide: {} vs {}",
        flat.0,
        lifted.0
    );
    assert!(flat.1 > 10.0, "flat out barely slid: {}", flat.1);
    assert!(lifted.1 < flat.1 / 2.0, "lifting barely helped");
    assert!(
        (lifted.0 - KART_TURN_RADIUS_PX).abs() < KART_TURN_RADIUS_PX * 0.25,
        "radius {}",
        lifted.0
    );
}

#[test]
fn a_kart_held_into_a_wall_is_wedged_and_backs_itself_out() {
    let o = Oval::new();
    let w = o.world();
    let mut kart = kart_at(1, at(20, 7), 0.0);
    kart.driver_id = Some(1);
    let (mut tripped, mut worst) = (false, 0.0f64);
    kart.input = KartInput { throttle: 1, steer: 0 };
    for _ in 0..ticks(3.0) {
        update_kart(&mut kart, DT, &w);
        worst = worst.max(kart.stuck_ms);
        tripped |= kart.recover_ms > 0.0;
    }
    assert!(tripped, "held against a wall for three seconds and never called wedged");
    assert!(
        worst < KART_STUCK_SEC * 1000.0 + 50.0,
        "the stuck accumulator is not reset on the trip"
    );
    kart.recover_ms = KART_RECOVER_SEC * 1000.0;
    let x0 = kart.x;
    drive(&mut kart, &w, KART_RECOVER_SEC * 0.4, -1, -1);
    assert!(
        kart.recover_ms > 0.0,
        "the recovery window ended as soon as the kart started moving"
    );
    drive(&mut kart, &w, KART_RECOVER_SEC, -1, -1);
    assert_eq!(kart.recover_ms, 0.0, "the recovery window never ends");
    assert!(
        kart.x < x0 - TILE_SIZE * 0.5,
        "backing out covered only {}",
        x0 - kart.x
    );
}

#[test]
fn a_coasting_kart_at_a_standstill_is_not_wedged() {
    let o = Oval::new();
    let w = o.world();
    let mut kart = kart_at(1, at(12, 12), 0.0);
    kart.driver_id = Some(1);
    drive(&mut kart, &w, KART_STUCK_SEC * 3.0, 0, 0);
    assert_eq!(kart.stuck_ms, 0.0);
    assert_eq!(kart.recover_ms, 0.0);
}

#[test]
fn a_boost_pad_is_worth_more_than_the_throttle_and_the_gift_is_temporary() {
    let o = Oval::new();
    const SIDE: i32 = 80;
    let (tiles, blocked) = open_field(SIDE);
    let with_pads = |cols: std::ops::RangeInclusive<i32>| {
        let mut t = o.track.clone();
        t.boost = TileSet::new(SIDE, SIDE);
        for c in cols {
            t.boost.insert(c, SIDE / 2);
        }
        t
    };
    let plain = o.track.clone();
    let padded = with_pads(0..=SIDE - 1);
    let run = |track: &RaceTrack, throttle: i8, seconds: f64| {
        let w = KartWorld {
            tile_map: &tiles,
            blocked_tiles: &blocked,
            walls: None,
            track,
        };
        let mut kart = kart_at(1, at(4, SIDE / 2), 0.0);
        kart.driver_id = Some(42);
        kart.state = KartState::Drive;
        kart.vx = KART_MAX_SPEED_PX_PER_SEC;
        drive(&mut kart, &w, seconds, throttle, 0);
        kart
    };
    let flat = run(&plain, 1, 1.5);
    let pad = run(&padded, 1, 1.5);
    assert!(speed(&pad) > speed(&flat) * 1.15, "a pad added nothing");
    assert!(
        speed(&run(&padded, 0, 1.5)) > speed(&run(&plain, 0, 1.5)),
        "a pad did nothing with the throttle up"
    );

    let brief = with_pads(4..=10);
    let w = KartWorld {
        tile_map: &tiles,
        blocked_tiles: &blocked,
        walls: None,
        track: &brief,
    };
    let mut kart = kart_at(2, at(4, SIDE / 2), 0.0);
    kart.driver_id = Some(42);
    kart.state = KartState::Drive;
    kart.vx = KART_MAX_SPEED_PX_PER_SEC;
    drive(&mut kart, &w, 0.5, 1, 0);
    assert!(
        speed(&kart) > KART_MAX_SPEED_PX_PER_SEC * 1.05,
        "the pad never lifted it past the limit"
    );
    drive(&mut kart, &w, 3.0, 1, 0);
    assert!(
        speed(&kart) <= KART_MAX_SPEED_PX_PER_SEC * 1.02,
        "three seconds past the pad and still boosted"
    );
}

/// From `kartItems.int.test.ts`: a shield refuses a shove, and the car that gave it still pays.
#[test]
fn a_shield_refuses_a_shove_and_the_rammer_still_pays() {
    let mut a = create_kart(1, 100.0, 100.0, 0.0, None);
    let mut b = create_kart(2, 110.0, 100.0, 0.0, None);
    a.driver_id = Some(1);
    b.driver_id = Some(2);
    a.state = KartState::Drive;
    b.state = KartState::Drive;
    a.vx = 200.0;
    b.shield_ms = 3000.0;
    assert!(bump_karts(&mut a, &mut b));
    assert_eq!(b.vx, 0.0, "a shielded kart was shoved");
    assert!(a.vx < 200.0, "the car that rammed a shield kept all its speed");
    let mut c = create_kart(3, 100.0, 100.0, 0.0, None);
    let mut d = create_kart(4, 110.0, 100.0, 0.0, None);
    c.state = KartState::Drive;
    d.state = KartState::Drive;
    c.vx = 200.0;
    bump_karts(&mut c, &mut d);
    assert!(d.vx > 0.0, "an unshielded kart was not shoved either");
}
