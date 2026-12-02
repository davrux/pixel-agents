//! Per-character animation clocks (SCENE-30, RENDER-29, RENDER-51 accumulators).
//!
//! The server syncs a pose and a direction; the frame phase is cosmetic and timed here
//! (invariant 2). A [`CharClock`] resets on a pose change and otherwise cycles at the pose's cadence
//! over the pose's playback length, exactly as `OfficeScene.update` does (`OfficeScene.ts:2675-2694`).
//! Pet frames are NOT clocked here: a pet's `frame` comes from the server.
//!
//! [`WarpClock`] is the matrix-effect timer (`OfficeScene.ts:1273-1279` and `:2671`), including the
//! re-seed rule that makes the arrival sweep of a warp play.

use pa_shared::cadence::{Animated, pose_frame_ms};
use pa_shared::enums::CharacterPose;

/// The world cadence for what is animated (the one table in pa-shared). 0 holds the pose still.
pub fn frame_ms(what: Animated) -> u32 {
    pose_frame_ms(what)
}

/// Frame counter of one pawn's current pose.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CharClock {
    /// Accumulated ms in the current frame (`animTimer`).
    pub timer_ms: f64,
    /// Current frame index (`frame`).
    pub frame: u32,
    /// The pose the clock is timing (`animPose`); `None` before the first frame.
    pub pose: Option<CharacterPose>,
}

impl CharClock {
    /// One frame of the clock for a pawn showing `pose` (`ch.pose ?? 'idle'`), advancing by the
    /// smoothed `delta_ms`. `length` is only called when a frame boundary is crossed
    /// (`posePlaybackLength(skinSpec, pose, sheetColumns)`). A pose change resets to frame 0 with no
    /// time added.
    pub fn tick(&mut self, pose: CharacterPose, delta_ms: f64, length: impl FnOnce() -> u32) {
        if self.pose != Some(pose) {
            self.pose = Some(pose);
            self.frame = 0;
            self.timer_ms = 0.0;
            return;
        }
        let dur = frame_ms(Animated::Character(pose));
        if dur == 0 {
            return;
        }
        self.timer_ms += delta_ms;
        if self.timer_ms >= f64::from(dur) {
            self.cross(f64::from(dur), length());
        }
    }

    /// Advances by `dt_ms` at `frame_ms` per frame over `length` frames (0 ms = held). The loop of the
    /// TypeScript: while the timer is past a boundary, subtract it and step the frame.
    pub fn advance(&mut self, dt_ms: f64, frame_ms: u32, length: u32) {
        if frame_ms == 0 {
            return;
        }
        self.timer_ms += dt_ms;
        if self.timer_ms >= f64::from(frame_ms) {
            self.cross(f64::from(frame_ms), length);
        }
    }

    fn cross(&mut self, dur: f64, length: u32) {
        let len = length.max(1);
        while self.timer_ms >= dur {
            self.timer_ms -= dur;
            self.frame = (self.frame + 1) % len;
        }
    }

    /// Ms of game time until the next frame boundary, `None` if the pose is held (0 ms).
    pub fn next_boundary_ms(&self, frame_ms: u32) -> Option<f64> {
        if frame_ms == 0 {
            return None;
        }
        Some((f64::from(frame_ms) - self.timer_ms).max(0.0))
    }

    /// How many virtual steps of `delta_ms` until the frame next changes: the smallest `k >= 1` for
    /// which `timer + k * delta` has crossed the boundary, found with the same float additions the
    /// per-step update performs (a 300 ms cadence is 18 steps of 16.67 ms and the 18th may land a
    /// ulp short, so the scheduler must not assume the ideal number). `None` if held, or if the
    /// frame count is 1 (the picture never changes) and `length` is given as 1.
    pub fn next_boundary_steps(&self, frame_ms: u32, delta_ms: f64, length: u32) -> Option<u32> {
        if frame_ms == 0 || length <= 1 || delta_ms.is_nan() || delta_ms <= 0.0 {
            return None;
        }
        let dur = f64::from(frame_ms);
        let mut t = self.timer_ms;
        // Bounded: a boundary is at most dur/delta steps away; the cap guards a hostile delta.
        for k in 1..=100_000u32 {
            t += delta_ms;
            if t >= dur {
                return Some(k);
            }
        }
        None
    }
}

/// The matrix effect a synced character carries (`matrixEffect`).
///
/// The TypeScript treats ANY non-empty string as an active effect: it keeps the scene busy, runs the
/// timer and re-seeds it when the string changes (`OfficeScene.ts:1273-1279`, `:2671`). The server
/// sends only `spawn` and `despawn` today; [`WarpPhase::Other`] carries any other non-empty value
/// opaquely (as a hash, so the type stays `Copy` and two different strings still differ) so the
/// clock and the busy answer behave as the original's do if a newer server adds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarpPhase {
    /// The arrival sweep.
    Spawn,
    /// The dissolve.
    Despawn,
    /// Any other non-empty synced string: an effect the renderer has no picture for, but which still
    /// holds the loop open and runs the timer.
    Other(u64),
}

impl WarpPhase {
    /// The synced string: the empty string is no effect, `spawn`/`despawn` are the two known phases,
    /// anything else is [`WarpPhase::Other`].
    pub fn from_synced(s: &str) -> Option<WarpPhase> {
        match s {
            "" => None,
            "spawn" => Some(WarpPhase::Spawn),
            "despawn" => Some(WarpPhase::Despawn),
            other => Some(WarpPhase::Other(fnv1a(other))),
        }
    }
}

/// FNV-1a, 64 bit: a stable identity for an opaque effect string.
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The matrix-effect timer of one character, in seconds (`matrixEffectTimer`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WarpClock {
    /// The running effect (`matrixEffect`).
    pub effect: Option<WarpPhase>,
    /// Seconds since the effect started, advanced by `delta/1000` per frame, unclamped.
    pub timer_s: f64,
}

impl WarpClock {
    /// A patch arrived (`applyChar`): if the effect is set and DIFFERS from the previous one, re-seed
    /// the timer from the synced value (a warp is a despawn followed by a spawn within one server tick
    /// and never passes through `null`, so "differs" is what makes the arrival sweep play); if the
    /// effect is null the timer is 0; the same effect continuing keeps the local timer.
    pub fn on_patch(&mut self, effect: Option<WarpPhase>, synced_timer_s: f64) {
        match effect {
            Some(e) if self.effect != Some(e) => {
                // `(cs.matrixEffectTimer as number) || 0`: NaN and 0 are both 0.
                self.timer_s = if synced_timer_s.is_nan() {
                    0.0
                } else {
                    synced_timer_s
                };
            }
            None => self.timer_s = 0.0,
            Some(_) => {}
        }
        self.effect = effect;
    }

    /// One frame: while an effect runs the timer advances by `delta_ms / 1000` (unclamped).
    pub fn tick(&mut self, delta_ms: f64) {
        if self.effect.is_some() {
            self.timer_s += delta_ms / 1000.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pose_change_resets_without_adding_time() {
        let mut c = CharClock::default();
        c.tick(CharacterPose::Typing, 16.0, || 2);
        assert_eq!((c.frame, c.timer_ms), (0, 0.0));
        c.tick(CharacterPose::Typing, 290.0, || 2);
        assert_eq!(c.frame, 0);
        c.tick(CharacterPose::Typing, 20.0, || 2);
        assert_eq!(c.frame, 1);
        assert!((c.timer_ms - 10.0).abs() < 1e-9);
        c.tick(CharacterPose::Walk, 500.0, || 3);
        assert_eq!((c.frame, c.timer_ms), (0, 0.0));
    }

    #[test]
    fn a_held_pose_never_advances() {
        let mut c = CharClock::default();
        c.tick(CharacterPose::Idle, 1.0, || 1);
        for _ in 0..100 {
            c.tick(CharacterPose::Idle, 16.7, || panic!("length is not needed"));
        }
        assert_eq!((c.frame, c.timer_ms), (0, 0.0));
        assert_eq!(c.next_boundary_ms(0), None);
    }

    #[test]
    fn a_big_delta_crosses_several_boundaries() {
        let mut c = CharClock::default();
        c.advance(0.0, 75, 3);
        c.advance(400.0, 75, 3);
        assert_eq!(c.frame, 5 % 3);
        assert!((c.timer_ms - 25.0).abs() < 1e-9);
    }

    #[test]
    fn any_non_empty_effect_string_is_an_effect() {
        assert_eq!(WarpPhase::from_synced(""), None);
        assert_eq!(WarpPhase::from_synced("spawn"), Some(WarpPhase::Spawn));
        assert_eq!(WarpPhase::from_synced("despawn"), Some(WarpPhase::Despawn));
        let a = WarpPhase::from_synced("teleport").unwrap();
        let b = WarpPhase::from_synced("teleport2").unwrap();
        assert!(matches!(a, WarpPhase::Other(_)));
        assert_eq!(a, WarpPhase::from_synced("teleport").unwrap());
        assert_ne!(a, b);
        // it runs the timer, and a change of string re-seeds it, as the TypeScript does
        let mut w = WarpClock::default();
        w.on_patch(Some(a), 0.0);
        w.tick(500.0);
        assert!((w.timer_s - 0.5).abs() < 1e-12);
        w.on_patch(Some(a), 9.0);
        assert!(
            (w.timer_s - 0.5).abs() < 1e-12,
            "same effect keeps the timer"
        );
        w.on_patch(Some(b), 0.25);
        assert_eq!(w.timer_s, 0.25);
        // and it holds the loop open
        let mut busy = crate::idle::BusyInputs::default();
        busy.note_character(
            &crate::interp::Pawn::at(0.0, 0.0),
            &w,
            false,
            CharacterPose::Idle,
        );
        assert!(busy.busy(0.0));
    }

    #[test]
    fn warp_reseeds_when_the_effect_changes() {
        let mut w = WarpClock::default();
        w.on_patch(Some(WarpPhase::Despawn), 0.0);
        for _ in 0..20 {
            w.tick(1000.0 / 60.0);
        }
        assert!(w.timer_s > 0.3);
        // despawn -> spawn without passing through null: re-seeded from the synced timer
        w.on_patch(Some(WarpPhase::Spawn), 0.0);
        assert_eq!(w.timer_s, 0.0);
        w.tick(100.0);
        // the same effect continuing keeps the local timer
        w.on_patch(Some(WarpPhase::Spawn), 0.5);
        assert!((w.timer_s - 0.1).abs() < 1e-12);
        w.on_patch(None, 0.9);
        assert_eq!(w.timer_s, 0.0);
        w.tick(100.0);
        assert_eq!(w.timer_s, 0.0, "no effect, no accumulation");
    }
}
