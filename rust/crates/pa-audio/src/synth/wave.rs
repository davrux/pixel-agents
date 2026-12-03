//! The band-limited oscillator of the Web Audio API, as Chromium implements it.
//!
//! `OscillatorNode` does not compute `sin(2 pi f t)` or a naive ramp: it reads one of a ladder of
//! 4096-point wavetables, each band-limited for its pitch range (three ranges per octave), and
//! linearly interpolates both along the table and between the two ranges that bracket the
//! current frequency. The amplitude of the built-in shapes depends on that (a sawtooth's Gibbs
//! overshoot is normalised away, a square comes out at about 0.85), so a synth that wants to
//! match what the browser played within -60 dB has to build the same tables, not the same maths.
//!
//! The coefficients are the Web Audio specification's (sine series `b_n`); the table sizes, range
//! layout, partial culling and normalisation are measured against Chromium 156 renders
//! (`native/oracle/pa-audio`), and `tests/synth_oracle.rs` keeps them honest.
//!
//! Ported from `native/crates/pa-audio/src/synth/wave.rs`.

use std::f64::consts::PI;
use std::sync::OnceLock;

/// Points in a wavetable at 44.1 to 88.2 kHz.
pub const TABLE_SIZE: usize = 4096;
/// Table points per sample at 1 Hz (the browser's `rate_scale`, a float32).
const RATE_SCALE: f32 = TABLE_SIZE as f32 / 48_000.0;
/// Pitch ranges per octave.
const BANDS_PER_OCTAVE: f32 = 3.0;
/// 36 ranges: three per octave across log2(4096) = 12 octaves.
pub const RANGES: usize = 36;
const MAX_PARTIALS: usize = TABLE_SIZE / 2;

/// The four built-in waveform shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Wave {
    /// `sine`.
    #[default]
    Sine,
    /// `square`.
    Square,
    /// `sawtooth`.
    Sawtooth,
    /// `triangle`.
    Triangle,
}

impl Wave {
    /// Parses the Web Audio `OscillatorType` string.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "sine" => Self::Sine,
            "square" => Self::Square,
            "sawtooth" => Self::Sawtooth,
            "triangle" => Self::Triangle,
            _ => return None,
        })
    }

    fn index(self) -> usize {
        match self {
            Self::Sine => 0,
            Self::Square => 1,
            Self::Sawtooth => 2,
            Self::Triangle => 3,
        }
    }

    /// The sine-series coefficient `b_n` of harmonic `n` (n >= 1), per the specification.
    fn coefficient(self, n: usize) -> f64 {
        let nf = n as f64;
        match self {
            Self::Sine => f64::from(u8::from(n == 1)),
            Self::Square => {
                if n % 2 == 1 {
                    4.0 / (PI * nf)
                } else {
                    0.0
                }
            }
            Self::Sawtooth => {
                let b = 2.0 / (PI * nf);
                if n % 2 == 1 { b } else { -b }
            }
            Self::Triangle => {
                if n % 2 == 1 {
                    let sign = if ((n - 1) / 2) % 2 == 1 { -1.0 } else { 1.0 };
                    8.0 * sign / (PI * nf * PI * nf)
                } else {
                    0.0
                }
            }
        }
    }
}

/// The frequency of range 0, in Hz: nyquist / max partials.
fn lowest_fundamental(rate: f32) -> f32 {
    (0.5 * rate) / MAX_PARTIALS as f32
}

/// How many harmonics a range keeps (the rest would alias): everything that stays under nyquist
/// at the TOP of the range, i.e. one band above its nominal pitch.
fn partials_for_range(range: usize, rate: f32) -> usize {
    let nyquist = 0.5 * rate;
    let pitch = lowest_fundamental(rate) * 2f32.powf((range + 1) as f32 / BANDS_PER_OCTAVE);
    ((nyquist / pitch).floor() as usize).clamp(1, MAX_PARTIALS - 1)
}

type Table = Box<[f32; TABLE_SIZE]>;

/// The wavetable ladder of one shape, built lazily per range (building all 36 for a sawtooth is
/// about 8 million sine lookups, and a chime needs two or three of them).
struct Ladder {
    wave: Wave,
    rate: f32,
    tables: Vec<OnceLock<Table>>,
    /// 1 / the peak of range 0, applied to every range.
    scale: OnceLock<f32>,
}

fn sine_lut() -> &'static [f64; TABLE_SIZE] {
    static LUT: OnceLock<[f64; TABLE_SIZE]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0.0; TABLE_SIZE];
        for (k, v) in t.iter_mut().enumerate() {
            *v = (2.0 * PI * k as f64 / TABLE_SIZE as f64).sin();
        }
        t
    })
}

impl Ladder {
    fn new(wave: Wave, rate: f32) -> Self {
        Self {
            wave,
            rate,
            tables: (0..RANGES).map(|_| OnceLock::new()).collect(),
            scale: OnceLock::new(),
        }
    }

    fn raw(&self, range: usize) -> Table {
        self.sum(partials_for_range(range, self.rate))
    }

    /// The sine series of the first `partials` harmonics.
    fn sum(&self, partials: usize) -> Table {
        let lut = sine_lut();
        let mut t = Box::new([0f32; TABLE_SIZE]);
        let mut acc = [0f64; TABLE_SIZE];
        for n in 1..=partials {
            let b = self.wave.coefficient(n);
            if b == 0.0 {
                continue;
            }
            let mut idx = 0usize;
            for a in acc.iter_mut() {
                *a += b * lut[idx];
                idx = (idx + n) & (TABLE_SIZE - 1);
            }
        }
        for (o, a) in t.iter_mut().zip(acc.iter()) {
            *o = *a as f32;
        }
        t
    }

    fn scale(&self) -> f32 {
        *self.scale.get_or_init(|| {
            // Normalised to the peak of the table with EVERY harmonic the table can hold, which is
            // what makes a sawtooth's Gibbs overshoot (and a square's) come out at unity.
            let full = self.sum(MAX_PARTIALS - 1);
            let max = full.iter().fold(0f32, |m, v| m.max(v.abs()));
            if max != 0.0 { 1.0 / max } else { 0.5 }
        })
    }

    fn table(&self, range: usize) -> &[f32; TABLE_SIZE] {
        let scale = self.scale();
        self.tables[range].get_or_init(|| {
            let mut t = self.raw(range);
            for v in t.iter_mut() {
                *v *= scale;
            }
            t
        })
    }
}

fn ladder(wave: Wave) -> &'static Ladder {
    static LADDERS: OnceLock<[Ladder; 4]> = OnceLock::new();
    let l = LADDERS.get_or_init(|| {
        [
            Ladder::new(Wave::Sine, 48_000.0),
            Ladder::new(Wave::Square, 48_000.0),
            Ladder::new(Wave::Sawtooth, 48_000.0),
            Ladder::new(Wave::Triangle, 48_000.0),
        ]
    });
    &l[wave.index()]
}

/// The two tables bracketing `freq`, and how far between them it sits (0 = all lower).
fn tables_for(l: &'static Ladder, freq: f32) -> (&'static [f32; TABLE_SIZE], &'static [f32; TABLE_SIZE], f32) {
    let freq = freq.abs();
    let ratio = if freq > 0.0 {
        freq / lowest_fundamental(l.rate)
    } else {
        0.5
    };
    // One cent of slack so a frequency a rounding error over a boundary stays in its range.
    let cents = ratio.log2() * 1200.0;
    if cents < 0.0 {
        let t = l.table(0);
        return (t, t, 0.0);
    }
    let pitch_range = cents / (1200.0 / BANDS_PER_OCTAVE);
    if pitch_range >= (RANGES - 1) as f32 {
        let t = l.table(RANGES - 1);
        return (t, t, 0.0);
    }
    let i1 = pitch_range as usize;
    let i2 = (i1 + 1).min(RANGES - 1);
    (l.table(i1), l.table(i2), pitch_range - i1 as f32)
}

/// One oscillator voice: a phase and a shape.
#[derive(Debug, Clone)]
pub struct Oscillator {
    wave: Wave,
    /// Position in the table, in samples; f64 as in the browser.
    phase: f64,
}

impl Oscillator {
    /// A new oscillator at phase 0.
    pub fn new(wave: Wave) -> Self {
        // Build the ladder's first tables now, off the audio thread.
        let _ = ladder(wave);
        Self { wave, phase: 0.0 }
    }

    /// Renders one sample at `freq` Hz (sample rate 48 kHz) and advances the phase.
    #[inline]
    pub fn next(&mut self, freq: f32) -> f32 {
        let l = ladder(self.wave);
        let (lower, higher, mix) = tables_for(l, freq);
        let idx = self.phase as usize;
        let frac = (self.phase - idx as f64) as f32;
        let i1 = idx & (TABLE_SIZE - 1);
        let i2 = (idx + 1) & (TABLE_SIZE - 1);
        let lo = (1.0 - frac) * lower[i1] + frac * lower[i2];
        let hi = (1.0 - frac) * higher[i1] + frac * higher[i2];
        let out = (1.0 - mix) * lo + mix * hi;
        // The browser's phase increment is a float32: frequency times a float32 rate scale.
        let incr = f64::from(freq * RATE_SCALE);
        self.phase += incr;
        self.phase -= (self.phase / TABLE_SIZE as f64).floor() * TABLE_SIZE as f64;
        out
    }
}

/// Builds every table of one shape.
pub fn warm(wave: Wave) {
    let l = ladder(wave);
    for r in 0..RANGES {
        let _ = l.table(r);
    }
}

/// Builds every table of every shape up front. Called off the audio thread by the engine so the
/// first chime does not pay for it in the callback.
pub fn warm_up() {
    for w in [Wave::Sine, Wave::Square, Wave::Sawtooth, Wave::Triangle] {
        let l = ladder(w);
        for r in 0..RANGES {
            let _ = l.table(r);
        }
    }
}
