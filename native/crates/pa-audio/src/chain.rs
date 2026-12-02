//! The capture chain (MUMBLE-27, MUMBLE-31): APM (echo cancellation, noise suppression) -> optional
//! DeepFilterNet3 -> gain (0..20x) -> limiter -> out, with the level meter tapped after the gain
//! and before the limiter, which is where `micGraph.ts` taps its analyser.
//!
//! [`ChainProcessor`] is the real-time-free core: 10 ms of 48 kHz mono in, 10 ms out, no device
//! involved. The engine's DSP thread runs it; the echo test and the oracle tests run it directly.

use crate::apm::{self, FRAME};
use crate::{Apm, ApmBackend, AudioError, NoiseFilter};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Ceiling for the input gain: the official Mumble client's 20x (+26 dB).
pub const MAX_MIC_GAIN: f32 = 20.0;
/// Default input gain (`MV:82`).
pub const DEFAULT_MIC_GAIN: f32 = 4.0;
/// Samples in the meter's window: the analyser's `fftSize`.
const METER_WINDOW: usize = 512;
/// The meter updates every 50 ms: five 10 ms frames.
const METER_FRAMES: usize = 5;

/// Clamps an input gain to 0..=20 (`clampMicGain`); a non-finite value is unity.
pub fn clamp_mic_gain(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_MIC_GAIN)
    } else {
        1.0
    }
}

/// The level meter's mapping of an RMS value to 0..1: -60 dB is 0, -10 dB is 1, linear in dB
/// between (`micGraph.ts`). An RMS of 0 is treated as 1e-7 (-140 dB), as the TS does.
pub fn level_from_rms(rms: f32) -> f32 {
    let db = 20.0 * (if rms > 0.0 { rms } else { 1e-7 }).log10();
    ((db + 60.0) / 50.0).clamp(0.0, 1.0)
}

/// State shared between the chain's control handle and its processor.
pub(crate) struct ChainShared {
    gain: AtomicU32,
    filter: AtomicU8,
    level: AtomicU32,
    rms: AtomicU32,
    /// Frames processed (the health check and the tests read it).
    pub(crate) frames: std::sync::atomic::AtomicU64,
    /// A DeepFilterNet3 model file (the bundle's `DeepFilterNet3_onnx.tar.gz`).
    model: Mutex<Option<std::path::PathBuf>>,
    /// The last reason the neural filter could not run, for the "Noise filter unavailable" note.
    filter_error: Mutex<Option<String>>,
    /// Whether the neural filter is the one in the chain right now.
    filter_active: AtomicBool,
    /// The filter actually in the chain (what was asked for, unless it fell back).
    active: AtomicU8,
    /// A fallback happened that nobody has been told about yet.
    error_pending: AtomicBool,
}

impl ChainShared {
    pub(crate) fn new() -> Self {
        Self {
            gain: AtomicU32::new(DEFAULT_MIC_GAIN.to_bits()),
            filter: AtomicU8::new(NoiseFilter::Standard as u8),
            level: AtomicU32::new(0f32.to_bits()),
            rms: AtomicU32::new(0f32.to_bits()),
            frames: std::sync::atomic::AtomicU64::new(0),
            model: Mutex::new(None),
            filter_error: Mutex::new(None),
            filter_active: AtomicBool::new(false),
            active: AtomicU8::new(NoiseFilter::Standard as u8),
            error_pending: AtomicBool::new(false),
        }
    }
}

/// Controls of the capture chain. Cheap to clone.
#[derive(Clone)]
pub struct CaptureChain {
    pub(crate) shared: Arc<ChainShared>,
}

impl CaptureChain {
    pub(crate) fn from_shared(shared: Arc<ChainShared>) -> Self {
        Self { shared }
    }

    /// Linear gain 0..20 (a non-finite value is unity).
    pub fn set_gain(&self, gain: f32) {
        self.shared
            .gain
            .store(clamp_mic_gain(gain).to_bits(), Ordering::Relaxed);
    }

    /// The current gain.
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.shared.gain.load(Ordering::Relaxed))
    }

    /// Selects the noise filter. `DeepFilter` runs as `Standard` (with the reason in
    /// [`Self::filter_error`]) when the neural filter cannot be built; the request itself stays
    /// what the user asked for, as `pa-mb-denoise` does in the TS, so a checkbox bound to
    /// [`Self::noise_filter`] stays checked after a failure and [`Self::active_noise_filter`] says
    /// what is really running. Asking again (a different filter, then this one) tries again.
    pub fn set_noise_filter(&self, f: NoiseFilter) {
        self.shared.filter.store(f as u8, Ordering::Relaxed);
    }

    /// The requested noise filter.
    pub fn noise_filter(&self) -> NoiseFilter {
        NoiseFilter::from_u8(self.shared.filter.load(Ordering::Relaxed))
    }

    /// The noise filter in the chain right now: the request, unless it fell back.
    pub fn active_noise_filter(&self) -> NoiseFilter {
        NoiseFilter::from_u8(self.shared.active.load(Ordering::Relaxed))
    }

    /// Latest input level 0..1 (meter, updated every 50 ms of audio).
    pub fn level(&self) -> f32 {
        f32::from_bits(self.shared.level.load(Ordering::Relaxed))
    }

    /// Latest RMS over the meter's window, linear.
    pub fn rms(&self) -> f32 {
        f32::from_bits(self.shared.rms.load(Ordering::Relaxed))
    }

    /// Where the DeepFilterNet3 model archive is (the bundle's `deepfilter/` directory); without
    /// one the neural filter is unavailable and the checkbox is disabled (MUMBLE-31).
    pub fn set_deepfilter_model(&self, path: Option<std::path::PathBuf>) {
        if let Ok(mut m) = self.shared.model.lock() {
            *m = path;
        }
    }

    /// Whether this build and bundle can run the neural filter at all.
    pub fn deepfilter_available(&self) -> bool {
        cfg!(feature = "dfn3")
            && self
                .shared
                .model
                .lock()
                .ok()
                .and_then(|m| m.clone())
                .is_some_and(|p| p.is_file())
    }

    /// The reason the neural filter is not in the chain although it was asked for, if that is so.
    pub fn filter_error(&self) -> Option<String> {
        self.shared.filter_error.lock().ok().and_then(|e| e.clone())
    }

    /// Whether the neural filter is the one running.
    pub fn filter_active(&self) -> bool {
        self.shared.filter_active.load(Ordering::Relaxed)
    }
}

impl NoiseFilter {
    pub(crate) fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::DeepFilter,
            2 => Self::Off,
            _ => Self::Standard,
        }
    }
}

// ------------------------------------------------------------------------------------ limiter

/// `DynamicsCompressorNode` with the settings `micGraph.ts` gives it: threshold -6 dBFS, hard
/// knee, ratio 20, attack 3 ms, release 250 ms, and the node's 6 ms look-ahead and automatic
/// make-up gain (`(1 / full-scale gain)^0.6`, +3.4 dB for these settings).
///
/// A feed-forward compressor shaped after measurements of Chromium's node, not a port of it
/// (DEV-AUDIO-2, measured in `tests/limiter_oracle.rs`): the gain reduction is held in dB, rises
/// with the attack time constant and comes back with a time constant of one fifth of the release
/// time. Chromium's release is adaptive; recorded in the browser, a 17 dB reduction is gone within
/// about 150 ms at these settings, where a plain exponential on the linear gain with the full
/// release time as its constant (this limiter's first version) took over a second and kept quiet
/// speech 16 dB down after a loud syllable.
pub struct Limiter {
    threshold_db: f32,
    /// `1 - 1/ratio`: how much of the excess over the threshold is taken off.
    reduction_per_db: f32,
    makeup: f32,
    attack: f32,
    release: f32,
    /// Decay per sample of the peak detector.
    env_decay: f32,
    /// Current gain reduction, dB (>= 0).
    reduction_db: f32,
    /// Peak envelope of the detector: instant attack, short decay.
    env: f32,
    delay: Vec<f32>,
    pos: usize,
}

/// Look-ahead of the limiter in samples (6 ms at 48 kHz).
pub const LIMITER_DELAY: usize = 288;

impl Default for Limiter {
    fn default() -> Self {
        Self::new()
    }
}

impl Limiter {
    /// A limiter with `micGraph.ts`'s settings at 48 kHz.
    pub fn new() -> Self {
        let threshold_db = -6.0f32;
        let ratio = 20.0f32;
        // Output level of a full-scale input, dB: the knee-less curve above the threshold.
        let full_db = threshold_db + (0.0 - threshold_db) / ratio;
        let full_gain = 10f32.powf(full_db / 20.0);
        let makeup = (1.0 / full_gain).powf(0.6);
        let coef = |seconds: f32| (-1.0 / (seconds * 48_000.0)).exp();
        Self {
            threshold_db,
            reduction_per_db: 1.0 - 1.0 / ratio,
            makeup,
            attack: coef(0.0015),
            release: coef(0.250 / 5.0),
            env_decay: coef(0.010),
            reduction_db: 0.0,
            env: 0.0,
            delay: vec![0.0; LIMITER_DELAY],
            pos: 0,
        }
    }

    /// The make-up gain applied (linear).
    pub fn makeup(&self) -> f32 {
        self.makeup
    }

    /// Processes a block in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        for s in buf.iter_mut() {
            let x = *s;
            // Peak envelope: up at once, down over 10 ms (a voice's period is 5-12 ms).
            self.env = x.abs().max(self.env * self.env_decay);
            let env_db = 20.0 * self.env.max(1e-9).log10();
            let target = ((env_db - self.threshold_db) * self.reduction_per_db).max(0.0);
            let c = if target > self.reduction_db {
                self.attack
            } else {
                self.release
            };
            self.reduction_db = target + (self.reduction_db - target) * c;
            let gain = 10f32.powf(-self.reduction_db / 20.0);
            // The detector sees the signal now; the audio leaves 6 ms later.
            let delayed = self.delay[self.pos];
            self.delay[self.pos] = x;
            self.pos = (self.pos + 1) % self.delay.len();
            *s = (delayed * gain * self.makeup).clamp(-1.0, 1.0);
        }
    }
}

// ------------------------------------------------------------------------------------ processor

/// The capture chain for one stream of 10 ms frames.
pub struct ChainProcessor {
    apm: Box<dyn Apm>,
    shared: Arc<ChainShared>,
    #[cfg(feature = "dfn3")]
    df: Option<crate::dfn3::DeepFilter>,
    /// Which filter is actually in the chain.
    active_filter: NoiseFilter,
    /// The request the chain last acted on (so a request that fell back is not retried every
    /// frame, and is retried when it is made again).
    last_request: NoiseFilter,
    gain: f32,
    limiter: Limiter,
    meter: [f32; METER_WINDOW],
    meter_pos: usize,
    meter_frames: usize,
}

impl ChainProcessor {
    pub(crate) fn new(shared: Arc<ChainShared>, backend: ApmBackend) -> Result<Self, AudioError> {
        let gain = f32::from_bits(shared.gain.load(Ordering::Relaxed));
        Ok(Self {
            apm: apm::new_apm(backend)?,
            shared,
            #[cfg(feature = "dfn3")]
            df: None,
            active_filter: NoiseFilter::Standard,
            last_request: NoiseFilter::Standard,
            gain,
            limiter: Limiter::new(),
            meter: [0.0; METER_WINDOW],
            meter_pos: 0,
            meter_frames: 0,
        })
    }

    /// A standalone chain (tests, tools).
    pub fn standalone(backend: ApmBackend) -> Result<(Self, CaptureChain), AudioError> {
        let shared = Arc::new(ChainShared::new());
        Ok((
            Self::new(shared.clone(), backend)?,
            CaptureChain::from_shared(shared),
        ))
    }

    /// The reason the neural filter fell back, once, if it did since the last call.
    pub fn take_filter_error(&mut self) -> Option<String> {
        if !self.shared.error_pending.swap(false, Ordering::Acquire) {
            return None;
        }
        self.shared.filter_error.lock().ok().and_then(|e| e.clone())
    }

    /// The far end: 10 ms of what the speakers play.
    pub fn process_reverse(&mut self, far: &[f32]) {
        self.apm.process_reverse(far);
    }

    fn apply_filter_choice(&mut self) {
        let want = NoiseFilter::from_u8(self.shared.filter.load(Ordering::Relaxed));
        if want == self.last_request {
            return;
        }
        self.last_request = want;
        let mut now = want;
        if want == NoiseFilter::DeepFilter {
            match self.build_deepfilter() {
                Ok(()) => {
                    if let Ok(mut e) = self.shared.filter_error.lock() {
                        *e = None;
                    }
                }
                Err(reason) => {
                    // The mic keeps working without the filter, and with the standard suppression
                    // back on, as in the TS.
                    if let Ok(mut e) = self.shared.filter_error.lock() {
                        *e = Some(reason);
                    }
                    self.shared.error_pending.store(true, Ordering::Release);
                    now = NoiseFilter::Standard;
                }
            }
        }
        // The browser's own suppression is off while the neural filter runs, and off for `Off`.
        self.apm.set_noise_suppression(now == NoiseFilter::Standard);
        #[cfg(feature = "dfn3")]
        if now != NoiseFilter::DeepFilter {
            self.df = None;
        }
        self.shared
            .filter_active
            .store(now == NoiseFilter::DeepFilter, Ordering::Relaxed);
        self.active_filter = now;
        self.shared.active.store(now as u8, Ordering::Relaxed);
        // The request is left alone: a fallback is not a new request (`last_request` is what
        // keeps it from being retried every frame).
    }

    #[cfg(feature = "dfn3")]
    fn build_deepfilter(&mut self) -> Result<(), String> {
        let path = self
            .shared
            .model
            .lock()
            .ok()
            .and_then(|m| m.clone())
            .ok_or_else(|| "the model is not in this build".to_string())?;
        self.df =
            Some(crate::dfn3::DeepFilter::from_archive(&path, 100.0).map_err(|e| e.to_string())?);
        Ok(())
    }

    #[cfg(not(feature = "dfn3"))]
    fn build_deepfilter(&mut self) -> Result<(), String> {
        Err("this build has no neural noise filter".to_string())
    }

    /// Processes 10 ms (480 samples) in place: APM, filter, gain, limiter; updates the meter.
    pub fn process_capture(&mut self, frame: &mut [f32]) {
        if frame.len() != FRAME {
            return;
        }
        self.apply_filter_choice();
        self.apm.process_capture(frame);
        #[cfg(feature = "dfn3")]
        if self.active_filter == NoiseFilter::DeepFilter {
            match self.df.as_mut() {
                Some(df) => {
                    if df.process_frame(frame).is_err() {
                        // A filter that quietly stops is worse than silence (deepFilter.ts).
                        frame.fill(0.0);
                    }
                }
                None => frame.fill(0.0),
            }
        }
        // Gain, ramped across the frame so a slider drag does not click.
        let target = f32::from_bits(self.shared.gain.load(Ordering::Relaxed));
        let step = (target - self.gain) / FRAME as f32;
        let mut g = self.gain;
        for s in frame.iter_mut() {
            g += step;
            *s *= g;
        }
        self.gain = target;
        // Meter tap: post-gain, pre-limiter.
        for &s in frame.iter() {
            self.meter[self.meter_pos] = s;
            self.meter_pos = (self.meter_pos + 1) % METER_WINDOW;
        }
        self.meter_frames += 1;
        if self.meter_frames >= METER_FRAMES {
            self.meter_frames = 0;
            let sum: f32 = self.meter.iter().map(|v| v * v).sum();
            let rms = (sum / METER_WINDOW as f32).sqrt();
            self.shared.rms.store(rms.to_bits(), Ordering::Relaxed);
            self.shared
                .level
                .store(level_from_rms(rms).to_bits(), Ordering::Relaxed);
        }
        self.limiter.process(frame);
        self.shared.frames.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_27_gain_is_clamped_to_zero_to_twenty() {
        assert_eq!(clamp_mic_gain(-3.0), 0.0);
        assert_eq!(clamp_mic_gain(25.0), 20.0);
        assert_eq!(clamp_mic_gain(f32::NAN), 1.0);
        assert_eq!(clamp_mic_gain(f32::INFINITY), 1.0);
        assert_eq!(clamp_mic_gain(4.0), 4.0);
    }

    #[test]
    fn mumble_28_level_maps_minus_60_to_0_and_minus_10_to_1() {
        assert_eq!(level_from_rms(0.0), 0.0);
        assert!((level_from_rms(10f32.powf(-60.0 / 20.0))).abs() < 1e-6);
        assert!((level_from_rms(10f32.powf(-10.0 / 20.0)) - 1.0).abs() < 1e-6);
        assert!((level_from_rms(10f32.powf(-35.0 / 20.0)) - 0.5).abs() < 1e-5);
        assert_eq!(level_from_rms(1.0), 1.0);
    }

    #[test]
    fn limiter_never_clips_a_boosted_signal() {
        let mut l = Limiter::new();
        let mut buf: Vec<f32> = (0..48_000)
            .map(|i| 20.0 * (i as f32 * 0.05).sin())
            .collect();
        l.process(&mut buf);
        assert!(buf.iter().all(|v| v.abs() <= 1.0));
        // After the attack settles it holds near the compressed full-scale level.
        let tail = buf[40_000..].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(tail < 0.99 && tail > 0.5, "{tail}");
    }

    #[test]
    fn limiter_makeup_is_the_browsers_3_4_db() {
        let db = 20.0 * Limiter::new().makeup().log10();
        assert!((db - 3.39).abs() < 0.05, "{db}");
    }

    #[test]
    fn mumble_27_meter_follows_the_signal_after_the_gain() {
        let (mut p, chain) = ChainProcessor::standalone(ApmBackend::Sonora).unwrap();
        chain.set_gain(4.0);
        chain.set_noise_filter(NoiseFilter::Off);
        let mut t = 0usize;
        // 0.05 amplitude tone * 4 = 0.2 -> rms 0.141 (-17 dB) -> level 0.86.
        for _ in 0..40 {
            let mut f = [0f32; FRAME];
            for s in f.iter_mut() {
                *s = 0.05 * (2.0 * std::f32::consts::PI * 400.0 * t as f32 / 48_000.0).sin();
                t += 1;
            }
            p.process_capture(&mut f);
        }
        let level = chain.level();
        assert!(level > 0.5 && level < 1.0, "{level}");
        assert!(chain.rms() > 0.05);
    }
}
