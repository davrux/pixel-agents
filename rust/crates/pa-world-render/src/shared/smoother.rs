//! Phaser's smoothed delta (`TimeStep.js`, spec render.md §3.18): the clock every ACCUMULATOR
//! uses (character animation timer, warp timer, interpolation, drive-zoom ease). Phases follow the
//! raw wall clock instead.

const HISTORY: usize = 10;
const MAX_RAW_MS: f64 = 200.0;
const COOL_CAP_MS: f64 = 1000.0 / 60.0;

#[derive(Clone, Debug)]
pub struct DeltaSmoother {
    history: [f64; HISTORY],
    idx: usize,
    cool_down: u32,
}

impl Default for DeltaSmoother {
    fn default() -> Self {
        let mut s = DeltaSmoother {
            history: [0.0; HISTORY],
            idx: 0,
            cool_down: 0,
        };
        s.reset();
        s
    }
}

impl DeltaSmoother {
    /// `resetDelta`: on start, focus and resume.
    pub fn reset(&mut self) {
        for h in &mut self.history {
            *h = h.min(COOL_CAP_MS);
            if *h == 0.0 {
                *h = COOL_CAP_MS;
            }
        }
        self.cool_down = 120;
    }

    /// One frame: the raw ms since the last frame → the smoothed delta in ms.
    pub fn step(&mut self, raw_ms: f64, focused: bool) -> f64 {
        let mut raw = raw_ms.max(0.0);
        if self.cool_down > 0 || !focused {
            raw = raw.min(COOL_CAP_MS);
            self.cool_down = self.cool_down.saturating_sub(1);
        }
        if raw > MAX_RAW_MS {
            raw = self.history[self.idx].min(MAX_RAW_MS);
        }
        self.history[self.idx] = raw;
        self.idx = (self.idx + 1) % HISTORY;
        self.history.iter().sum::<f64>() / HISTORY as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_sleep_does_not_jump() {
        let mut s = DeltaSmoother::default();
        for _ in 0..200 {
            s.step(16.0, true);
        }
        let d = s.step(3000.0, true);
        assert!(d < 20.0, "{d}");
    }
}
