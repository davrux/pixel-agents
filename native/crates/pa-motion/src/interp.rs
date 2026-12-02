//! Interpolation of synced positions (SCENE-31, SCENE-38, SCENE-61, RENDER-30).
//!
//! * characters and pets: `k = 1 - exp(-18 * min(delta/1000, 0.1))`, `x += (tx - x) * k`; initial
//!   `x = tx`; no extrapolation;
//! * karts, BEFORE the camera: `k = 1 - exp(-30 * min(delta/1000, 0.1))` towards the snapshot
//!   CARRIED along its synced velocity by `clamp(now - snapAt, 0, 50 ms)`, heading eased the short
//!   way round.
//!
//! [`ease_steps`] gives the same answer for `n` identical frames in closed form, which is how a
//! frame that was not drawn catches up when the application only draws at boundaries.
//! [`visibly_converging`] is the scheduler's question: does a quantised screen position still change?

use pa_shared::js;

/// Character and pet ease rate per second (`18`, `OfficeScene.ts:2654`).
pub const EASE_RATE_PER_SEC: f64 = 18.0;
/// Kart catch-up rate per second (`KART_CATCH_UP_PER_SEC`, `render/kartMotion.ts:42`).
pub const KART_CATCH_UP_PER_SEC: f64 = 30.0;
/// How far past its last snapshot a kart may be carried, ms (`KART_CARRY_MS`).
pub const KART_CARRY_MS: f64 = 50.0;
/// The largest frame delta the ease uses, seconds.
pub const MAX_DELTA_SEC: f64 = 0.1;
/// A pawn further than this from its target on either axis keeps the loop busy (px).
pub const BUSY_DISTANCE_PX: f64 = 0.4;
/// A kart further than this from its heading keeps the loop busy (radians).
pub const BUSY_HEADING_RAD: f64 = 0.02;

/// Interpolation factor for a frame delta in ms (`ease k`): `1 - exp(-18 * min(dt/1000, 0.1))`.
pub fn ease_k(dt_ms: f64) -> f64 {
    1.0 - (-EASE_RATE_PER_SEC * js::min(dt_ms / 1000.0, MAX_DELTA_SEC)).exp()
}

/// The kart factor for a frame delta in ms: `1 - exp(-30 * min(dt/1000, 0.1))`.
pub fn kart_k(dt_ms: f64) -> f64 {
    1.0 - (-KART_CATCH_UP_PER_SEC * js::min(dt_ms / 1000.0, MAX_DELTA_SEC)).exp()
}

/// One ease step of a value towards a target.
pub fn ease(x: f64, target: f64, k: f64) -> f64 {
    x + (target - x) * k
}

/// `n` identical ease steps at once: `target + (x - target) * (1 - k)^n`, where
/// `(1 - k)^n = exp(-rate * min(dt, 0.1) * n)`. Equal to stepping `n` times up to float rounding
/// (the tick-exact path is a loop of [`ease`]).
pub fn ease_steps(x: f64, target: f64, dt_ms: f64, rate: f64, n: u32) -> f64 {
    let decay = (-rate * js::min(dt_ms / 1000.0, MAX_DELTA_SEC) * f64::from(n)).exp();
    target + (x - target) * decay
}

/// A character or pet position being smoothed towards its synced target.
///
/// The TypeScript leaves `x` undefined until the first frame that syncs entities and reads
/// `x ?? tx`; a pawn created and re-targeted before that frame (the idle gate skips frames) is
/// therefore drawn at the LATEST target, which `retarget` reproduces while the pawn is not yet placed.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pawn {
    /// Drawn x.
    pub x: f64,
    /// Drawn y.
    pub y: f64,
    /// Synced x.
    pub tx: f64,
    /// Synced y.
    pub ty: f64,
    placed: bool,
}

impl Pawn {
    /// A pawn at its target (`x = tx` at add).
    pub fn at(tx: f64, ty: f64) -> Self {
        Self {
            x: tx,
            y: ty,
            tx,
            ty,
            placed: false,
        }
    }

    /// A patch moved the target. Before the first [`Pawn::step`] the drawn position follows it.
    pub fn retarget(&mut self, tx: f64, ty: f64) {
        self.tx = tx;
        self.ty = ty;
        if !self.placed {
            self.x = tx;
            self.y = ty;
        }
    }

    /// One frame with factor `k`.
    pub fn step(&mut self, k: f64) {
        self.placed = true;
        self.x = ease(self.x, self.tx, k);
        self.y = ease(self.y, self.ty, k);
    }

    /// `|x - tx| > 0.4 || |y - ty| > 0.4`: keeps the loop busy.
    pub fn moving(&self) -> bool {
        (self.x - self.tx).abs() > BUSY_DISTANCE_PX || (self.y - self.ty).abs() > BUSY_DISTANCE_PX
    }
}

/// Where a kart is now (`carriedPoint`): its last synced position carried along its synced velocity.
/// `age_ms` is clamped into `[0, 50]` here: a negative age is two clocks disagreeing.
pub fn carried_point(tx: f64, ty: f64, vx: f64, vy: f64, age_ms: f64) -> (f64, f64) {
    let age = js::min(KART_CARRY_MS, js::max(0.0, age_ms)) / 1000.0;
    (tx + vx * age, ty + vy * age)
}

/// The latest synced statement about a kart. `snap_at_ms` is stamped on EVERY kart patch, even when
/// the values repeat, on the same clock as the frame `now`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct KartSnap {
    /// Synced x.
    pub tx: f64,
    /// Synced y.
    pub ty: f64,
    /// Synced velocity x, px/s.
    pub vx: f64,
    /// Synced velocity y, px/s.
    pub vy: f64,
    /// Synced heading, radians (the wire's hundredths already divided).
    pub heading: f64,
    /// When this snapshot arrived, ms on the frame clock.
    pub snap_at_ms: f64,
}

/// Kart interpolation state: the drawn position and heading.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Kart {
    /// Drawn x.
    pub x: f64,
    /// Drawn y.
    pub y: f64,
    /// Drawn heading (`drawHeading`).
    pub heading: f64,
    placed: bool,
}

impl Kart {
    /// A kart not yet drawn: the first [`Kart::step`] seeds it from the snapshot it is given
    /// (`kt.x ?? kt.tx`, `drawHeading ?? heading`).
    pub fn new() -> Self {
        Self::default()
    }

    /// A kart first seen: drawn where it is stated.
    pub fn at(snap: &KartSnap) -> Self {
        Self {
            x: snap.tx,
            y: snap.ty,
            heading: snap.heading,
            placed: true,
        }
    }

    /// One frame (`interpolateKarts`): carry the snapshot along its velocity by its age at `now_ms`,
    /// ease the drawing towards that with factor [`kart_k`]`(dt_ms)`, ease the heading the short way.
    pub fn step(&mut self, snap: &KartSnap, now_ms: f64, dt_ms: f64) {
        if !self.placed {
            *self = Self::at(snap);
        }
        let k = kart_k(dt_ms);
        let (wx, wy) = carried_point(snap.tx, snap.ty, snap.vx, snap.vy, now_ms - snap.snap_at_ms);
        self.x += (wx - self.x) * k;
        self.y += (wy - self.y) * k;
        let from = self.heading;
        let mut d = snap.heading - from;
        while d > std::f64::consts::PI {
            d -= std::f64::consts::PI * 2.0;
        }
        while d < -std::f64::consts::PI {
            d += std::f64::consts::PI * 2.0;
        }
        self.heading = from + d * k;
    }

    /// A kart displaced by more than 0.4 px, or still turning (`|drawHeading - heading| > 0.02`),
    /// keeps the loop busy. A kart not yet drawn is not.
    pub fn moving(&self, snap: &KartSnap) -> bool {
        self.placed
            && ((self.x - snap.tx).abs() > BUSY_DISTANCE_PX
                || (self.y - snap.ty).abs() > BUSY_DISTANCE_PX
                || (self.heading - snap.heading).abs() > BUSY_HEADING_RAD)
    }
}

/// Screen pixel a world coordinate lands on: `Math.round` of `(world - scroll) * zoom`.
pub fn quantise(world: f64, scroll: f64, zoom: f64) -> i64 {
    js::math_round((world - scroll) * zoom) as i64
}

/// Whether moving from `from` to `to` (world px on one axis, camera `scroll` on that axis) can change what is on screen, at this
/// zoom. At zoom exactly 1 unflipped, unscaled quads snap to whole screen pixels, so only a change of
/// the rounded pixel is visible: that half is exact. At any other zoom sprites sit at fractional
/// positions sampled NEAREST, where ANY non-zero shift can carry a texel edge across a pixel centre,
/// so there is no safe threshold: `1/16` screen px is a HEURISTIC (a move that small crosses a
/// centre for roughly one pixel row in sixteen, and that row is one texel of a sub-pixel-sized
/// error), chosen so a walk's tail does not hold the loop at display rate for another second. It
/// is not a guarantee and it has not been measured against pa-render's output: that check (draw the
/// frozen position and the target position through the real batcher at fractional zooms and count
/// differing pixels) needs pa-drawlist and is recorded in OPEN.md as DEV-MOTION-5.
pub fn visible_change(from: f64, to: f64, scroll: f64, zoom: f64) -> bool {
    if zoom == 1.0 {
        quantise(from, scroll, 1.0) != quantise(to, scroll, 1.0)
    } else {
        (to - from).abs() * zoom >= 1.0 / 16.0
    }
}

/// The scheduler's `interpolating` question for one pawn: does it still visibly converge on its
/// target? An exponential ease is monotone, so once the drawn position and the target are in the
/// same quantisation cell they stay there.
pub fn visibly_converging(p: &Pawn, scroll: (f64, f64), zoom: f64) -> bool {
    visible_change(p.x, p.tx, scroll.0, zoom) || visible_change(p.y, p.ty, scroll.1, zoom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k_at_known_deltas() {
        assert_eq!(ease_k(0.0), 0.0);
        let k = ease_k(1000.0 / 60.0);
        assert!((k - (1.0 - (-0.3f64).exp())).abs() < 1e-15);
        // clamped at 100 ms
        assert_eq!(ease_k(100.0), ease_k(5000.0));
        assert_eq!(kart_k(100.0), kart_k(100_000.0));
    }

    #[test]
    fn closed_form_matches_stepping() {
        let mut x = 3.0;
        for _ in 0..25 {
            x = ease(x, 10.0, ease_k(16.5));
        }
        let c = ease_steps(3.0, 10.0, 16.5, EASE_RATE_PER_SEC, 25);
        assert!((x - c).abs() < 1e-12, "{x} {c}");
    }

    #[test]
    fn a_settled_pawn_stops_asking_for_frames() {
        let mut p = Pawn::at(100.0, 100.0);
        p.step(0.0);
        p.retarget(130.0, 100.0);
        assert!(p.moving() && visibly_converging(&p, (0.0, 0.0), 1.5));
        let k = ease_k(1000.0 / 60.0);
        for _ in 0..200 {
            p.step(k);
        }
        assert!(
            !p.moving()
                && !visibly_converging(&p, (0.0, 0.0), 1.5)
                && !visibly_converging(&p, (0.0, 0.0), 1.0)
        );
    }

    #[test]
    fn heading_goes_the_short_way() {
        let snap = KartSnap {
            heading: -3.0,
            ..KartSnap::default()
        };
        let mut k = Kart::at(&KartSnap {
            heading: 3.0,
            ..KartSnap::default()
        });
        k.step(&snap, 0.0, 16.0);
        assert!(k.heading > 3.0, "crosses +pi, got {}", k.heading);
    }

    #[test]
    fn carry_is_capped_to_one_patch() {
        assert_eq!(carried_point(0.0, 0.0, 100.0, 0.0, 500.0), (5.0, 0.0));
        assert_eq!(carried_point(0.0, 0.0, 100.0, 0.0, -50.0), (0.0, 0.0));
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;

    #[test]
    fn an_unplaced_pawn_is_drawn_at_the_latest_target() {
        // created, then re-targeted before any frame synced it: `x ?? tx` reads the new target
        let mut p = Pawn::at(10.0, 10.0);
        p.retarget(50.0, 60.0);
        assert_eq!((p.x, p.y), (50.0, 60.0));
        p.step(0.5);
        p.retarget(90.0, 60.0);
        assert_eq!(p.x, 50.0, "after the first frame the drawn position eases");
        assert!(p.moving());
    }

    #[test]
    fn an_unplaced_kart_seeds_from_the_snapshot_of_its_first_step() {
        let snap = KartSnap {
            tx: 40.0,
            ty: 8.0,
            heading: 1.0,
            ..KartSnap::default()
        };
        let mut k = Kart::new();
        assert!(!k.moving(&snap));
        k.step(&snap, 0.0, 16.0);
        assert_eq!((k.x, k.y, k.heading), (40.0, 8.0, 1.0));
    }
}
