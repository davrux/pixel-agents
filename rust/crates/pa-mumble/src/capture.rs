//! The send path (MUMBLE-28, MUMBLE-29, MUMBLE-30): the voice-activity gate over the level meter,
//! and the framing of captured audio into talk spurts of 20 ms Opus frames.
//!
//! The audio itself comes from pa-audio's capture chain (echo cancellation, noise suppression,
//! gain, limiter, the meter) as 960-sample frames; this module decides what is transmitted. Times
//! are milliseconds on any monotonic clock, injected so a fake clock can drive the whole thing.
//!
//! Ported from `native/crates/pa-mumble/src/capture.rs`.

use pa_audio::MUMBLE_FRAME;
use pa_audio::opus::Encoder;

/// The level meter and the gate are read every 50 ms (`LEVEL_INTERVAL_MS`).
pub const LEVEL_INTERVAL_MS: f64 = 50.0;
/// The gate stays open this long after the last loud sample, so the pauses between words do not
/// chop the tail off every phrase (`GATE_HOLD_MS`).
pub const GATE_HOLD_MS: f64 = 250.0;
/// Opus bit rate (`OPUS_BITRATE`).
pub const OPUS_BITRATE: u32 = 32_000;
/// The largest packet that is sent; a larger one is dropped (`MAX_OPUS_BYTES`).
pub const MAX_OPUS_BYTES: usize = 1_024;

/// The voice-activity gate (`MicGraph`'s level loop).
///
/// Opens whenever the level reaches the threshold (a threshold of 0 is "always") and closes
/// [`GATE_HOLD_MS`] after the last qualifying sample. It starts closed: the first tick opens it.
#[derive(Debug, Clone)]
pub struct Gate {
    threshold: f32,
    open_until: f64,
    open: bool,
}

impl Gate {
    /// A closed gate over `threshold` (0..1).
    pub fn new(threshold: f32) -> Self {
        Self {
            threshold,
            open_until: 0.0,
            open: false,
        }
    }

    /// Moves the threshold.
    pub fn set_threshold(&mut self, threshold: f32) {
        self.threshold = threshold;
    }

    /// Whether the gate is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// One meter reading at `now_ms`. Returns the new state when the gate flipped.
    pub fn tick(&mut self, now_ms: f64, level: f32) -> Option<bool> {
        if self.threshold <= 0.0 || level >= self.threshold {
            self.open_until = now_ms + GATE_HOLD_MS;
        }
        let open = now_ms < self.open_until;
        if open != self.open {
            self.open = open;
            Some(open)
        } else {
            None
        }
    }
}

/// What the send path wants put on the wire, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// One encoded 20 ms frame.
    Frame(Vec<u8>),
    /// The empty terminator that ends a talk spurt.
    Terminator,
}

/// Frames, gate and encoder of one running microphone.
pub struct SendPath {
    gate: Gate,
    encoder: Encoder,
    spurt_open: bool,
    scratch: Vec<u8>,
}

impl SendPath {
    /// Starts a send path (a fresh encoder, the gate closed).
    pub fn new(threshold: f32) -> Result<Self, pa_audio::AudioError> {
        Ok(Self {
            gate: Gate::new(threshold),
            encoder: Encoder::new(OPUS_BITRATE)?,
            spurt_open: false,
            scratch: vec![0; MAX_OPUS_BYTES + 256],
        })
    }

    /// The gate.
    pub fn gate(&self) -> &Gate {
        &self.gate
    }

    /// Moves the threshold.
    pub fn set_threshold(&mut self, threshold: f32) {
        self.gate.set_threshold(threshold);
    }

    /// Whether a talk spurt is open (a frame was sent and no terminator since).
    pub fn spurt_open(&self) -> bool {
        self.spurt_open
    }

    /// One meter reading. When the gate closes the spurt ends: the terminator is returned for the
    /// caller to queue AFTER every frame already produced, on the same queue, so it can never
    /// overtake one (the original's flush-then-send exists for that, and its gate-reopens-early
    /// race cannot happen here).
    pub fn tick(&mut self, now_ms: f64, level: f32) -> (Option<bool>, Option<Outgoing>) {
        let flipped = self.gate.tick(now_ms, level);
        let term = if flipped == Some(false) { self.end_spurt() } else { None };
        (flipped, term)
    }

    /// One captured frame of exactly 960 samples. Encoded only while the mic is on and the gate
    /// is open; otherwise discarded ("gate closed: do not transmit").
    pub fn frame(&mut self, mic_on: bool, pcm: &[f32]) -> Option<Outgoing> {
        debug_assert_eq!(pcm.len(), MUMBLE_FRAME);
        if !mic_on || !self.gate.is_open() {
            return None;
        }
        self.spurt_open = true;
        match self.encoder.encode(pcm, &mut self.scratch) {
            Ok(n) if n <= MAX_OPUS_BYTES => Some(Outgoing::Frame(self.scratch[..n].to_vec())),
            // Oversized, or an encoder error: nothing to send. (The original's encoder failure
            // left the mic metering and silent until it was toggled; here the next frame retries.)
            _ => None,
        }
    }

    /// Ends the open talk spurt, if any (the mic was switched off, or the gate closed).
    pub fn end_spurt(&mut self) -> Option<Outgoing> {
        if !self.spurt_open {
            return None;
        }
        // The encoder stays alive across spurts, as the original's does.
        self.spurt_open = false;
        Some(Outgoing::Terminator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_28_gate_opens_on_level_and_closes_250_ms_later() {
        let mut g = Gate::new(0.5);
        assert_eq!(g.tick(0.0, 0.1), None);
        assert_eq!(g.tick(50.0, 0.6), Some(true));
        assert_eq!(g.tick(100.0, 0.1), None);
        assert_eq!(g.tick(299.0, 0.1), None);
        assert_eq!(g.tick(300.0, 0.1), Some(false));
        // threshold 0 is "always"
        let mut g = Gate::new(0.0);
        assert_eq!(g.tick(10.0, 0.0), Some(true));
        assert_eq!(g.tick(60.0, 0.0), None);
    }

    #[test]
    fn mumble_30_frames_only_while_open_and_one_terminator_per_spurt() {
        let mut p = SendPath::new(0.0).unwrap();
        let pcm = vec![0.1f32; MUMBLE_FRAME];
        assert_eq!(p.frame(true, &pcm), None, "the gate starts closed");
        p.tick(50.0, 0.0);
        assert!(matches!(p.frame(true, &pcm), Some(Outgoing::Frame(f)) if !f.is_empty()));
        assert_eq!(p.frame(false, &pcm), None, "mic off");
        assert!(p.spurt_open());
        assert_eq!(p.end_spurt(), Some(Outgoing::Terminator));
        assert_eq!(p.end_spurt(), None, "only a spurt that sent something ends");
    }

    #[test]
    fn mumble_30_the_gate_closing_ends_the_spurt() {
        let mut p = SendPath::new(0.5).unwrap();
        let pcm = vec![0.1f32; MUMBLE_FRAME];
        p.tick(0.0, 0.9);
        p.frame(true, &pcm);
        let (flip, term) = p.tick(300.0, 0.0);
        assert_eq!((flip, term), (Some(false), Some(Outgoing::Terminator)));
        let (flip, term) = p.tick(350.0, 0.0);
        assert_eq!((flip, term), (None, None));
    }
}
