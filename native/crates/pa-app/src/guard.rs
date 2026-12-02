//! The frame guard (UI-79): a panic in one frame must not stop the loop.
//!
//! Phaser's loop survives an exception thrown by `update()` because the browser's frame callback is
//! rescheduled by whoever called it. A Rust panic unwinds through the event loop and ends the
//! process, taking every zone's session with it. [`FrameGuard::run`] catches it, counts it, logs the
//! first one and then at most one a minute (a bug that fires every frame must not fill the disk),
//! and lets the next frame run. The renderer has its own guard around the part of a frame it owns
//! (RENDER-47); this one wraps the rest: the scene's update, the draw-list build and the chrome.
//!
//! What a caught panic cannot promise is that the state it interrupted is sound. The next frame runs
//! on whatever the failed one left, which for a frame that only READS the scene and WRITES a draw list
//! is a stale picture, and for the scene's own update is a half-applied step: the same trade the
//! TypeScript made.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

/// Catches panics of one kind of frame work.
#[derive(Debug, Default)]
pub struct FrameGuard {
    failures: u64,
    last_logged: Option<Instant>,
}

/// How often a repeating failure is logged.
const LOG_EVERY: Duration = Duration::from_secs(60);

impl FrameGuard {
    /// A guard that has caught nothing.
    pub fn new() -> FrameGuard {
        FrameGuard::default()
    }

    /// Runs `f`; a panic is caught and `None` returned.
    pub fn run<T>(&mut self, what: &str, f: impl FnOnce() -> T) -> Option<T> {
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(v) => Some(v),
            Err(payload) => {
                self.failures += 1;
                let now = Instant::now();
                if self
                    .last_logged
                    .is_none_or(|t| now.duration_since(t) >= LOG_EVERY)
                {
                    self.last_logged = Some(now);
                    let msg = payload
                        .downcast_ref::<&str>()
                        .map(|s| (*s).to_owned())
                        .or_else(|| payload.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "a non-string panic".to_owned());
                    tracing::error!(
                        "[frame guard] {what} panicked, the frame is skipped (failure {}): {msg}",
                        self.failures
                    );
                }
                None
            }
        }
    }

    /// How many frames this guard has skipped.
    pub fn failures(&self) -> u64 {
        self.failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_79_a_panic_in_one_frame_skips_that_frame_and_the_next_runs() {
        let mut g = FrameGuard::new();
        assert_eq!(g.run("fine", || 7), Some(7));
        let r: Option<()> = g.run("broken", || panic!("an exception in update()"));
        assert_eq!(r, None);
        assert_eq!(g.failures(), 1);
        // The loop carries on: the next frame is an ordinary one.
        assert_eq!(g.run("fine", || 8), Some(8));
        // A String payload and a repeating failure are counted, not fatal.
        for i in 0..5 {
            assert!(g.run("broken", || panic!("failure {i}")).is_none());
        }
        assert_eq!(g.failures(), 6);
    }
}
