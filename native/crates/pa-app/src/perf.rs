//! The numbers of the perf overlay (SCENE-64): fps, the rolling cost of a frame, the counts of the
//! world, and the loop state. `pa-ui-hud` formats the line; nothing wrote the numbers until this
//! module, so F8 showed zeros.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use pa_motion::idle::IdleState;
use pa_ui_hud::perf_overlay::{LoopState, PerfNumbers, rolling_ms};

/// Frames drawn in this window are the fps.
const FPS_WINDOW: Duration = Duration::from_secs(1);

/// Measures what the overlay shows that only the loop knows.
#[derive(Debug, Default)]
pub struct PerfMeter {
    draws: VecDeque<Instant>,
    avg_ms: f64,
}

/// What the world reports about itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct WorldCounts {
    /// Characters known.
    pub characters: u32,
    /// Live GPU textures (pages and standalone).
    pub textures: u32,
    /// Atlas pages.
    pub pages: u32,
    /// Packed frames.
    pub frames: u32,
    /// Statics submitted.
    pub drawn: u32,
    /// Statics owned.
    pub total: u32,
    /// The idle machine's verdict.
    pub state: IdleState,
    /// Frames the guard skipped.
    pub errors: u32,
}

impl PerfMeter {
    /// A frame was drawn at `now` and cost `cost_ms`.
    pub fn on_draw(&mut self, now: Instant, cost_ms: f64) {
        self.draws.push_back(now);
        self.avg_ms = rolling_ms(self.avg_ms, cost_ms);
        self.prune(now);
    }

    fn prune(&mut self, now: Instant) {
        while self
            .draws
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) > FPS_WINDOW)
        {
            self.draws.pop_front();
        }
    }

    /// The numbers at `now`.
    pub fn numbers(&mut self, now: Instant, w: &WorldCounts) -> PerfNumbers {
        self.prune(now);
        PerfNumbers {
            fps: self.draws.len() as f64,
            ms: self.avg_ms,
            characters: w.characters,
            textures: w.textures,
            pages: w.pages,
            frames: w.frames,
            drawn: w.drawn,
            total: w.total,
            state: match w.state {
                IdleState::Active => LoopState::Active,
                IdleState::Idle => LoopState::Idle,
                IdleState::Asleep => LoopState::Asleep,
            },
            errors: w.errors,
        }
    }
}

/// Whether the environment starts the overlay on (`?perf=1` of the web client).
pub fn env_wants_overlay() -> bool {
    std::env::var("PIXEL_PERF").is_ok_and(|v| v == "1")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_ui_hud::perf_overlay::format_line;

    #[test]
    fn scene_64_the_line_carries_a_parseable_fps_and_state() {
        let t0 = Instant::now();
        let mut m = PerfMeter::default();
        for i in 0..30 {
            m.on_draw(t0 + Duration::from_millis(i * 20), 2.0);
        }
        let w = WorldCounts {
            characters: 8,
            textures: 3,
            pages: 1,
            frames: 120,
            drawn: 900,
            total: 3000,
            state: IdleState::Idle,
            errors: 0,
        };
        let n = m.numbers(t0 + Duration::from_millis(600), &w);
        assert_eq!(n.fps, 30.0);
        assert!(n.ms > 0.0 && n.ms < 2.0);
        let line = format_line(&n);
        assert!(line.starts_with(" 30 fps"), "{line}");
        assert!(line.contains(" 8 chars"), "{line}");
        assert!(line.contains("900/3000"), "{line}");
        assert!(line.contains("idle"), "{line}");
    }

    #[test]
    fn fps_decays_when_nothing_is_drawn() {
        let t0 = Instant::now();
        let mut m = PerfMeter::default();
        m.on_draw(t0, 1.0);
        let n = m.numbers(t0 + Duration::from_secs(3), &WorldCounts::default());
        assert_eq!(n.fps, 0.0);
    }

    #[test]
    fn asleep_maps_to_asleep() {
        let mut m = PerfMeter::default();
        let w = WorldCounts {
            state: IdleState::Asleep,
            ..Default::default()
        };
        assert_eq!(m.numbers(Instant::now(), &w).state, LoopState::Asleep);
    }
}
