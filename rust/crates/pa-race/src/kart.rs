//! `race/kart.ts`: how a kart moves — kinematics on a tile map, not physics.
//!
//! A kart keeps a continuous position (pixels), a heading and a velocity VECTOR, integrated per
//! tick, with a tyre LIMIT (`KART_GRIP_PX_PER_SEC2`) rather than a solver. The vector is what lets
//! a shove from the side live somewhere, so a kart can be pushed off a bridge. Four rules:
//!
//!  - **Collision is per AXIS**: a kart scraping a wall slides along it instead of stopping dead.
//!  - **`canStep` is not the arbiter here**: a kart checks WALLS and blocked tiles, and treats "no
//!    ground" as a fall rather than a refusal — driving off a bridge is the point.
//!  - **A gate may only be the next one**: cutting and reversing are worthless with no extra check.
//!  - **Falling is a state with a timer**, not a teleport.

use pa_world::layout::Walls;

use crate::constants::*;
use crate::grid::{GroundMap, TileSet, crossing_blocked, is_walkable};
use crate::items::KartItem;
use crate::jsmath::{atan2, cos, hypot, sign, sin};
use crate::kart_spec::{DEFAULT_KART_SPEC, kart_spec};
use crate::track::{
    RaceTrack, gate_at, gate_behind, heading_from, is_boost, is_ice, is_rough, next_gate, next_point, wrap_angle,
};

/// `KartInput`: what a driver is asking for, three values each — a keyboard, not an axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KartInput {
    /// 1 = throttle, -1 = brake/reverse, 0 = coast.
    pub throttle: i8,
    /// 1 = right, -1 = left, 0 = straight.
    pub steer: i8,
}

/// `KartState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KartState {
    #[default]
    Idle,
    Drive,
    Fall,
}

impl KartState {
    pub fn as_str(self) -> &'static str {
        match self {
            KartState::Idle => "idle",
            KartState::Drive => "drive",
            KartState::Fall => "fall",
        }
    }

    pub fn parse(s: &str) -> Option<KartState> {
        match s {
            "idle" => Some(KartState::Idle),
            "drive" => Some(KartState::Drive),
            "fall" => Some(KartState::Fall),
            _ => None,
        }
    }
}

/// `Kart`. See the TypeScript interface for the long WHY of each field; the short version is kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Kart {
    pub id: i32,
    /// Pixel centre.
    pub x: f64,
    pub y: f64,
    /// Radians, 0 = east, growing clockwise on screen (y points down).
    pub heading: f64,
    /// Velocity, px/s. Thrust goes along the heading; what is left sideways is drift and shove.
    pub vx: f64,
    pub vy: f64,
    pub state: KartState,
    /// The character driving, or None for a parked kart.
    pub driver_id: Option<i32>,
    /// Whose car this is — the only one who may drive it (one kart per person on the track).
    pub owner_id: Option<i32>,
    pub input: KartInput,
    /// Last gate passed, as an index into the track's gates.
    pub gate: usize,
    pub lap: i32,
    /// Counts down while falling.
    pub fall_timer: f64,
    /// Milliseconds of raised speed ceiling left from a boost pad (engine-only).
    pub boost_ms: f64,
    /// Crossed the finish for the last lap. Owned by the RACE, never by the model.
    pub finished: bool,
    /// Which `KartSpec` this one is built to. An unknown id drives as the default.
    pub spec: String,
    /// Which car it looks like — an index into `VEHICLE_ART`.
    pub art: u32,
    /// Sliding right now (a synced decision: the skid marks).
    pub sliding: bool,
    /// The car's own lap clock in ms, race or no race.
    pub lap_ms: f64,
    pub last_lap_ms: f64,
    pub best_lap_ms: f64,
    /// Travelling the wrong way round the circuit (a world fact).
    pub wrong_way: bool,
    /// How long, in ms, this car has been losing ground.
    pub wrong_ms: f64,
    /// How long, in ms, since this car last got anywhere — and where it was then.
    pub lost_ms: f64,
    pub anchor_x: f64,
    pub anchor_y: f64,
    /// How long, in ms, the engine has been asking for something and the ground has not moved.
    pub stuck_ms: f64,
    /// Counts down while a wedged kart backs itself out (a Schmitt trigger with `stuck_ms`).
    pub recover_ms: f64,
    /// What this driver is holding (on the KART: you lose it when you get out).
    pub item: KartItem,
    /// While > 0, shoves and oil do nothing to this car.
    pub shield_ms: f64,
    /// While > 0, this car is spinning.
    pub spin_ms: f64,
    /// Counts down after the car has been PUT somewhere (a fall, a rescue) — one line on screen.
    pub rescue_ms: f64,
}

/// `KartWorld`: what a kart drives on.
#[derive(Clone, Copy, Debug)]
pub struct KartWorld<'a> {
    pub tile_map: &'a GroundMap,
    pub blocked_tiles: &'a TileSet,
    pub walls: Option<&'a Walls>,
    pub track: &'a RaceTrack,
}

/// What `update_kart` reports, so the caller decides what a lap MEANS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KartTick {
    pub lapped: bool,
    pub fell: bool,
}

const NEUTRAL_INPUT: KartInput = KartInput { throttle: 0, steer: 0 };

/// `createKart`.
pub fn create_kart(id: i32, x: f64, y: f64, heading: f64, owner_id: Option<i32>) -> Kart {
    Kart {
        id,
        x,
        y,
        heading,
        vx: 0.0,
        vy: 0.0,
        state: KartState::Idle,
        driver_id: None,
        owner_id,
        input: NEUTRAL_INPUT,
        gate: 0,
        lap: 0,
        fall_timer: 0.0,
        boost_ms: 0.0,
        finished: false,
        spec: DEFAULT_KART_SPEC.id.to_owned(),
        art: 0,
        sliding: false,
        item: KartItem::None,
        shield_ms: 0.0,
        spin_ms: 0.0,
        rescue_ms: 0.0,
        wrong_way: false,
        wrong_ms: 0.0,
        lost_ms: 0.0,
        anchor_x: x,
        anchor_y: y,
        stuck_ms: 0.0,
        recover_ms: 0.0,
        lap_ms: 0.0,
        last_lap_ms: 0.0,
        best_lap_ms: 0.0,
    }
}

#[inline]
fn tile_of(px: f64) -> i32 {
    (px / TILE_SIZE).floor() as i32
}

/// `onTrack`: is this pixel on ground a kart may be on? Walls are edges and handled by the mover.
#[inline]
fn on_track(world: &KartWorld, x: f64, y: f64) -> bool {
    is_walkable(tile_of(x), tile_of(y), world.tile_map, world.blocked_tiles)
}

/// `crossable`: is there a wall edge between these two pixels? Only ever one step in one axis.
#[inline]
fn crossable(world: &KartWorld, fx: f64, fy: f64, tx: f64, ty: f64) -> bool {
    let (c0, r0, c1, r1) = (tile_of(fx), tile_of(fy), tile_of(tx), tile_of(ty));
    if c0 == c1 && r0 == r1 {
        return true;
    }
    !crossing_blocked(world.walls, world.tile_map.cols, c0, r0, c1, r1)
}

/// `solid`: a blocked tile stops a kart; open air does not. The map's edge is a wall.
#[inline]
fn solid(world: &KartWorld, x: f64, y: f64) -> bool {
    let (col, row) = (tile_of(x), tile_of(y));
    if !world.tile_map.in_bounds(col, row) {
        return true;
    }
    world.blocked_tiles.contains(col, row)
}

/// `facingFromHeading`: which of the four ways a BODY can face is closest — quadrants, so the
/// diagonals go to the horizontal facings (a driver seen from the side reads as driving).
pub fn facing_from_heading(heading: f64) -> u8 {
    let a = wrap_angle(heading);
    let q = std::f64::consts::PI / 4.0;
    if a < q || a >= 7.0 * q {
        2 // east → RIGHT
    } else if a < 3.0 * q {
        0 // south → DOWN
    } else if a < 5.0 * q {
        1 // west → LEFT
    } else {
        3 // north → UP
    }
}

/// `updateKart`: one tick of one kart.
pub fn update_kart(kart: &mut Kart, dt: f64, world: &KartWorld) -> KartTick {
    if kart.state == KartState::Fall {
        kart.fall_timer -= dt;
        if kart.fall_timer <= 0.0 {
            respawn(kart, world);
        }
        return KartTick::default();
    }
    // The lap clock runs for anybody who is out there, race or no race.
    if kart.driver_id.is_some() && !kart.finished {
        kart.lap_ms += dt * 1000.0;
    }
    let input = if kart.driver_id.is_none() || kart.finished {
        NEUTRAL_INPUT
    } else {
        kart.input
    };
    let spec = kart_spec(&kart.spec);
    // What an item left behind: both clocks run only for somebody in a seat.
    if kart.driver_id.is_none() {
        kart.shield_ms = 0.0;
        kart.spin_ms = 0.0;
    } else {
        kart.shield_ms = (kart.shield_ms - dt * 1000.0).max(0.0);
        kart.spin_ms = (kart.spin_ms - dt * 1000.0).max(0.0);
    }
    kart.rescue_ms = (kart.rescue_ms - dt * 1000.0).max(0.0);
    // A SPIN turns the car and nothing else; the tyres are down to ITEM_SPIN_GRIP further down.
    if kart.spin_ms > 0.0 {
        kart.heading = wrap_angle(kart.heading + ITEM_SPIN_RAD_PER_SEC * dt);
    }

    let fx = cos(kart.heading);
    let fy = sin(kart.heading);

    // ── steering: yaw from a RADIUS, floored so a parked kart stays aimable; reversing steers the
    // other way round.
    let mut along = kart.vx * fx + kart.vy * fy;
    if input.steer != 0 {
        let speed = along.abs();
        let yaw =
            (KART_STEER_RAD_PER_SEC * KART_STEER_AT_REST).max(KART_STEER_RAD_PER_SEC.min(speed / spec.turn_radius));
        let sign_ = if along < 0.0 { -1.0 } else { 1.0 };
        kart.heading = wrap_angle(kart.heading + f64::from(input.steer) * sign_ * yaw * dt);
    }

    // ── thrust, drag and grip, after the turn so thrust goes where the kart NOW points.
    let hx = cos(kart.heading);
    let hy = sin(kart.heading);
    along = kart.vx * hx + kart.vy * hy;
    let mut side = -kart.vx * hy + kart.vy * hx;

    // One tyre budget for going and turning (the friction circle).
    let power = if input.throttle != 0 {
        KART_POWER_GRIP_SHARE
    } else {
        0.0
    };
    let (col, row) = (tile_of(kart.x), tile_of(kart.y));
    let off_road = is_rough(world.track, col, row);
    // ICE: the tyres stop working and nothing else changes (rough wins where both are painted).
    let icy = !off_road && is_ice(world.track, col, row);
    let surface = if off_road {
        ROUGH_GRIP
    } else if icy {
        ICE_GRIP
    } else {
        1.0
    };
    // A BOOST pad throws you whether or not the throttle is down, only while on it.
    let boosting = !off_road && is_boost(world.track, col, row) && kart.driver_id.is_some();
    if input.throttle > 0 {
        along += spec.accel
            * dt
            * if off_road {
                ROUGH_SPEED
            } else if icy {
                ICE_GRIP
            } else {
                1.0
            };
    } else if input.throttle < 0 {
        along -= spec.brake * dt * if icy { ICE_GRIP } else { 1.0 };
    }
    if boosting && along >= 0.0 {
        along += spec.accel * BOOST_ACCEL_FACTOR * dt;
    }
    along -= along * (KART_DRAG_PER_SEC * dt).min(1.0);
    // The raised ceiling OUTLIVES the pad, or the cap cuts the extra away the instant it ends.
    kart.boost_ms = if boosting {
        BOOST_CARRY_SEC * 1000.0
    } else {
        (kart.boost_ms - dt * 1000.0).max(0.0)
    };
    let ceiling = spec.max_speed
        * if off_road {
            ROUGH_SPEED
        } else if kart.boost_ms > 0.0 {
            BOOST_SPEED_FACTOR
        } else {
            1.0
        };
    along = (-KART_MAX_REVERSE_PX_PER_SEC).max(ceiling.min(along));

    // The tyres kill at most this much sideways speed this tick — a LIMIT, not a fraction.
    let lateral = spec.grip
        * surface
        * if kart.spin_ms > 0.0 { ITEM_SPIN_GRIP } else { 1.0 }
        * (1.0 - power * power).max(0.0).sqrt();
    let bite = lateral * dt;
    side -= sign(side) * side.abs().min(bite);

    if along.abs() < 1.0 && input.throttle == 0 {
        along = 0.0;
    }
    // Far below a pixel per second, or the deadzone wipes out every slide.
    if side.abs() < 0.05 {
        side = 0.0;
    }
    kart.vx = hx * along - hy * side;
    kart.vy = hy * along + hx * side;

    // The nose follows the slide (self-aligning), so holding a turn settles at a drift angle.
    if side != 0.0 && along.abs() > 1.0 {
        let slip = atan2(side, along.abs());
        kart.heading = wrap_angle(kart.heading + slip * (KART_SLIDE_ALIGN_PER_SEC * dt).min(1.0));
        kart.sliding = slip.abs() > KART_SLIDE_ANGLE_RAD && along.abs() > 40.0;
    } else {
        kart.sliding = false;
    }

    kart.state = if kart.driver_id.is_none() {
        KartState::Idle
    } else {
        KartState::Drive
    };

    // ── moving, per axis.
    let dx = kart.vx * dt;
    let dy = kart.vy * dt;
    if dx != 0.0 || dy != 0.0 {
        if crossable(world, kart.x, kart.y, kart.x + dx, kart.y) && !solid(world, kart.x + dx, kart.y) {
            kart.x += dx;
        } else {
            kart.vx *= -0.15; // a nudge back off the wall, and most of the pace gone
        }
        if crossable(world, kart.x, kart.y, kart.x, kart.y + dy) && !solid(world, kart.x, kart.y + dy) {
            kart.y += dy;
        } else {
            kart.vy *= -0.15;
        }
    }

    // ── wedged: counted after the move; the recovery is a COUNTDOWN so backing out cannot cancel it.
    if kart.recover_ms > 0.0 {
        kart.recover_ms = (kart.recover_ms - dt * 1000.0).max(0.0);
    } else if kart.driver_id.is_some() && input.throttle != 0 && hypot(kart.vx, kart.vy) < KART_STUCK_SPEED_PX_PER_SEC {
        kart.stuck_ms += dt * 1000.0;
        if kart.stuck_ms >= KART_STUCK_SEC * 1000.0 {
            kart.stuck_ms = 0.0;
            kart.recover_ms = KART_RECOVER_SEC * 1000.0;
        }
    } else {
        kart.stuck_ms = 0.0;
    }

    // ── off the edge.
    if !on_track(world, kart.x, kart.y) {
        kart.state = KartState::Fall;
        kart.fall_timer = KART_FALL_SEC;
        kart.vx = 0.0;
        kart.vy = 0.0;
        return KartTick {
            lapped: false,
            fell: true,
        };
    }

    // ── gates: only the next one counts.
    if let Some(here) = gate_at(world.track, tile_of(kart.x), tile_of(kart.y))
        && here.index == next_gate(world.track, kart.gate).index
    {
        let index = here.index;
        kart.gate = index;
        if index == 0 {
            kart.lap += 1;
            // The run out of the pits to the line is not a lap and must not become a record.
            if kart.lap > 1 {
                kart.last_lap_ms = kart.lap_ms;
                if kart.best_lap_ms == 0.0 || kart.lap_ms < kart.best_lap_ms {
                    kart.best_lap_ms = kart.lap_ms;
                }
            }
            kart.lap_ms = 0.0;
            return KartTick {
                lapped: true,
                fell: false,
            };
        }
    }
    KartTick::default()
}

/// `roomForKart`: ground a car's BODY can stand on — walkable, not rough, and walkable all eight
/// round (a car is wider than a cell).
pub fn room_for_kart(world: &KartWorld, col: i32, row: i32) -> bool {
    if !is_walkable(col, row, world.tile_map, world.blocked_tiles) {
        return false;
    }
    if is_rough(world.track, col, row) {
        return false;
    }
    for dr in -1..=1 {
        for dc in -1..=1 {
            if !is_walkable(col + dc, row + dr, world.tile_map, world.blocked_tiles) {
                return false;
            }
        }
    }
    true
}

/// `ringOut`: the cells within `reach` of one, nearest first (stable, like JavaScript's sort).
fn ring_out(col: i32, row: i32, reach: i32, from: f64) -> Vec<(i32, i32, f64)> {
    let mut spots = Vec::new();
    for dr in -reach..=reach {
        for dc in -reach..=reach {
            let d = hypot(f64::from(dc), f64::from(dr));
            if d < from || d > f64::from(reach) {
                continue;
            }
            spots.push((col + dc, row + dr, d));
        }
    }
    spots.sort_by(|a, b| a.2.total_cmp(&b.2));
    spots
}

/// `parkNear`: where to park a car for somebody who has just arrived, or None — nearest suitable
/// cell first but never their own, clear of every car in `taken`, facing the way the ROAD runs on
/// that leg. Returns `(x, y, heading)`.
pub fn park_near(world: &KartWorld, x: f64, y: f64, taken: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let clear = KART_RADIUS_PX * 2.0;
    for (c, r, _) in ring_out(tile_of(x), tile_of(y), KART_PARK_REACH_TILES as i32, 1.0) {
        if !room_for_kart(world, c, r) {
            continue;
        }
        let px = f64::from(c) * TILE_SIZE + TILE_SIZE / 2.0;
        let py = f64::from(r) * TILE_SIZE + TILE_SIZE / 2.0;
        if taken.iter().any(|t| hypot(t.0 - px, t.1 - py) < clear) {
            continue;
        }
        let leg = &world.track.gates[gate_behind(world.track, px, py)];
        return Some((px, py, heading_from(world.track, leg)));
    }
    None
}

/// `roadNear`: solid road near a point that is no nearer the next gate than where it fell (or
/// falling off would be a shortcut).
fn road_near(world: &KartWorld, x: f64, y: f64, gate: usize) -> Option<(f64, f64)> {
    let target = next_point(world.track, gate);
    let fell_gap = hypot(target.0 - x, target.1 - y);
    for (c, r, _) in ring_out(tile_of(x), tile_of(y), KART_RESPAWN_REACH_TILES as i32, 0.0) {
        if !room_for_kart(world, c, r) {
            continue;
        }
        let px = f64::from(c) * TILE_SIZE + TILE_SIZE / 2.0;
        let py = f64::from(r) * TILE_SIZE + TILE_SIZE / 2.0;
        if hypot(target.0 - px, target.1 - py) < fell_gap {
            continue;
        }
        return Some((px, py));
    }
    None
}

/// `respawn`: put a fallen kart back on the road it fell off, pointing at what it was heading for
/// — the last gate only as the fallback.
pub fn respawn(kart: &mut Kart, world: &KartWorld) {
    if let Some((x, y)) = road_near(world, kart.x, kart.y, kart.gate) {
        kart.x = x;
        kart.y = y;
        let target = next_point(world.track, kart.gate);
        kart.heading = wrap_angle(atan2(target.1 - kart.y, target.0 - kart.x));
    } else {
        let gate = world.track.gates.get(kart.gate).unwrap_or(&world.track.gates[0]);
        kart.x = gate.x;
        kart.y = gate.y;
        kart.heading = heading_from(world.track, gate);
    }
    kart.vx = 0.0;
    kart.vy = 0.0;
    kart.fall_timer = 0.0;
    kart.state = if kart.driver_id.is_none() {
        KartState::Idle
    } else {
        KartState::Drive
    };
    // A fresh spell of trouble: re-anchor, and the jam is over by construction.
    kart.anchor_x = kart.x;
    kart.anchor_y = kart.y;
    kart.lost_ms = 0.0;
    kart.stuck_ms = 0.0;
    kart.recover_ms = 0.0;
    kart.rescue_ms = KART_RESCUE_NOTICE_SEC * 1000.0;
}

/// `bumpKarts`: push two overlapping karts apart and trade the speed along the line between them.
/// Not an impulse solver: the rammed kart RECEIVES more than the rammer gives (`KART_BUMP_GAIN`),
/// and a shield refuses the shove (only the shove — the pair is still separated).
pub fn bump_karts(a: &mut Kart, b: &mut Kart) -> bool {
    if a.state == KartState::Fall || b.state == KartState::Fall {
        return false;
    }
    let mut nx = b.x - a.x;
    let mut ny = b.y - a.y;
    let dist = hypot(nx, ny);
    let touching = KART_RADIUS_PX * 2.0;
    if dist >= touching {
        return false;
    }
    if dist < 0.001 {
        // Exactly on top of each other: derived from the ids so every run separates them alike.
        nx = if a.id <= b.id { 1.0 } else { -1.0 };
        ny = 0.0;
    } else {
        nx /= dist;
        ny /= dist;
    }
    let overlap = (touching - dist) / 2.0 + 0.01;
    a.x -= nx * overlap;
    a.y -= ny * overlap;
    b.x += nx * overlap;
    b.y += ny * overlap;

    let closing = (a.vx - b.vx) * nx + (a.vy - b.vy) * ny;
    let shove = KART_BUMP_MIN_PX_PER_SEC.max(closing.max(0.0) * KART_BUMP_GAIN);
    if b.shield_ms <= 0.0 {
        b.vx += nx * shove;
        b.vy += ny * shove;
    }
    a.vx -= nx * closing.max(0.0) * KART_BUMP_TRANSFER;
    a.vy -= ny * closing.max(0.0) * KART_BUMP_TRANSFER;
    true
}

/// `updateLost`: is this car getting anywhere — warn when it has been going the wrong way (against
/// the CHORD of the leg it is on, both going and pointing backwards), and put it back on the
/// track when it has got nowhere for `KART_LOST_SEC`. Must not be asked while the field is held
/// on the grid.
pub fn update_lost(kart: &mut Kart, world: &KartWorld, dt: f64) {
    let driving = kart.driver_id.is_some() && kart.state == KartState::Drive && !kart.finished;
    if !driving {
        kart.wrong_ms = 0.0;
        kart.lost_ms = 0.0;
        kart.anchor_x = kart.x;
        kart.anchor_y = kart.y;
        kart.wrong_way = false;
        return;
    }
    let speed = hypot(kart.vx, kart.vy);
    // The leg from WHERE THE CAR IS, not from `kart.gate` (which can describe a leg it left).
    let at = gate_behind(world.track, kart.x, kart.y);
    let ahead = next_point(world.track, at);
    let behind = world.track.gates.get(at).unwrap_or(&world.track.gates[0]);
    let lx = ahead.0 - behind.x;
    let ly = ahead.1 - behind.y;
    let leg = hypot(lx, ly);

    let mut backwards = false;
    if speed >= 30.0 && leg >= 1.0 {
        let going = (kart.vx * lx + kart.vy * ly) / (speed * leg);
        let facing = (cos(kart.heading) * lx + sin(kart.heading) * ly) / leg;
        backwards = going < -0.35 && facing < -0.35;
    }
    kart.wrong_ms = if backwards { kart.wrong_ms + dt * 1000.0 } else { 0.0 };
    kart.wrong_way = kart.wrong_ms >= KART_WRONG_WAY_SEC * 1000.0;

    // A car nobody is asking anything of is PARKED, not lost (held, not cleared).
    if kart.input.throttle == 0 && kart.input.steer == 0 {
        return;
    }
    // Has the car GOT anywhere since the trouble started? Three tiles from the anchor, forwards.
    let dx = kart.x - kart.anchor_x;
    let dy = kart.y - kart.anchor_y;
    let along = if leg >= 1.0 {
        (dx * lx + dy * ly) / leg
    } else {
        hypot(dx, dy)
    };
    if along > 0.0 && hypot(dx, dy) >= KART_LOST_MOVE_TILES * TILE_SIZE {
        kart.anchor_x = kart.x;
        kart.anchor_y = kart.y;
        kart.lost_ms = 0.0;
        return;
    }
    kart.lost_ms += dt * 1000.0;
    if kart.lost_ms < KART_LOST_SEC * 1000.0 {
        return;
    }
    respawn(kart, world);
    kart.lost_ms = 0.0;
    kart.wrong_ms = 0.0;
    kart.wrong_way = false;
}
