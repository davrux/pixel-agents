//! `race/racerDriver.ts`: the computer driver — what a racer asks of its kart each tick, from what
//! it can see of the road (a probe along the ARC it is about to drive, pure pursuit) and its skill.
//! It never reverses except to back out of a wedge.

use std::sync::LazyLock;

use crate::constants::{ICE_GRIP, KART_MAX_SPEED_PX_PER_SEC, KART_RADIUS_PX, TILE_SIZE};
use crate::grid::is_walkable;
use crate::items::KartItem;
use crate::js_round;
use crate::jsmath::{atan2, cos, hypot, sin};
use crate::kart::{Kart, KartInput, KartState, KartWorld};
use crate::kart_spec::kart_spec;
use crate::track::{is_ice, is_rough, next_point};

/// How far ahead a perfect driver looks, as a TIME at the speed it is doing.
const LOOK_SECONDS: f64 = 1.15;
/// How far down the road the aim point sits, as a time at the speed being carried.
const PURSUIT_SECONDS: f64 = 0.55;
const LOOK_TILES_MIN: f64 = 7.0;
const LOOK_TILES_MAX: f64 = 34.0;
/// What the slowest driver runs at, as a fraction of top speed; skill scales from here to 1.
const PACE_FLOOR: f64 = 0.62;
/// Clear road ahead (tiles) a computer driver wants before it spends a BOOST.
const BOOST_ROOM_TILES: f64 = 16.0;
/// Below this much road left and right combined, a stretch counts as tight.
const TIGHT_TILES: f64 = 3.2;
/// How far to each side the road is measured, in tiles.
const BESIDE_TILES: f64 = 8.0;
/// How much of the tyres' cornering speed a computer driver dares to carry (measured on the Ring).
const CORNER_PACE: f64 = 0.75;
/// Candidate steering offsets, smallest correction first, both ways round.
static OFFSETS: LazyLock<Vec<f64>> = LazyLock::new(|| {
    let mut out = vec![0.0];
    let mut deg = 10.0;
    while deg <= 120.0 {
        out.push((deg * std::f64::consts::PI) / 180.0);
        out.push((-deg * std::f64::consts::PI) / 180.0);
        deg += 10.0;
    }
    out
});

/// `RacerSkill`: a computer driver's competence, 0…1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RacerSkill {
    pub level: f64,
}

const PI: f64 = std::f64::consts::PI;

/// `room`: how far the ROAD (walkable and not rough; ice counts as road) holds along a heading, in
/// tiles, sweeping a corridor a kart wide — along an arc of the given signed curvature (0 = ray).
fn room(kart: &Kart, world: &KartWorld, heading: f64, max_tiles: f64, curvature: f64) -> f64 {
    let ok = |x: f64, y: f64| -> bool {
        let col = (x / TILE_SIZE).floor() as i32;
        let row = (y / TILE_SIZE).floor() as i32;
        is_walkable(col, row, world.tile_map, world.blocked_tiles) && !is_rough(world.track, col, row)
    };
    let step = TILE_SIZE / 2.0;
    let mut x = kart.x;
    let mut y = kart.y;
    let mut dir = heading;
    let mut t = 1.0;
    while t <= max_tiles * 2.0 {
        dir += curvature * step;
        x += cos(dir) * step;
        y += sin(dir) * step;
        let px = -sin(dir) * KART_RADIUS_PX;
        let py = cos(dir) * KART_RADIUS_PX;
        if !ok(x, y) || !ok(x + px, y + py) || !ok(x - px, y - py) {
            return (t - 1.0) / 2.0;
        }
        t += 1.0;
    }
    max_tiles
}

#[inline]
fn wrap_pi(mut a: f64) -> f64 {
    while a > PI {
        a -= PI * 2.0;
    }
    while a < -PI {
        a += PI * 2.0;
    }
    a
}

/// `racerInput`: what this driver asks of its kart this tick.
pub fn racer_input(kart: &Kart, world: &KartWorld, skill: RacerSkill) -> KartInput {
    // Home on a STAGE: slow down and stop rather than wrap round and drive back down the course.
    if kart.finished && world.track.sprint {
        return KartInput {
            throttle: if hypot(kart.vx, kart.vy) > 25.0 { -1 } else { 0 },
            steer: 0,
        };
    }
    let level = skill.level.clamp(0.0, 1.0);
    let reach = (hypot(kart.vx, kart.vy).max(KART_MAX_SPEED_PX_PER_SEC * 0.35) * LOOK_SECONDS) / TILE_SIZE;
    let look = LOOK_TILES_MIN.max(LOOK_TILES_MAX.min(js_round(reach * (0.55 + 0.45 * level))));
    let target = next_point(world.track, kart.gate);
    let to_gate = atan2(target.1 - kart.y, target.0 - kart.x);

    let speed0 = hypot(kart.vx, kart.vy);
    let course0 = if speed0 > 5.0 {
        atan2(kart.vy, kart.vx)
    } else {
        kart.heading
    };
    // The pure-pursuit lookahead, NOT the clearance horizon — skill decides when to lift, not what
    // geometry a corner has.
    let l = (TILE_SIZE * 4.0).max(speed0 * PURSUIT_SECONDS);
    let arc_to = |aim: f64| -> f64 { (2.0 * sin(wrap_pi(aim - course0))) / l };
    // Widen the line until the road holds, judging each candidate by the ARC it commits to.
    let mut want = to_gate;
    let mut best = -1.0;
    for &off in OFFSETS.iter() {
        let aim = to_gate + off;
        let r = room(kart, world, course0, look, arc_to(aim));
        if r > best {
            best = r;
            want = aim;
            if r == look {
                break;
            }
        }
    }
    let diff = wrap_pi(want - kart.heading);
    let recover = wrap_pi(to_gate - kart.heading);

    let speed = hypot(kart.vx, kart.vy);
    // Wedged: back out, swinging the nose towards the gate (reversing steers the other way round).
    if kart.recover_ms > 0.0 {
        return KartInput {
            throttle: -1,
            steer: if recover > 0.0 { -1 } else { 1 },
        };
    }
    let (col, row) = ((kart.x / TILE_SIZE).floor() as i32, (kart.y / TILE_SIZE).floor() as i32);
    // ALREADY off the road: drive back towards the next gate and never mind the probe.
    if is_rough(world.track, col, row) {
        return KartInput {
            throttle: if speed < KART_MAX_SPEED_PX_PER_SEC * 0.35 { 1 } else { 0 },
            steer: if recover > 0.05 {
                1
            } else if recover < -0.05 {
                -1
            } else {
                0
            },
        };
    }
    let course = if speed > 5.0 {
        atan2(kart.vy, kart.vx)
    } else {
        kart.heading
    };
    let ahead = room(kart, world, course, look + 1.0, arc_to(want));
    let beside = room(kart, world, course + PI / 2.0, BESIDE_TILES, 0.0)
        + room(kart, world, course - PI / 2.0, BESIDE_TILES, 0.0);
    let tight = beside < TIGHT_TILES;
    // The bend the road is about to make, inverted from a straight probe: r = d²/(2h). A SPEED cap
    // for the bend, not a braking distance (this car can always stop in time).
    let straight_ahead = room(kart, world, course, look, 0.0);
    let half = (beside / 2.0).max(1.0);
    let bend_radius = ((straight_ahead * straight_ahead) / (2.0 * half)) * TILE_SIZE;
    let spec = kart_spec(&kart.spec);
    // The grip the car ACTUALLY has where it stands — a quarter of it on ice.
    let icy = is_ice(world.track, col, row);
    let corner = CORNER_PACE * (spec.grip * if icy { ICE_GRIP } else { 1.0 } * bend_radius).sqrt();
    let lift = (look * 0.62) * (1.25 - 0.45 * level);
    let crawl = KART_MAX_SPEED_PX_PER_SEC * (0.2 + 0.14 * level);
    let pace = KART_MAX_SPEED_PX_PER_SEC * (PACE_FLOOR + (1.0 - PACE_FLOOR) * level);
    let limit = corner.min(if tight {
        pace.min(KART_MAX_SPEED_PX_PER_SEC * (0.42 + 0.16 * level))
    } else {
        pace
    });
    // The crawl floor only where there is somewhere to move TO, or it pins a car into the barrier.
    let floor = speed < crawl && ahead > 0.5;
    let throttle = if (ahead >= lift && speed < limit) || floor {
        1
    } else if ahead < look * 0.22 || speed > limit * 1.25 {
        -1
    } else {
        0
    };
    let steer = if diff > 0.05 {
        1
    } else if diff < -0.05 {
        -1
    } else {
        0
    };
    KartInput { throttle, steer }
}

/// `racerUsesItem`: does this computer driver spend what it is holding, this tick? A shield and
/// oil at once; a boost when the road ahead is open (and not while already boosting).
pub fn racer_uses_item(kart: &Kart, world: &KartWorld) -> bool {
    if kart.item == KartItem::None || kart.finished || kart.state != KartState::Drive {
        return false;
    }
    if kart.item != KartItem::Boost {
        return true;
    }
    if kart.boost_ms > 0.0 {
        return false;
    }
    let speed = hypot(kart.vx, kart.vy);
    let course = if speed > 5.0 {
        atan2(kart.vy, kart.vx)
    } else {
        kart.heading
    };
    room(kart, world, course, BOOST_ROOM_TILES, 0.0) >= BOOST_ROOM_TILES
}
