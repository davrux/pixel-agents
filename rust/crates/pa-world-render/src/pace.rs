//! How often the client draws — as often as what is on screen changes, and no more (RENDER-46).
//!
//! The Phaser client redraws at display rate whenever anything animates (a seated typing agent
//! keeps the loop awake); the native budget asks for a redraw only when a frame boundary changes
//! the picture (render.md §7). So three tiers:
//!
//! - **motion** — something moves every frame: a character's or kart's interpolated position
//!   changed ON SCREEN, a warp effect runs, a kart's heading is still easing, or the viewer just
//!   pressed a key or a button or turned the wheel: [`MOTION_HZ`], 60 frames a second.
//! - **slow** — the only thing moving on screen is a pet, or the pointer just moved with no button
//!   held (what changes then is a hover highlight): 30 fps (a pet walks 2.5 tiles a second; the
//!   Phaser client's `slow` tier, 93265ea0).
//! - **boundary** — something animates in steps (a walk/typing/coffee cadence, furniture, a TV
//!   GIF, a scuffle cloud, the sip loop, fading skid marks): wake at the soonest boundary any
//!   drawing system asked for ([`PaceRequest`]), at most 100 ms away.
//! - **idle** — wake ten times a second, which keeps the socket serviced and notices a pawn
//!   starting to move within 100 ms; every replicated update also lands within that.
//!
//! Every timed wake of the three lower tiers lands on ONE wall-clock grid of 30 Hz (plus
//! [`LATE_MS`]): a boundary is moved up to the next grid point, the pet tier waits for the next
//! one, idle for the third. Independent phases (eight typing agents, furniture, the pet tier) used
//! to wake at eight different instants and each cost a frame; on the grid they coincide, so the
//! world draws at most 30 times a second while nothing but steps and pets moves. What changes is
//! only the PHASE: a step is shown at most one grid period plus [`LATE_MS`] after its boundary.
//! How often anything that moves is drawn does not change (pets 30/s, characters 60/s while the
//! window is focused).
//!
//! The motion tier is a timed wake too, on a grid of twice the rate whose every other point is a
//! point of the 30 Hz grid, so the two never beat. It used to be `UpdateMode::Continuous`, which
//! draws as fast as the present path lets it: under XWayland that is not the monitor's rate but
//! 70-190 frames a second on a 60 Hz output (393 uncapped), at 4.4-4.9 ms of CPU each.
//!
//! Motion nobody can see costs no frames: a pawn counts only while it is inside the viewport (plus
//! a margin, so one walking in is picked up before it shows), as in the Phaser client.
//!
//! In a timed tier winit would run an update for EVERY window event, and a mouse reports 125-1000
//! positions a second. So the vendored runner (`rust/vendor/bevy_winit/src/state.rs`,
//! `input_waits`) lets input wake the loop only when no timed wake is armed soon enough to draw it:
//! a pointer that only moves waits for a wake at most 40 ms away (one 30 Hz grid period and
//! [`LATE_MS`]), keys, buttons, the wheel and a drag for one at most 21 ms away (one frame at
//! [`MOTION_HZ`] and [`LATE_MS`]). Nothing is dropped, the events are applied on the wake that
//! draws them; and since a key or button selects the motion tier, a drag is drawn on every frame
//! of the 60 Hz grid and no input kind draws faster. A repaint egui asks for (it does after every
//! pointer movement it sees) waits like a pointer, or at most until 33 ms after the last frame
//! (`app_wakes_now`). A sheet or picture that finishes loading is picked up on the next idle wake.

use std::collections::HashMap;
use std::time::Duration;

use bevy::platform::time::Instant;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::winit::{UpdateMode, WinitSettings};
use pa_proto::{PawnPos, Pet};

use crate::camera::WorldCamera;

use crate::draw::PaceRequest;

/// Input this recent keeps the motion tier (a click becomes a walk a moment later); a pointer
/// that moved this recently keeps the slow tier (a hover highlight follows it).
const INPUT_HOT: f64 = 0.75;
/// The one wall-clock grid every timed wake lands on: the `slow` tier's period (only pets move).
const GRID_MS: f64 = 1000.0 / 30.0;
/// The most frames a second anything that moves is drawn at, whatever the monitor's refresh rate.
/// A frame above the refresh rate is never seen, the present path under XWayland does not hold the
/// window to it, and at 144 a second the client cannot stay under 2 % of the machine (a frame costs
/// 4.4-4.9 ms of CPU). Exactly twice the 30 Hz grid, so every other motion wake IS a grid wake.
pub const MOTION_HZ: f64 = 60.0;
/// The motion tier's period: half a grid period.
const MOTION_MS: f64 = 1000.0 / MOTION_HZ;
/// Idle wakes every third grid point, about ten times a second.
const IDLE_GRIDS: f64 = 3.0;
/// A wake lands this long AFTER its grid point: an earlier one would draw the old frame and
/// immediately ask for another wait of about a millisecond, i.e. an extra frame.
const LATE_MS: f64 = 4.0;
/// How far outside the viewport a mover still counts, in screen pixels (a 64 px figure at zoom).
const VIEW_MARGIN_PX: f32 = 96.0;

pub struct PacePlugin;

/// What the pacer chose for the next frame — read by the F8 performance overlay.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct PaceInfo {
    pub motion: Motion,
    /// The wait armed for the next frame, in ms.
    pub wait_ms: f32,
    /// Idle motion-wise, but a boundary (an animation step) set the wake rather than the idle tier.
    pub ambient: bool,
}

impl PaceInfo {
    /// The tier's name, as the Phaser overlay names its states.
    pub fn label(&self) -> &'static str {
        match self.motion {
            Motion::Full => "motion",
            Motion::Pets => "slow",
            Motion::None if self.ambient => "ambient",
            Motion::None => "idle",
        }
    }
}

impl Plugin for PacePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(WinitSettings::game())
            .init_resource::<PaceInfo>()
            .init_resource::<GridClock>()
            .add_systems(First, reset)
            .add_systems(Last, pace);
    }
}

/// The wake bevy_winit last armed: its `scheduled_tick_start`, counted from the grid's anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scheduled {
    target_ms: f64,
    wait_us: u64,
}

/// The wall clock the grid hangs on. `frame_start` is stamped in `First`, a hair after winit took
/// its own `begin_frame_time`; `scheduled` is what the last frame armed.
#[derive(Resource, Default)]
struct GridClock {
    anchor: Option<Instant>,
    frame_start: Option<Instant>,
    scheduled: Option<Scheduled>,
}

fn reset(mut req: ResMut<PaceRequest>, mut clock: ResMut<GridClock>) {
    *req = PaceRequest::default();
    let now = Instant::now();
    clock.anchor.get_or_insert(now);
    clock.frame_start = Some(now);
}

/// What moved on screen this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    None,
    /// Only pets, or a pointer that moved with no button held.
    Pets,
    /// A character, a kart, an effect, or a fresh key, button or wheel step.
    Full,
}

/// The grid point plus [`LATE_MS`] the next wake should land on, in ms from the grid's anchor.
///
/// `next_ms` is the soonest boundary any drawing system asked for, counted from `now_ms`. A
/// boundary is moved up to the next grid point at or after it; `pets` keeps the wake no further
/// than the next grid point (the slow tier); with neither a pet nor a boundary the wake is the
/// third grid point (idle), and a boundary can only bring it closer. Never fewer than one grid
/// point ahead of now, so a late frame cannot ask for a wake in the past.
pub fn grid_target(now_ms: f64, next_ms: Option<f64>, pets: bool) -> f64 {
    let first = (now_ms / GRID_MS).floor() + 1.0;
    let mut k = if pets { first } else { first + IDLE_GRIDS - 1.0 };
    if let Some(n) = next_ms {
        k = k.min(((now_ms + n) / GRID_MS - 1e-9).ceil().max(first));
    }
    k * GRID_MS + LATE_MS
}

/// The motion tier's wake: the next point of the [`MOTION_HZ`] grid plus [`LATE_MS`], never fewer
/// than one point ahead of now. A frame that ran late skips the points it missed instead of
/// catching up on them, so lateness never turns into a burst.
pub fn motion_target(now_ms: f64) -> f64 {
    ((now_ms / MOTION_MS).floor() + 1.0) * MOTION_MS + LATE_MS
}

/// The wait to hand winit so that its wake lands on `target_ms`, and what winit will have armed.
///
/// bevy_winit measures a reactive wait from `scheduled_tick_start` (the PREVIOUS target) when the
/// update mode is unchanged since the last frame, and from the frame's own begin time when it
/// changed (it resets the schedule then). Mode equality is the wait being equal, so the wait
/// measured from the previous target is used exactly when it equals the previous wait; measuring
/// from `frame_ms` there would make every wake land early by the lateness of the one before, and
/// a wake before its grid point draws the old step and asks for another wait: an extra frame.
fn reactive_wait(frame_ms: f64, target_ms: f64, prev: Option<Scheduled>) -> Scheduled {
    let us = |ms: f64| (ms.max(1.0) * 1000.0).round() as u64;
    if let Some(p) = prev {
        let from_prev = us(target_ms - p.target_ms);
        // A frame woken before its target by an event leaves the armed wake where it was.
        let timer_woke = frame_ms >= p.target_ms - 1.0;
        if from_prev == p.wait_us && timer_woke {
            return Scheduled { target_ms: p.target_ms + from_prev as f64 / 1000.0, wait_us: from_prev };
        }
    }
    let mut wait_us = us(target_ms - frame_ms);
    // A wait equal to the last one is the same update mode, and winit would measure it from the
    // previous target instead of from this frame: one microsecond more keeps the wake where it was
    // aimed.
    if prev.is_some_and(|p| p.wait_us == wait_us) {
        wait_us += 1;
    }
    Scheduled { target_ms: frame_ms + wait_us as f64 / 1000.0, wait_us }
}

/// The update mode for this frame's requests, and the wake it arms.
fn mode_for(
    motion: Motion,
    next_ms: Option<f64>,
    frame_ms: f64,
    now_ms: f64,
    prev: Option<Scheduled>,
) -> (UpdateMode, Scheduled) {
    let target = match motion {
        Motion::Full => motion_target(now_ms),
        Motion::Pets => grid_target(now_ms, next_ms, true),
        Motion::None => grid_target(now_ms, next_ms, false),
    };
    let s = reactive_wait(frame_ms, target, prev);
    (UpdateMode::reactive_low_power(Duration::from_micros(s.wait_us)), s)
}

#[allow(clippy::too_many_arguments)]
fn pace(
    time: Res<Time<Real>>,
    mut last_input: Local<f64>,
    mut last_pointer: Local<(f64, Option<Vec2>)>,
    windows: Query<&Window>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut wheel: MessageReader<MouseWheel>,
    pawns: Query<(Entity, &PawnPos, Has<Pet>)>,
    cam: Res<WorldCamera>,
    mut last_pos: Local<HashMap<Entity, Vec2>>,
    req: Res<PaceRequest>,
    mut settings: ResMut<WinitSettings>,
    mut info: ResMut<PaceInfo>,
    mut clock: ResMut<GridClock>,
) {
    let now_i = Instant::now();
    let (Some(anchor), Some(frame_start)) = (clock.anchor, clock.frame_start) else {
        return;
    };
    let ms_since_anchor = |i: Instant| i.duration_since(anchor).as_secs_f64() * 1000.0;
    let (frame_ms, now_ms) = (ms_since_anchor(frame_start), ms_since_anchor(now_i));
    let now = time.elapsed_secs_f64();
    // A key tapped between two frames arrives pressed and released in one update: held or just
    // released both count.
    if buttons.get_pressed().next().is_some()
        || buttons.get_just_released().next().is_some()
        || keys.get_pressed().next().is_some()
        || keys.get_just_released().next().is_some()
        || wheel.read().next().is_some()
    {
        *last_input = now;
    }
    // A pointer that moved changes the picture through a hover target only: the slow tier.
    let cursor = windows.iter().find_map(Window::cursor_position);
    if cursor != last_pointer.1 {
        *last_pointer = (now, cursor);
    }
    // By VALUE, not by change detection: interpolation writes the component every frame whether
    // or not it moved.
    let on_screen = |p: Vec2| {
        let s = cam.world_to_screen(p);
        s.x > -VIEW_MARGIN_PX
            && s.y > -VIEW_MARGIN_PX
            && s.x < cam.view.x + VIEW_MARGIN_PX
            && s.y < cam.view.y + VIEW_MARGIN_PX
    };
    let (mut full, mut pets) = (false, false);
    for (e, pos, is_pet) in &pawns {
        let Some(prev) = last_pos.insert(e, pos.0) else {
            continue;
        };
        // Seen if either end of this frame's step is in view: one walking in counts at once.
        if prev.distance_squared(pos.0) > 1e-6 && (on_screen(pos.0) || on_screen(prev)) {
            if is_pet {
                pets = true;
            } else {
                full = true;
            }
        }
    }
    last_pos.retain(|e, _| pawns.contains(*e));
    let motion = if full || req.motion || now - *last_input < INPUT_HOT {
        Motion::Full
    } else if pets || now - last_pointer.0 < INPUT_HOT {
        Motion::Pets
    } else {
        Motion::None
    };
    let (mode, scheduled) = mode_for(motion, req.next_ms, frame_ms, now_ms, clock.scheduled);
    // Out of focus nobody is clicking; motion still draws, but at most at 30 fps, on the grid.
    let unfocused = if motion == Motion::Full {
        mode_for(Motion::Pets, None, frame_ms, now_ms, clock.scheduled)
    } else {
        (mode, scheduled)
    };
    // What winit will arm is the mode of the focus it reads after this update (`config.update_mode`
    // in the runner), and the next wait is measured from it.
    let focused = windows.iter().any(|w| w.focused);
    let armed = if focused { scheduled } else { unfocused.1 };
    let wait_ms = armed.wait_us as f32 / 1000.0;
    // Read before writing: a `ResMut` deref alone marks the resource changed.
    let ambient = req.next_ms.is_some();
    if info.motion != motion || info.ambient != ambient || (info.wait_ms - wait_ms).abs() > 0.01 {
        *info = PaceInfo { motion, wait_ms, ambient };
    }
    if settings.focused_mode != mode {
        settings.focused_mode = mode;
    }
    if settings.unfocused_mode != unfocused.0 {
        settings.unfocused_mode = unfocused.0;
    }
    clock.scheduled = Some(armed);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wake instant a wait lands on, counted from the anchor.
    fn wake(frame: f64, target: f64) -> f64 {
        let s = reactive_wait(frame, target, None);
        frame + s.wait_us as f64 / 1000.0
    }

    fn target(now: f64, next: Option<f64>, pets: bool) -> f64 {
        grid_target(now, next, pets)
    }

    /// Drives one tier the way winit does: the wake lands where the armed wait says, measured from
    /// the previous target when the wait repeats (the mode is unchanged) and from the frame's begin
    /// otherwise; each frame costs `work(step)` ms between `First` and `Last`. Returns the wakes.
    fn run(motion: Motion, steps: usize, work: impl Fn(usize) -> f64) -> Vec<f64> {
        let (mut prev, mut frame, mut wakes) = (None::<Scheduled>, 0.3, Vec::new());
        for step in 0..steps {
            let (mode, s) = mode_for(motion, None, frame, frame + work(step), prev);
            let UpdateMode::Reactive { wait, .. } = mode else { panic!("{mode:?} is not timed") };
            assert_eq!(wait.as_micros() as u64, s.wait_us);
            let base = match prev {
                Some(p) if p.wait_us == s.wait_us => p.target_ms,
                _ => frame,
            };
            let wake = base + s.wait_us as f64 / 1000.0;
            assert!((wake - s.target_ms).abs() < 1e-6, "pace's model of the wake drifted at step {step}");
            wakes.push(wake);
            prev = Some(s);
            // A wake is never early; winit runs the frame when the timer fires.
            frame = wake.max(frame + work(step));
        }
        wakes
    }

    #[test]
    fn motion_is_sixty_a_second_on_the_grid() {
        assert!((MOTION_MS * 2.0 - GRID_MS).abs() < 1e-9);
        let wakes = run(Motion::Full, 600, |_| 2.5);
        for (i, w) in wakes.iter().enumerate().skip(1) {
            let k = (w - LATE_MS) / MOTION_MS;
            assert!((k - k.round()).abs() < 1e-3, "off the motion grid at {i}: {w}");
            assert!((w - wakes[i - 1] - MOTION_MS).abs() < 0.01, "gap {} at {i}", w - wakes[i - 1]);
        }
        // Every other motion point is a point of the 30 Hz grid: the pet tier's wakes coincide.
        let pet = target(wakes[10] - LATE_MS - 0.1, None, true);
        assert!(wakes.iter().any(|w| (w - pet).abs() < 1e-3));
    }

    #[test]
    fn a_late_motion_frame_skips_points_instead_of_bursting() {
        // Every 50th frame takes 40 ms: the wakes after it keep at least ~12 ms apart (one motion
        // period less the 4 ms lateness margin), never a wait of about 0, and stay on the grid.
        let wakes = run(Motion::Full, 400, |i| if i % 50 == 7 { 40.0 } else { 3.0 });
        let mut gaps: Vec<f64> = wakes.windows(2).map(|w| w[1] - w[0]).collect();
        gaps.sort_by(f64::total_cmp);
        assert!(gaps[0] > MOTION_MS - LATE_MS - 1.0, "a burst: {}", gaps[0]);
        for w in &wakes[1..] {
            let k = (w - LATE_MS) / MOTION_MS;
            assert!((k - k.round()).abs() < 1e-3);
        }
        // 400 frames of which 8 ran long: no more frames than the grid has points.
        let span = wakes.last().unwrap() - wakes[0];
        assert!(wakes.len() as f64 <= span / MOTION_MS + 1.5);
    }

    #[test]
    fn a_repeated_wait_is_measured_from_the_frame_when_it_should_be() {
        // An event woke this frame early: the wait from the frame happens to equal the armed one.
        let prev = Scheduled { target_ms: 104.0, wait_us: 16_667 };
        let s = reactive_wait(90.0, 90.0 + 16.667, Some(prev));
        assert_ne!(s.wait_us, prev.wait_us, "winit would measure it from the previous target");
        assert!((s.target_ms - (90.0 + 16.668)).abs() < 1e-6);
    }

    #[test]
    fn boundary_on_a_grid_point_waits_for_it_plus_late() {
        // A boundary exactly on grid point 2 (66.67 ms).
        let t = target(12.0, Some(2.0 * GRID_MS - 12.0), false);
        assert!((t - (2.0 * GRID_MS + LATE_MS)).abs() < 1e-6);
        // A hair after the point goes to the next one.
        let t = target(12.0, Some(2.0 * GRID_MS - 12.0 + 0.5), false);
        assert!((t - (3.0 * GRID_MS + LATE_MS)).abs() < 1e-6);
    }

    #[test]
    fn pets_never_wait_more_than_a_grid_period_and_late() {
        for i in 0..400 {
            let now = i as f64 * 0.37;
            let t = target(now, None, true);
            assert!(t - now <= GRID_MS + LATE_MS + 1e-9, "{} at {now}", t - now);
            assert!(t > now, "wake in the past at {now}");
            let k = (t - LATE_MS) / GRID_MS;
            assert!((k - k.round()).abs() < 1e-9, "off grid at {now}");
            assert!((wake(now - 3.0, t) - t).abs() < 1e-3);
        }
    }

    #[test]
    fn independent_phases_share_one_wake_per_grid_point() {
        // Three typing agents with 300 ms steps and different phases: whichever asks soonest,
        // the wake is a grid point, so at most one wake per grid point however many phases.
        let mut wakes = std::collections::BTreeSet::new();
        for phase in [0.0, 37.0, 113.0] {
            for i in 0..50 {
                let now = i as f64 * 11.0;
                let next = 300.0 - (now + phase).rem_euclid(300.0);
                let k = (target(now, Some(next), false) - LATE_MS) / GRID_MS;
                assert!((k - k.round()).abs() < 1e-9);
                wakes.insert(k.round() as i64);
            }
        }
        assert!(wakes.len() <= 20);
    }

    #[test]
    fn idle_is_three_grid_points() {
        // Just after grid point 0 (inside its LATE window).
        assert!((target(1.0, None, false) - (3.0 * GRID_MS + LATE_MS)).abs() < 1e-6);
        // A boundary sooner than that wins.
        assert!((target(1.0, Some(40.0), false) - (2.0 * GRID_MS + LATE_MS)).abs() < 1e-6);
        // A boundary beyond idle does not delay it.
        assert!((target(1.0, Some(500.0), false) - (3.0 * GRID_MS + LATE_MS)).abs() < 1e-6);
    }

    #[test]
    fn a_near_boundary_is_not_earlier_than_the_next_grid_point() {
        // 1 ms after a wake at grid point + LATE: next point, not a 1 ms spin.
        let now = GRID_MS + LATE_MS + 3.0;
        let t = target(now, Some(1.0), false);
        assert!((t - (2.0 * GRID_MS + LATE_MS)).abs() < 1e-6);
    }

    #[test]
    fn a_late_wake_does_not_pull_the_next_one_early() {
        // Pet tier, steady state: armed at grid point 1 + LATE, the timer fires 6 ms late.
        let mut prev = None;
        let mut frame = GRID_MS + LATE_MS;
        for step in 0..40 {
            let now = frame + 1.0;
            let t = target(now, None, true);
            let s = reactive_wait(frame, t, prev);
            // winit measures from the previous target once the wait repeats, else from the frame.
            let base = match prev {
                Some(p) if s.wait_us == p.wait_us => p.target_ms,
                _ => frame,
            };
            let wake = base + s.wait_us as f64 / 1000.0;
            let k = (wake - LATE_MS) / GRID_MS;
            if step > 0 {
                assert!((k - k.round()).abs() < 1e-3, "off grid at step {step}: {wake}");
            }
            prev = Some(s);
            // The wake arrives 6 ms late once, then on time.
            frame = wake + if step == 5 { 6.0 } else { 0.0 };
        }
    }
}
