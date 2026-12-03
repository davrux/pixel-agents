//! The race constants of `shared/src/office/constants.ts` (the kart, item, race and surface
//! numbers), with the first paragraph of each WHY. `pa-sim` re-exports them beside its own.

/// `TILE_SIZE`: one map cell in pixels.
pub const TILE_SIZE: f64 = 16.0;

/// Twenty tiles a second. 110 (seven tiles), 190 (twelve) and then 260 (sixteen) were each
/// reported as too slow — a long straight has to feel like one.
pub const KART_MAX_SPEED_PX_PER_SEC: f64 = 320.0;

/// Reverse is deliberately slow: it is for getting off a wall, not for racing backwards.
pub const KART_MAX_REVERSE_PX_PER_SEC: f64 = 55.0;

/// Both scale LINEARLY with the top speed, which is what keeps the throttle feeling the same:
/// 0.75 s from a standstill to the limit at 260 and at 320 alike.
pub const KART_ACCEL_PX_PER_SEC2: f64 = 425.0;

pub const KART_BRAKE_PX_PER_SEC2: f64 = 665.0;

/// Coasting loss per second, as a fraction — a kart slows when you let go, but does not stop dead.
pub const KART_DRAG_PER_SEC: f64 = 0.35;

/// Raised from 800 to 1212 with the speed, 2026-09-14: the handling is the relation `v² / r`
/// against the tyre budget, so holding `v²/(r·grip)` fixed is what makes a faster car the SAME car
/// — 260²/82 against 800 and 320²/82 against 1212 are the same choice in a corner.
pub const KART_GRIP_PX_PER_SEC2: f64 = 1212.0;

/// How much of the tyres' grip is spent on GOING rather than turning, as a share of
/// `KART_GRIP_PX_PER_SEC2` at full throttle.
pub const KART_POWER_GRIP_SHARE: f64 = 0.7;

/// How quickly the nose follows a slide, per second.
pub const KART_SLIDE_ALIGN_PER_SEC: f64 = 1.6;

/// Past this slip angle a kart counts as SLIDING — the cue for skid marks, and a world fact
/// rather than a drawing detail, so every viewer marks the same corner. About eleven degrees:
/// below that the line just looks wide.
pub const KART_SLIDE_ANGLE_RAD: f64 = 0.2;

/// The most a kart can yaw, in radians per second, and the share of that available at a standstill.
/// Not zero at rest, because a kart that cannot be aimed while parked is infuriating; not one
/// either, because spinning on the spot is not driving.
pub const KART_STEER_RAD_PER_SEC: f64 = 3.1;
/// The share of `KART_STEER_RAD_PER_SEC` available at a standstill.
pub const KART_STEER_AT_REST: f64 = 0.35;

/// The tightest circle a kart can be steered round, in pixels — about four and a half tiles. A
/// kart turns on a RADIUS (yaw = speed / radius), and this is deliberately TIGHTER than a car four
/// tiles long would really turn: a right-angle corner on a nine-tile road cannot be taken otherwise.
pub const KART_TURN_RADIUS_PX: f64 = 82.0;

/// Collision radius in pixels — half the kart's width, so two bodies touch when the pictures do.
pub const KART_RADIUS_PX: f64 = 13.0;

/// What the RAMMER gives away, as a share of the closing speed. Under 1 so a collision costs
/// both of them something, which is what makes ramming a trade rather than a free win.
pub const KART_BUMP_TRANSFER: f64 = 0.7;

/// What the rammed kart RECEIVES, as a multiple of the closing speed — deliberately above 1, so a
/// bump is not momentum-conserving.
pub const KART_BUMP_GAIN: f64 = 1.8;

/// The shove a bump always adds, in px/s, so touching at a crawl still nudges.
pub const KART_BUMP_MIN_PX_PER_SEC: f64 = 25.0;

/// How close a body must be to a kart's CENTRE to get in.
pub const KART_BOARD_REACH_TILES: f64 = 5.0;

/// How far BACK from a kart's middle its seat is, in pixels — where the driver is drawn.
pub const DRIVER_SEAT_OFFSET_PX: f64 = 4.0;

/// How long a kart is out of the race after leaving the ground, before it reappears. Long enough
/// to read as a punishment, short enough not to end the race for them.
pub const KART_FALL_SEC: f64 = 1.2;

/// How far a fallen kart may be put back, in tiles — the radius of the search for solid road.
pub const KART_RESPAWN_REACH_TILES: f64 = 6.0;

/// How far from an arriving player their kart may be parked.
pub const KART_PARK_REACH_TILES: f64 = 4.0;

/// What the tyres can do on ICE, as a share of what they do on road.
pub const ICE_GRIP: f64 = 0.25;

/// When a kart counts as WEDGED: asking for thrust and going nowhere for this long.
pub const KART_STUCK_SEC: f64 = 0.8;

/// How long a car has to be LOSING ground before it is told it is going the wrong way.
pub const KART_WRONG_WAY_SEC: f64 = 1.1;

/// How long a car may get NOWHERE before it is put back on the track.
pub const KART_LOST_SEC: f64 = 5.0;

/// How far a car has to get, along the leg it is on, to count as having got somewhere.
pub const KART_LOST_MOVE_TILES: f64 = 3.0;

/// How long the screen says a car has been put back, in seconds.
pub const KART_RESCUE_NOTICE_SEC: f64 = 2.0;

/// How far from a zone's arrival point a newcomer may be put when it is occupied, in tiles.
pub const SPAWN_SPREAD_TILES: f64 = 6.0;

/// How long a kart's BOOST item lasts, in seconds.
pub const ITEM_BOOST_SEC: f64 = 2.6;

/// How long a SHIELD holds off a shove and a spin, in seconds.
pub const ITEM_SHIELD_SEC: f64 = 6.0;

/// How long a dropped oil slick stays on the road, in seconds.
pub const ITEM_OIL_SEC: f64 = 20.0;

/// How long a car spins after touching oil, in seconds.
pub const ITEM_SPIN_SEC: f64 = 1.5;

/// How fast a spinning kart turns, in radians per second. Three-and-a-bit full turns a second, so
/// it reads as a spin rather than as a car changing its mind.
pub const ITEM_SPIN_RAD_PER_SEC: f64 = 21.0;

/// How much of its grip a spinning kart keeps: almost none, so it slides where it was going.
pub const ITEM_SPIN_GRIP: f64 = 0.15;

/// Below this, with the engine asking for something, a kart is not moving in any useful sense.
pub const KART_STUCK_SPEED_PX_PER_SEC: f64 = 14.0;

/// How long a wedged kart backs out for.
pub const KART_RECOVER_SEC: f64 = 1.1;

/// Simulation rate for a zone whose map is a race track. Steering at 20 Hz feels like posting
/// letters; the tick costs 19 µs (measured on uponu with 300 agents), so a race room can afford
/// three times as many of them, and the PATCH rate stays 20 Hz either way — this buys input
/// latency, not bandwidth.
pub const RACE_TICK_HZ: f64 = 60.0;

/// What a race can be set to before it starts, and the bounds every one of those numbers is
/// clamped to.
pub const RACE_MIN_LAPS: f64 = 1.0;

pub const RACE_MAX_LAPS: f64 = 30.0;

/// How long the lights are on, in seconds. A short list rather than a free number: it is a
/// countdown, and three choices cover "get on with it" to "let me get settled".
pub const RACE_COUNTDOWN_CHOICES: [f64; 3] = [3.0, 5.0, 10.0];

pub const RACE_DEFAULT_COUNTDOWN_SEC: f64 = 5.0;

// ── A race, as opposed to a track ─────────────────────────────────────────────
/// The lights, in milliseconds: three lamps a second apart and then a beat of green.
pub const RACE_COUNTDOWN_MS: f64 = 3700.0;

/// The longest a race may run before it is called, in ms.
pub const RACE_MAX_MS: f64 = 6.0 * 60.0 * 1000.0;

/// How long the field has once the WINNER is home, in ms.
pub const RACE_GRACE_MS: f64 = 45000.0;

// ── Off the road ──────────────────────────────────────────────────────────────
/// What the tyres find on grass and sand, as a share of what they find on tarmac.
pub const ROUGH_GRIP: f64 = 0.45;

/// What it does to the top speed, as a share. Grass is slower than tarmac even in a straight line.
pub const ROUGH_SPEED: f64 = 0.62;

/// A BOOST pad, as two numbers: how much faster it lets you go, and how hard it throws you there.
pub const BOOST_SPEED_FACTOR: f64 = 1.45;

/// How many computer drivers a track offers to start with — not "as many as the grid holds".
pub const RACE_DEFAULT_BOTS: f64 = 6.0;

/// …and the shove itself, as a multiple of the engine. Applied whether or not the throttle is
/// down, because a pad throws you: lifting on one is not a way to refuse it.
pub const BOOST_ACCEL_FACTOR: f64 = 2.2;

/// How long the raised ceiling OUTLIVES the pad, in seconds.
pub const BOOST_CARRY_SEC: f64 = 1.5;

/// How long the result board stays up before the track is free again.
pub const RACE_RESULTS_MS: f64 = 9000.0;
