//! The two client clocks of RENDER-51 and the virtual 60 Hz game clock of D7.
//!
//! * the frame TIME (wall, monotonic ms) drives every phase and is the application's business;
//! * Phaser's SMOOTHED DELTA drives every accumulator. [`DeltaSmoother`] is a verbatim port of
//!   `TimeStep.smoothDelta` (Phaser 4.2.1 `core/TimeStep.js:570-620`), [`TimeStep`] adds the
//!   timestamp bookkeeping of `step`/`resetDelta`/`focus`/`blur`;
//! * [`GameClock`] is the virtual 60 Hz clock: while the TypeScript would be running it advances in
//!   whole 1000/60 ms steps through the smoother whether or not we drew in between; while the
//!   TypeScript would sleep it is frozen. Accumulators are therefore tick-exact against the
//!   TypeScript at a 60 Hz display whatever the real draw times were.
//!
//! A game step is one Phaser frame. The caller runs its per-frame update once per step (cheap: a
//! typing agent wakes every 300 ms and runs 18 steps), which keeps float accumulation identical to
//! the TypeScript and makes frame boundaries land on the same step (a 300 ms cadence is 18 steps
//! of 16.666... ms, and whether the 18th or the 19th crosses it is a float question).

/// Phaser's target frame time at 60 fps (`_target = 1000 / targetFps`).
pub const TARGET_MS: f64 = 1000.0 / 60.0;
/// Phaser's minimum fps threshold in ms (`_min = 1000 / minFps`, `minFps = 5`): a larger raw delta is an outlier.
pub const MIN_FPS_MS: f64 = 1000.0 / 5.0;
/// `deltaHistory`: how many frames the smoothed delta averages.
pub const DELTA_HISTORY: usize = 10;
/// `panicMax`: how many frames the cool-down caps raw deltas after a reset.
pub const PANIC_MAX: i32 = 120;
/// One virtual game step, ms.
pub const STEP_MS: f64 = TARGET_MS;

/// Phaser's delta smoother (render.md 3.18): a 10-frame mean with outlier replacement.
#[derive(Debug, Clone)]
pub struct DeltaSmoother {
    history: [f64; DELTA_HISTORY],
    index: usize,
    cool_down: i32,
    in_focus: bool,
}

impl Default for DeltaSmoother {
    fn default() -> Self {
        Self::new()
    }
}

impl DeltaSmoother {
    /// `TimeStep.start`: the history is filled with the target and then `resetDelta` runs
    /// (cool-down 120).
    pub fn new() -> Self {
        let mut s = Self {
            history: [TARGET_MS; DELTA_HISTORY],
            index: 0,
            cool_down: 0,
            in_focus: true,
        };
        s.reset_delta();
        s
    }

    /// `resetDelta` (game focus, resume, start): every history slot is capped at 1000/60, the index
    /// returns to 0 and the cool-down is 120 frames.
    pub fn reset_delta(&mut self) {
        for h in &mut self.history {
            *h = h.min(TARGET_MS);
        }
        self.index = 0;
        self.cool_down = PANIC_MAX;
    }

    /// The window lost focus: raw deltas are capped at 1000/60 until focus returns.
    pub fn blur(&mut self) {
        self.in_focus = false;
    }

    /// The window regained focus: `inFocus = true` and `resetDelta`.
    pub fn focus(&mut self) {
        self.in_focus = true;
        self.reset_delta();
    }

    /// Whether the window is in focus as far as the smoother knows.
    pub fn in_focus(&self) -> bool {
        self.in_focus
    }

    /// Feeds a raw delta (ms, already `max(0, time - lastTime)`), returns the smoothed delta.
    pub fn step(&mut self, raw_ms: f64) -> f64 {
        let mut delta = raw_ms;
        if self.cool_down > 0 || !self.in_focus {
            self.cool_down = self.cool_down.saturating_sub(1);
            delta = delta.min(TARGET_MS);
        }
        if delta > MIN_FPS_MS {
            // Probably a bad start time or a context loss: use the last sane delta.
            delta = self.history[self.index].min(MIN_FPS_MS);
        }
        self.history[self.index] = delta;
        self.index += 1;
        if self.index >= DELTA_HISTORY {
            self.index = 0;
        }
        let mut avg = 0.0;
        for h in &self.history {
            avg += h;
        }
        avg / DELTA_HISTORY as f64
    }
}

/// `TimeStep`: timestamps in, smoothed deltas out. `time` is the raw monotonic frame time in ms.
#[derive(Debug, Clone)]
pub struct TimeStep {
    smoother: DeltaSmoother,
    last_time: f64,
}

impl TimeStep {
    /// A time step started at `now` (`TimeStep.start`).
    pub fn new(now: f64) -> Self {
        Self {
            smoother: DeltaSmoother::new(),
            last_time: now,
        }
    }

    /// `TimeStep.step(time)`: `raw = max(0, time - lastTime)`, then the smoother; returns the smoothed
    /// delta that is handed to `update(time, delta)`.
    pub fn step(&mut self, time: f64) -> f64 {
        let raw = (time - self.last_time).max(0.0);
        let delta = self.smoother.step(raw);
        self.last_time = time;
        delta
    }

    /// `TimeStep.focus`: in focus again, `resetDelta` (which also moves `lastTime` to now).
    pub fn focus(&mut self, now: f64) {
        self.smoother.focus();
        self.last_time = now;
    }

    /// `TimeStep.blur`.
    pub fn blur(&mut self) {
        self.smoother.blur();
    }

    /// `TimeStep.resume` (the document became visible again): `resetDelta` at `now`.
    pub fn resume(&mut self, now: f64) {
        self.smoother.reset_delta();
        self.last_time = now;
    }

    /// The smoother, for inspection.
    pub fn smoother(&self) -> &DeltaSmoother {
        &self.smoother
    }
}

/// One virtual game step as handed to the per-frame update.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualStep {
    /// Index of this step since the clock started (1-based).
    pub index: u64,
    /// The smoothed delta of this step in ms (use this for every accumulator).
    pub delta_ms: f64,
    /// Game time after this step in ms (the sum of every smoothed delta so far).
    pub game_ms: f64,
    /// The wall time at which this step was due, ms on the application's monotonic clock. Use it as
    /// `now` where the TypeScript used the frame time (kart carry age).
    pub wall_ms: f64,
}

/// A gap between two draws longer than this is treated as a stall, not as skipped frames.
pub const DEFAULT_MAX_GAP_MS: f64 = 1_000.0;

/// The virtual 60 Hz game clock (D7).
#[derive(Debug, Clone)]
pub struct GameClock {
    /// Game time ms (sum of the smoothed deltas of every step taken).
    pub now_ms: f64,
    /// Steps taken since creation.
    pub steps: u64,
    /// Smoothed delta of the last step, ms.
    pub delta_ms: f64,
    /// Longest gap bridged with catch-up steps; a longer one is a stall and counts as ONE frame.
    pub max_gap_ms: f64,
    smoother: DeltaSmoother,
    /// Wall time of step 0 of the current run (`None` while frozen).
    anchor: Option<f64>,
    /// Steps taken since `anchor`.
    done: u64,
    /// Steps due and not yet taken, set by `begin`.
    pending: u32,
}

impl Default for GameClock {
    fn default() -> Self {
        Self::new()
    }
}

impl GameClock {
    /// A clock at game time 0, frozen until the first awake advance.
    pub fn new() -> Self {
        Self {
            now_ms: 0.0,
            steps: 0,
            delta_ms: TARGET_MS,
            max_gap_ms: DEFAULT_MAX_GAP_MS,
            smoother: DeltaSmoother::new(),
            anchor: None,
            done: 0,
            pending: 0,
        }
    }

    /// Advances to wall time `wall_ms` and takes every step that is due; returns how many virtual
    /// frames elapsed. `busy` is "the TypeScript loop would be running": `false` freezes the clock
    /// (no steps, the next awake call re-anchors and takes one immediate step, as `loop.wake()` ticks
    /// at once). Read [`GameClock::delta_ms`] and [`GameClock::now_ms`] afterwards; when each step's
    /// delta matters use [`GameClock::begin`] and [`GameClock::step`] instead.
    pub fn advance(&mut self, wall_ms: f64, busy: bool) -> u32 {
        let n = self.begin(wall_ms, busy);
        for _ in 0..n {
            self.step();
        }
        n
    }

    /// How many steps are due at `wall_ms`, without taking them. Re-anchors on a wake or a stall.
    pub fn begin(&mut self, wall_ms: f64, awake: bool) -> u32 {
        if !awake {
            self.anchor = None;
            self.done = 0;
            self.pending = 0;
            return 0;
        }
        let Some(anchor) = self.anchor else {
            self.anchor = Some(wall_ms);
            self.done = 0;
            self.pending = 1;
            return 1;
        };
        let since_last_due = wall_ms - (anchor + self.done as f64 * STEP_MS);
        if since_last_due > self.max_gap_ms {
            // A stall (suspend, debugger): Phaser replaces an outlier delta by the last sane one, so it
            // is one frame and the accumulators do not jump.
            self.anchor = Some(wall_ms);
            self.done = 0;
            self.pending = 1;
            return 1;
        }
        // The epsilon keeps a wall time that is k steps after the anchor, to within float noise, at k.
        let due_total = ((wall_ms - anchor) / STEP_MS + 1e-9).floor().max(0.0) as u64 + 1;
        self.pending = due_total.saturating_sub(self.done).min(u32::MAX as u64) as u32;
        self.pending
    }

    /// Takes one due step (after [`GameClock::begin`]); `None` when none is due.
    pub fn step(&mut self) -> Option<VirtualStep> {
        if self.pending == 0 {
            return None;
        }
        let anchor = self.anchor?;
        let wall_ms = anchor + self.done as f64 * STEP_MS;
        self.pending -= 1;
        self.done += 1;
        self.steps += 1;
        self.delta_ms = self.smoother.step(STEP_MS);
        self.now_ms += self.delta_ms;
        Some(VirtualStep {
            index: self.steps,
            delta_ms: self.delta_ms,
            game_ms: self.now_ms,
            wall_ms,
        })
    }

    /// Freezes the clock (the TypeScript loop sleeps): the next awake call re-anchors.
    pub fn freeze(&mut self) {
        self.anchor = None;
        self.done = 0;
        self.pending = 0;
    }

    /// Whether the clock is running (anchored).
    pub fn running(&self) -> bool {
        self.anchor.is_some()
    }

    /// The wall time (ms) at which the `k`-th next step (`k >= 1`) is due, `None` while frozen.
    /// Call it after the due steps were taken: the next step is at `anchor + done * STEP`.
    pub fn due_wall_ms(&self, k: u32) -> Option<f64> {
        let anchor = self.anchor?;
        Some(anchor + (self.done + u64::from(k.max(1)) - 1) as f64 * STEP_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_60hz_gives_the_target() {
        let mut t = TimeStep::new(0.0);
        for i in 1..=300 {
            let d = t.step(f64::from(i) * TARGET_MS);
            assert!((d - TARGET_MS).abs() < 1e-9, "{i}: {d}");
        }
    }

    #[test]
    fn a_stall_does_not_jump_accumulators() {
        let mut t = TimeStep::new(0.0);
        for i in 1..=30 {
            t.step(f64::from(i) * TARGET_MS);
        }
        // a 3 s gap, as after a sleep: replaced by an old history value
        let d = t.step(30.0 * TARGET_MS + 3000.0);
        assert!(d < 20.0, "{d}");
    }

    #[test]
    fn virtual_clock_steps_once_per_due_frame() {
        let mut c = GameClock::new();
        assert_eq!(c.advance(1000.0, true), 1, "the wake tick");
        assert_eq!(c.advance(1000.0 + STEP_MS * 0.5, true), 0);
        assert_eq!(c.advance(1000.0 + STEP_MS, true), 1);
        // a 300 ms gap is 18 steps (the draw only happened at a boundary)
        assert_eq!(c.advance(1000.0 + STEP_MS + 300.0, true), 18);
        assert_eq!(c.steps, 20);
    }

    #[test]
    fn frozen_clock_does_not_advance_and_wakes_with_one_tick() {
        let mut c = GameClock::new();
        c.advance(0.0, true);
        let before = (c.now_ms, c.steps);
        assert_eq!(c.advance(5000.0, false), 0);
        assert_eq!((c.now_ms, c.steps), before);
        assert_eq!(c.advance(9000.0, true), 1);
        assert_eq!(c.advance(9000.0 + STEP_MS, true), 1);
    }

    #[test]
    fn a_stall_longer_than_the_gap_is_one_frame() {
        let mut c = GameClock::new();
        c.advance(0.0, true);
        assert_eq!(c.advance(60_000.0, true), 1);
    }

    #[test]
    fn exact_wall_multiples_never_lose_a_step_to_float_noise() {
        let mut c = GameClock::new();
        let t0 = 123.456;
        c.advance(t0, true);
        for k in 1..=2000u64 {
            let wall = t0 + k as f64 * STEP_MS;
            assert_eq!(c.advance(wall, true), 1, "k={k}");
        }
    }
}
