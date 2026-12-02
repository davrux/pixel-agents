//! The render-on-demand scheduler (D6, RENDER-46, UI-74): the next instant a frame is needed, or
//! `None` to block until an event.
//!
//! Sources of a deadline, and nothing else:
//! * the next pose, furniture, television or effect FRAME BOUNDARY (a typing agent: its 300 ms
//!   boundaries, from [`crate::anim::CharClock::next_boundary_steps`] on the game clock;
//!   wall-phase animations through [`phase_boundary_ms`]);
//! * a warp effect that is running (display rate until it ends) and a follow camera that still
//!   shifts the scene while its pawn converges;
//! * an interpolation step, at `interp_interval` (half the display rate: other figures only), ONLY while a quantised screen position still changes
//!   (`interp::visibly_converging`) AND the loop still syncs entities
//!   (`idle::IdleMachine::syncing`: past the 6-frame grace the picture is frozen, as in the TypeScript,
//!   and a wake for a pawn that no longer moves would draw nothing new);
//! * egui's requested repaint delay;
//!
//! and a hidden window (occluded, minimised, or inferred by redraw backpressure, D10) returns
//! `None` whatever else is pending. A still world has no deadline at all.

use std::time::{Duration, Instant};

/// A frame interval below this is not believed (a zero would make interpolation a busy loop).
pub const MIN_FRAME_INTERVAL: Duration = Duration::from_millis(1);

/// What can request a frame.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    /// Next pose/furniture/TV/effect frame boundary.
    pub next_boundary: Option<Instant>,
    /// Interpolation still changes a quantised screen position.
    pub interpolating: bool,
    /// A warp effect (matrix, beam, phoenix ...) is running on a visible figure: its picture is a
    /// continuous function of the effect clock, so it asks for display-rate frames until it ends.
    pub effect_running: bool,
    /// The follow camera still shifts the scene by a visible amount while the followed pawn
    /// converges ([`crate::Camera::follow_converging`]). The followed pawn alone looks static
    /// (it stays centred), which is why [`Inputs::interpolating`] does not cover it.
    pub camera_converging: bool,
    /// egui's requested repaint delay.
    pub egui_repaint: Option<Duration>,
    /// The window is hidden (occluded, minimised, or inferred by backpressure, D10).
    pub hidden: bool,
    /// Display frame interval: what an effect or a converging follow camera asks for.
    pub frame_interval: Duration,
    /// The interval when ONLY other figures interpolate (nothing of the player's own view moves):
    /// their positions are closed-form in time, so sampling them at half the display rate costs
    /// one pixel or so per frame and halves the work of an animated world. A zero is read as
    /// [`MIN_FRAME_INTERVAL`] like `frame_interval`.
    pub interp_interval: Duration,
}

/// Picks the next deadline.
#[derive(Debug, Clone, Default)]
pub struct FrameScheduler {
    _private: (),
}

impl FrameScheduler {
    /// The next instant a frame is needed, or `None` to block until an event.
    pub fn next_deadline(&mut self, now: Instant, inputs: &Inputs) -> Option<Instant> {
        if inputs.hidden {
            return None;
        }
        let mut best: Option<Instant> = inputs.next_boundary;
        let mut take = |t: Instant| best = Some(best.map_or(t, |b| b.min(t)));
        if inputs.effect_running || inputs.camera_converging {
            take(now + inputs.frame_interval.max(MIN_FRAME_INTERVAL));
        } else if inputs.interpolating {
            take(now + inputs.interp_interval.max(MIN_FRAME_INTERVAL));
        }
        if let Some(d) = inputs.egui_repaint {
            take(now + d);
        }
        best
    }
}

/// The next boundary, in ms on the wall clock, of an animation whose phase is a pure function of the
/// wall clock: frames `period_ms` long starting at `origin_ms` (`animationFrameAt(base, time.now)`
/// for a group with equal frame durations, the sip loop's period, the scuffle cloud's 90 ms).
/// Returns the first boundary strictly after `now_ms`; `None` for a non-positive or non-finite period.
pub fn phase_boundary_ms(now_ms: f64, origin_ms: f64, period_ms: f64) -> Option<f64> {
    if period_ms.is_nan() || period_ms <= 0.0 || !period_ms.is_finite() || !now_ms.is_finite() {
        return None;
    }
    let n = ((now_ms - origin_ms) / period_ms).floor() + 1.0;
    Some(origin_ms + n * period_ms)
}

/// Milliseconds from `elapsed_ms` until the shown frame changes, for a looping sequence of frames
/// with UNEQUAL durations: a television's delays (`[100, 50, 2000]`), a furniture animation group
/// with mixed `durationMs`. Frame `f` is shown for `elapsed % total` in `[start_f, end_f)`, which is
/// how `tvFrameAt` and `animationFrameAt` both read their clock, so a frame of zero length is never
/// shown and never the answer. `None` when the picture never changes: fewer than two frames with a
/// positive duration, or a non-finite duration or time. A negative `elapsed_ms` (a clock that has not
/// started) counts as 0, which can only wake early.
pub fn sequence_next_change_ms(durations_ms: &[f64], elapsed_ms: f64) -> Option<f64> {
    if !elapsed_ms.is_finite() || durations_ms.iter().any(|d| !d.is_finite() || *d < 0.0) {
        return None;
    }
    if durations_ms.iter().filter(|d| **d > 0.0).count() < 2 {
        return None;
    }
    let total: f64 = durations_ms.iter().sum();
    let t = elapsed_ms.max(0.0) % total;
    let mut end = 0.0;
    for d in durations_ms {
        end += d;
        if t < end {
            return Some(end - t);
        }
    }
    // float dust at the very end of the loop: the loop restarts
    Some(total - t)
}

/// [`sequence_next_change_ms`] as an absolute boundary on the wall clock: the frame sequence started
/// at `origin_ms`, and the answer is the first change after `now_ms`.
pub fn sequence_boundary_ms(now_ms: f64, origin_ms: f64, durations_ms: &[f64]) -> Option<f64> {
    sequence_next_change_ms(durations_ms, now_ms - origin_ms).map(|d| now_ms + d)
}

/// The earliest of several boundaries in ms (ignoring `None`).
pub fn earliest_ms(boundaries: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
    boundaries
        .into_iter()
        .flatten()
        .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.min(b))))
}

/// Converts a wall-clock ms (on the application's monotonic clock whose zero is `origin`) to an
/// `Instant`. A negative or non-finite value maps to `origin`.
pub fn instant_at(origin: Instant, ms: f64) -> Instant {
    if ms.is_finite() && ms > 0.0 {
        origin + Duration::from_secs_f64(ms / 1000.0)
    } else {
        origin
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_world_blocks() {
        let mut s = FrameScheduler::default();
        let i = Inputs {
            frame_interval: Duration::from_millis(16),
            ..Default::default()
        };
        assert_eq!(s.next_deadline(Instant::now(), &i), None);
    }

    #[test]
    fn hidden_window_blocks_even_with_boundary() {
        let mut s = FrameScheduler::default();
        let now = Instant::now();
        let i = Inputs {
            next_boundary: Some(now + Duration::from_millis(300)),
            interpolating: true,
            egui_repaint: Some(Duration::ZERO),
            hidden: true,
            ..Default::default()
        };
        assert_eq!(s.next_deadline(now, &i), None);
    }

    #[test]
    fn the_earliest_source_wins() {
        let mut s = FrameScheduler::default();
        let now = Instant::now();
        let i = Inputs {
            next_boundary: Some(now + Duration::from_millis(300)),
            interpolating: true,
            frame_interval: Duration::from_micros(16_667),
            interp_interval: Duration::from_micros(16_667),
            egui_repaint: Some(Duration::from_millis(100)),
            ..Default::default()
        };
        assert_eq!(
            s.next_deadline(now, &i),
            Some(now + Duration::from_micros(16_667))
        );
        let j = Inputs {
            interpolating: false,
            ..i.clone()
        };
        assert_eq!(
            s.next_deadline(now, &j),
            Some(now + Duration::from_millis(100))
        );
    }

    #[test]
    fn effects_and_a_converging_follow_camera_ask_for_display_rate_frames() {
        let mut s = FrameScheduler::default();
        let now = Instant::now();
        let frame = Duration::from_micros(16_667);
        for (effect_running, camera_converging) in [(true, false), (false, true), (true, true)] {
            let i = Inputs {
                effect_running,
                camera_converging,
                frame_interval: frame,
                next_boundary: Some(now + Duration::from_millis(300)),
                ..Default::default()
            };
            assert_eq!(s.next_deadline(now, &i), Some(now + frame));
            let hidden = Inputs { hidden: true, ..i };
            assert_eq!(s.next_deadline(now, &hidden), None);
        }
    }

    #[test]
    fn interpolation_alone_is_sampled_at_the_slower_interval() {
        let mut s = FrameScheduler::default();
        let now = Instant::now();
        let i = Inputs {
            interpolating: true,
            frame_interval: Duration::from_micros(16_667),
            interp_interval: Duration::from_micros(33_333),
            ..Default::default()
        };
        assert_eq!(
            s.next_deadline(now, &i),
            Some(now + Duration::from_micros(33_333))
        );
        // with the camera converging or an effect running, display rate wins
        for (effect_running, camera_converging) in [(true, false), (false, true), (true, true)] {
            let j = Inputs {
                effect_running,
                camera_converging,
                ..i.clone()
            };
            assert_eq!(
                s.next_deadline(now, &j),
                Some(now + Duration::from_micros(16_667))
            );
        }
    }

    #[test]
    fn unequal_frames_change_at_their_own_ends() {
        let tv = [100.0, 50.0, 2000.0];
        assert_eq!(sequence_next_change_ms(&tv, 0.0), Some(100.0));
        assert_eq!(sequence_next_change_ms(&tv, 99.5), Some(0.5));
        assert_eq!(sequence_next_change_ms(&tv, 100.0), Some(50.0));
        assert_eq!(sequence_next_change_ms(&tv, 150.0), Some(2000.0));
        assert_eq!(sequence_next_change_ms(&tv, 2149.0), Some(1.0));
        assert_eq!(sequence_next_change_ms(&tv, 2150.0), Some(100.0));
        assert_eq!(sequence_boundary_ms(10_000.0, 0.0, &tv), Some(10_750.0));
        // a frame that is never shown is never the answer
        assert_eq!(sequence_next_change_ms(&[0.0, 70.0, 30.0], 0.0), Some(70.0));
        // a picture that never changes asks for nothing
        assert_eq!(sequence_next_change_ms(&[], 5.0), None);
        assert_eq!(sequence_next_change_ms(&[500.0], 5.0), None);
        assert_eq!(sequence_next_change_ms(&[0.0, 500.0], 5.0), None);
        assert_eq!(sequence_next_change_ms(&[100.0, f64::NAN], 5.0), None);
        assert_eq!(sequence_next_change_ms(&tv, f64::NAN), None);
        // a clock that has not started waits for the first frame to end
        assert_eq!(sequence_next_change_ms(&tv, -5000.0), Some(100.0));
    }

    #[test]
    fn phase_boundaries() {
        assert_eq!(phase_boundary_ms(0.0, 0.0, 90.0), Some(90.0));
        assert_eq!(phase_boundary_ms(89.9, 0.0, 90.0), Some(90.0));
        assert_eq!(phase_boundary_ms(90.0, 0.0, 90.0), Some(180.0));
        assert_eq!(phase_boundary_ms(1.0, 0.0, 0.0), None);
        assert_eq!(earliest_ms([None, Some(5.0), Some(3.0)]), Some(3.0));
        assert_eq!(earliest_ms([None, None]), None);
    }
}
