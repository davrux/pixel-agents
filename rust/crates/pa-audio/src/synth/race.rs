//! The engine and tyre sound of a kart (`raceSound.ts`'s `EngineSound`), SCENE-53.
//!
//! A sawtooth at the engine's note plus a square an octave down at half level, summed into a gain
//! that starts silent, and a second of looping white noise through a 1400 Hz band-pass into a
//! skid gain that starts silent. `update(speed, top, sliding)` ramps the pitch and the two gains
//! over 60 and 50 ms; `stop()` silences and forgets everything.
//!
//! [`RaceSound`] is a pure state machine over a sample clock, so it runs both inside the audio
//! callback and offline against the browser's render. Nothing in it allocates after `new`, and
//! `new` does the allocation (the noise buffer, the wavetables) on the caller's thread.
//!
//! Ported from `native/crates/pa-audio/src/synth/race.rs`.

use super::automation::Param;
use super::biquad::Biquad;
use super::wave::{Oscillator, Wave};
use super::{Mulberry32, RATE};

/// How loud, relative to the master volume.
pub const ENGINE_VOL: f32 = 0.05;
/// How loud the tyres are, relative to the master volume.
pub const SKID_VOL: f32 = 0.05;
/// Engine note at a standstill, Hz.
pub const IDLE_HZ: f32 = 58.0;
/// Engine note at top speed, Hz.
pub const FLAT_HZ: f32 = 190.0;
/// Ramp length of the pitch and the engine gain, seconds.
const RAMP_S: f64 = 0.06;
/// Ramp length of the skid gain, seconds.
const SKID_RAMP_S: f64 = 0.05;
/// Events a parameter may hold at once: a ramp of 60 ms, updated per frame, keeps about four.
const EVENTS: usize = 64;

/// The car you are driving, as a sound.
pub struct RaceSound {
    running: bool,
    /// Samples rendered since construction: the time `update` schedules against.
    frame: u64,
    saw: Oscillator,
    sub: Oscillator,
    saw_hz: Param,
    sub_hz: Param,
    gain: Param,
    skid: Param,
    noise: Vec<f32>,
    noise_pos: usize,
    band: Biquad,
    seed: Mulberry32,
}

impl RaceSound {
    /// Creates the voice, silent, with an entropy-seeded noise source.
    pub fn new() -> Self {
        Self::with_seed(Mulberry32::from_entropy())
    }

    /// Creates the voice with a given noise generator (the oracle test's).
    pub fn with_seed(seed: Mulberry32) -> Self {
        // Every wavetable the voice can read, built now rather than in the audio callback.
        super::wave::warm(Wave::Sawtooth);
        super::wave::warm(Wave::Square);
        Self {
            running: false,
            frame: 0,
            saw: Oscillator::new(Wave::Sawtooth),
            sub: Oscillator::new(Wave::Square),
            saw_hz: Param::new(IDLE_HZ, EVENTS),
            sub_hz: Param::new(IDLE_HZ / 2.0, EVENTS),
            gain: Param::new(1.0, EVENTS),
            skid: Param::new(1.0, EVENTS),
            noise: vec![0.0; RATE as usize],
            noise_pos: 0,
            band: Biquad::default(),
            seed,
        }
    }

    fn now(&self) -> f64 {
        self.frame as f64 / f64::from(RATE)
    }

    /// Whether the engine is sounding (`EngineSound.running`).
    pub fn running(&self) -> bool {
        self.running
    }

    /// Starts the engine. A second call while running does nothing.
    pub fn start(&mut self) {
        if self.running {
            return;
        }
        let t = self.now();
        // In place: `start` runs on the audio thread, where nothing may be allocated or freed.
        self.saw = Oscillator::new(Wave::Sawtooth);
        self.sub = Oscillator::new(Wave::Square);
        self.saw_hz.reset(IDLE_HZ);
        self.sub_hz.reset(IDLE_HZ / 2.0);
        self.gain.reset(1.0);
        self.skid.reset(1.0);
        self.saw_hz.set_value_at(t, IDLE_HZ);
        self.sub_hz.set_value_at(t, IDLE_HZ / 2.0);
        self.gain.set_value_at(t, 0.0);
        self.skid.set_value_at(t, 0.0);
        // Tyres: white noise through a band-pass, silent until something slides.
        for v in &mut self.noise {
            *v = (self.seed.next_f64() * 2.0 - 1.0) as f32;
        }
        self.noise_pos = 0;
        self.band = Biquad::bandpass(1400.0, 0.8, f64::from(RATE));
        self.running = true;
    }

    /// Follows the car. `speed` is px/s, `top` its maximum, `volume` the master volume (0 when
    /// sound is off). Ramped rather than set: a frequency that jumps every patch is a machine gun.
    pub fn update(&mut self, speed: f32, top: f32, sliding: bool, volume: f32) {
        if !self.running {
            return;
        }
        let t = self.now();
        let rev = (speed / top.max(1.0)).clamp(0.0, 1.0);
        let rev = if rev.is_nan() { 0.0 } else { rev };
        let hz = IDLE_HZ + (FLAT_HZ - IDLE_HZ) * rev;
        self.saw_hz.linear_ramp_to(t + RAMP_S, hz);
        self.sub_hz.linear_ramp_to(t + RAMP_S, hz / 2.0);
        // Quieter at a standstill, so a car waiting on the grid does not drone.
        self.gain
            .linear_ramp_to(t + RAMP_S, ENGINE_VOL * volume * (0.45 + 0.55 * rev));
        self.skid
            .linear_ramp_to(t + SKID_RAMP_S, if sliding { SKID_VOL * volume } else { 0.0 });
    }

    /// Silence, and forget the nodes. Safe to call when not running.
    pub fn stop(&mut self) {
        self.running = false;
    }

    /// Adds `out.len()` samples of the voice into `out` and advances the clock. A stopped voice
    /// adds nothing (and does not advance, as a destroyed node graph has no clock of its own: the
    /// next `start` schedules against the time the voice left off).
    pub fn render_add(&mut self, out: &mut [f32]) {
        if !self.running {
            return;
        }
        for slot in out.iter_mut() {
            let t = self.now();
            let saw = self.saw.next(self.saw_hz.value_at(t));
            let sub = self.sub.next(self.sub_hz.value_at(t));
            let body = (saw + 0.5 * sub) * self.gain.value_at(t);
            let n = self.noise[self.noise_pos];
            self.noise_pos += 1;
            if self.noise_pos == self.noise.len() {
                self.noise_pos = 0;
            }
            let tyres = self.band.process(n) * self.skid.value_at(t);
            *slot += body + tyres;
            self.frame += 1;
        }
    }
}

impl Default for RaceSound {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for RaceSound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RaceSound")
            .field("running", &self.running)
            .field("frame", &self.frame)
            .finish()
    }
}
