//! The voice-activity gate of the microphone path (conference.md 6.5, 6.13; DEV-CONF-1).
//!
//! `micGraph.ts` computed the gate (open while `threshold <= 0 || level >= threshold`, held open
//! 250 ms after the last open sample) and never applied it to the audio: the threshold slider moved
//! the meter and nothing else, against every comment in the file. Here the gate is applied. At the
//! default threshold of 0 it never closes, which is also what the original transmitted.

use crate::LEVEL_FRAME_MS;

/// How long the gate stays open after the last loud frame (`GATE_HOLD_MS`).
pub const GATE_HOLD_MS: f64 = 250.0;

/// `openUntil` / `gateOpen` of `micGraph.ts`.
#[derive(Debug, Clone, Default)]
pub struct VoiceGate {
    open_until: f64,
    open: bool,
}

impl VoiceGate {
    /// A closed gate.
    pub fn new() -> Self {
        Self::default()
    }

    /// One evaluation: `level` is the 0..1 meter value, `threshold` the setting, `now_ms` any
    /// monotonic clock. Returns whether the gate is open afterwards.
    pub fn update(&mut self, level: f32, threshold: f32, now_ms: f64) -> bool {
        if threshold <= 0.0 || level >= threshold {
            self.open_until = now_ms + GATE_HOLD_MS;
        }
        self.open = now_ms < self.open_until;
        self.open
    }

    /// The state after the last [`update`](Self::update).
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// The gain the gate applies to the samples, with a ramp across the frame where it changes.
///
/// Zeroing a frame the instant the gate closes (or passing one at full level the instant it opens)
/// is a step in the waveform, which is a click at every edge of the threshold. The gain therefore
/// moves linearly from the previous frame's value to this one's across the 10 ms frame, and holds
/// when nothing changed, in which case the samples are converted exactly as before.
#[derive(Debug, Clone, Copy, Default)]
pub struct GateGain {
    prev: f32,
}

impl GateGain {
    /// A closed gate (gain 0).
    pub fn new() -> Self {
        Self::default()
    }

    /// Converts one frame to 16-bit PCM under the gate state `open`.
    pub fn apply(&mut self, open: bool, input: &[f32], out: &mut [i16]) {
        let target = if open { 1.0f32 } else { 0.0 };
        let n = input.len().min(out.len());
        let to_pcm = |v: f32| (v * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
        if self.prev == target {
            if open {
                for (d, s) in out.iter_mut().zip(input) {
                    *d = to_pcm(*s);
                }
            } else {
                out.fill(0);
            }
            return;
        }
        let from = self.prev;
        for (i, (d, s)) in out.iter_mut().zip(input).enumerate() {
            let g = from + (target - from) * ((i + 1) as f32 / n as f32);
            *d = to_pcm(s * g);
        }
        self.prev = target;
    }
}

/// The meter window: the analyser's `fftSize` of 512 samples.
pub const METER_WINDOW: usize = 512;

/// A rolling window of the last [`METER_WINDOW`] samples, for the 0..1 level (CONFERENCE-73).
#[derive(Debug, Clone)]
pub struct LevelMeter {
    ring: [f32; METER_WINDOW],
    pos: usize,
    filled: usize,
}

impl Default for LevelMeter {
    fn default() -> Self {
        Self {
            ring: [0.0; METER_WINDOW],
            pos: 0,
            filled: 0,
        }
    }
}

impl LevelMeter {
    /// An empty window (reads as silence).
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds samples (post-gain, as the tap sits in the original).
    pub fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            self.ring[self.pos] = s;
            self.pos = (self.pos + 1) % METER_WINDOW;
        }
        self.filled = (self.filled + samples.len()).min(METER_WINDOW);
    }

    /// RMS over the whole window; the window starts as zeros, like a fresh analyser's buffer.
    pub fn rms(&self) -> f32 {
        let sum: f32 = self.ring.iter().map(|s| s * s).sum();
        (sum / METER_WINDOW as f32).sqrt()
    }

    /// The meter value (`level_from_rms` of the window).
    pub fn level(&self) -> f32 {
        pa_audio::level_from_rms(self.rms())
    }
}

/// The meter reports every 50 ms, i.e. every this many 10 ms frames.
pub const FRAMES_PER_LEVEL: u32 = (50 / LEVEL_FRAME_MS) as u32;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn micgraph_gate_holds_250_ms() {
        let mut g = VoiceGate::new();
        assert!(
            !g.update(0.1, 0.5, 0.0),
            "below the threshold from the start: closed"
        );
        assert!(g.update(0.6, 0.5, 100.0));
        assert!(g.update(0.1, 0.5, 349.0), "still within the hold");
        assert!(!g.update(0.1, 0.5, 350.0), "hold over");
        assert!(g.update(0.5, 0.5, 400.0), "level >= threshold opens");
    }

    #[test]
    fn a_zero_threshold_never_closes() {
        let mut g = VoiceGate::new();
        for t in 0..100 {
            assert!(g.update(0.0, 0.0, f64::from(t) * 10.0));
        }
        assert!(g.update(0.0, -1.0, 2000.0));
    }

    #[test]
    fn conference_73_level_scale() {
        let mut m = LevelMeter::new();
        assert_eq!(m.level(), 0.0);
        m.push(&[0.5; METER_WINDOW]);
        // rms 0.5 = -6.02 dB -> (−6.02 + 60) / 50 clamps to 1
        assert_eq!(m.level(), 1.0);
        m.push(&[0.001; METER_WINDOW]);
        // rms 0.001 = -60 dB -> 0
        assert!(m.level() < 1e-3);
        m.push(&[0.01; METER_WINDOW]);
        // -40 dB -> 0.4
        assert!((m.level() - 0.4).abs() < 1e-3);
    }

    /// A constant tone through a closing and an opening gate: the output never steps by more than
    /// the tone itself does between two samples, which is what "no click" means.
    #[test]
    fn the_gate_ramps_instead_of_stepping() {
        // 400 Hz is exactly four cycles in a 480-sample frame, so the frames join without a seam
        // of their own (440 Hz did not, and the test then measured its own discontinuity).
        let tone: Vec<f32> = (0..480)
            .map(|i| 0.5 * (i as f32 * 2.0 * std::f32::consts::PI * 400.0 / 48_000.0).sin())
            .collect();
        let max_step_of_tone = tone
            .windows(2)
            .map(|w| ((w[1] - w[0]) * 32767.0).abs())
            .fold(0.0f32, f32::max);
        let mut g = GateGain::new();
        let mut run = |open: bool| {
            let mut pcm = vec![0i16; 480];
            g.apply(open, &tone, &mut pcm);
            pcm
        };
        let mut all: Vec<i16> = Vec::new();
        for open in [true, true, true, false, false, true, true] {
            all.extend(run(open));
        }
        let worst = all
            .windows(2)
            .map(|w| (i32::from(w[1]) - i32::from(w[0])).abs())
            .max()
            .unwrap_or(0) as f32;
        // The first frame fades in from silence, the fourth fades out: the largest step stays within
        // the tone's own (a hard cut at the tone's peak would be ~16000).
        assert!(
            worst <= max_step_of_tone * 1.01 + 2.0,
            "worst step {worst}, the tone's own {max_step_of_tone}"
        );
        // And the steady states are exact: open passes the samples, closed is silence.
        let open_frame = &all[2 * 480..3 * 480];
        for (o, s) in open_frame.iter().zip(&tone) {
            assert_eq!(*o, (s * 32767.0).round() as i16);
        }
        assert!(all[4 * 480..5 * 480].iter().all(|&v| v == 0));
        // The closing frame ends in silence and the opening one ends at full level.
        assert_eq!(all[4 * 480 - 1], 0);
        assert_eq!(all[6 * 480 - 1], (tone[479] * 32767.0).round() as i16);
    }
}
