//! A biquad, with the band-pass coefficients Chromium's `BiquadFilterNode` computes (the Audio EQ
//! Cookbook band-pass with constant 0 dB peak gain, `Biquad::SetBandpassParams`).
//!
//! Ported from `native/crates/pa-audio/src/synth/biquad.rs`.

use std::f64::consts::PI;

/// A direct-form-I biquad with `f64` state.
#[derive(Debug, Clone, Default)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Biquad {
    /// Band-pass at `freq_hz` with quality `q`, at `rate` Hz.
    pub fn bandpass(freq_hz: f64, q: f64, rate: f64) -> Self {
        let frequency = (freq_hz / (rate / 2.0)).clamp(0.0, 1.0);
        let q = q.max(0.0);
        let (b0, b1, b2, a0, a1, a2);
        if frequency > 0.0 && frequency < 1.0 {
            if q > 0.0 {
                let w0 = PI * frequency;
                let alpha = w0.sin() / (2.0 * q);
                let k = w0.cos();
                b0 = alpha;
                b1 = 0.0;
                b2 = -alpha;
                a0 = 1.0 + alpha;
                a1 = -2.0 * k;
                a2 = 1.0 - alpha;
            } else {
                // Q of 0 makes the filter an all-pass (the browser's answer).
                b0 = 1.0;
                b1 = 0.0;
                b2 = 0.0;
                a0 = 1.0;
                a1 = 0.0;
                a2 = 0.0;
            }
        } else {
            // At 0 or nyquist a band-pass passes nothing.
            b0 = 0.0;
            b1 = 0.0;
            b2 = 0.0;
            a0 = 1.0;
            a1 = 0.0;
            a2 = 0.0;
        }
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            ..Self::default()
        }
    }

    /// Filters one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let x = f64::from(x);
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A band-pass peaks at its centre frequency and rejects far-off tones.
    #[test]
    fn bandpass_passes_the_centre_and_rejects_the_rest() {
        let gain = |f: f64| {
            let mut b = Biquad::bandpass(1400.0, 0.8, 48_000.0);
            let mut peak = 0f32;
            for i in 0..48_000 {
                let y = b.process((2.0 * PI * f * i as f64 / 48_000.0).sin() as f32);
                if i > 24_000 {
                    peak = peak.max(y.abs());
                }
            }
            peak
        };
        assert!((gain(1400.0) - 1.0).abs() < 0.01);
        assert!(gain(100.0) < 0.2);
        assert!(gain(15_000.0) < 0.2);
    }
}
