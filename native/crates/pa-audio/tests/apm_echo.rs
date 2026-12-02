//! Gate S8: the echo canceller and noise suppression, measured. A synthetic far end with a 40 ms
//! echo path must be cancelled by at least 20 dB (ERLE) and the noise suppressor must lower a noise
//! fixture by at least 10 dB. Both APM backends run the same test; the numbers are printed
//! (`cargo test -p pa-audio --test apm_echo -- --nocapture`) and recorded in `native/docs/OPEN.md`.
//! Nothing is tuned: a backend that misses is not the default, whatever the reason.

use pa_audio::apm::{FRAME, SonoraApm};
use pa_audio::{Apm, ApmBackend};

/// Deterministic noise in [-1, 1).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f32 / (1u64 << 31) as f32) * 2.0 - 1.0
    }
}

/// Speech-like far end: low-passed noise with a syllable-rate envelope and pauses, about -23 dBFS.
fn far_end(seconds: usize, seed: u64) -> Vec<f32> {
    let mut rng = Lcg(seed);
    let n = seconds * 48_000;
    let mut lp1 = 0f32;
    let mut lp2 = 0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            lp1 += 0.25 * (rng.next() - lp1);
            lp2 += 0.05 * (lp1 - lp2);
            // 3.7 Hz syllables, a pause every ~1.5 s.
            let syl = 0.5 + 0.5 * (2.0 * std::f32::consts::PI * 3.7 * t).sin();
            let gate = if (t % 1.6) < 1.25 { 1.0 } else { 0.05 };
            0.5 * (lp1 * 0.4 + lp2 * 1.6) * syl * gate
        })
        .collect()
}

/// The echo path: a 40 ms delay with a short tail (a room's first reflections).
fn echo(far: &[f32], delay_ms: usize, gain: f32) -> Vec<f32> {
    let d = delay_ms * 48;
    (0..far.len())
        .map(|i| {
            let tap = |k: usize, g: f32| if i >= d + k { g * far[i - d - k] } else { 0.0 };
            gain * (tap(0, 1.0) + tap(48, 0.35) + tap(144, 0.15))
        })
        .collect()
}

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len() as f64
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.log10()
}

/// ERLE over the last `tail_s` seconds of a run.
fn erle(apm: &mut dyn Apm, seconds: usize, tail_s: usize) -> f64 {
    let far = far_end(seconds, 1);
    let near = echo(&far, 40, 0.6);
    let mut out = near.clone();
    for k in 0..far.len() / FRAME {
        let r = k * FRAME..(k + 1) * FRAME;
        apm.process_reverse(&far[r.clone()]);
        apm.process_capture(&mut out[r]);
    }
    let from = (seconds - tail_s) * 48_000;
    db(energy(&near[from..]) / energy(&out[from..]))
}

fn run_erle(mk: impl Fn() -> Box<dyn Apm>, name: &str) -> f64 {
    // Noise suppression off: the echo canceller on its own.
    let mut a = mk();
    a.set_noise_suppression(false);
    let e = erle(a.as_mut(), 20, 5);
    println!("S8 ERLE {name}: {e:.1} dB (40 ms echo path, last 5 s of 20 s)");
    e
}

fn run_ns(mk: impl Fn() -> Box<dyn Apm>, name: &str) -> f64 {
    let mut a = mk();
    a.set_noise_suppression(true);
    // A noise fixture: broadband noise at about -40 dBFS, three seconds to settle, then measured.
    let mut rng = Lcg(7);
    let noise: Vec<f32> = (0..8 * 48_000).map(|_| 0.0175 * rng.next()).collect();
    let mut out = noise.clone();
    for k in 0..noise.len() / FRAME {
        let r = k * FRAME..(k + 1) * FRAME;
        a.process_reverse(&[0.0; FRAME]);
        a.process_capture(&mut out[r]);
    }
    let from = 4 * 48_000;
    let drop = db(energy(&noise[from..]) / energy(&out[from..]));
    println!("S8 NS {name}: {drop:.1} dB");
    drop
}

fn sonora() -> Box<dyn Apm> {
    Box::new(SonoraApm::new(true))
}

#[test]
fn s8_sonora_cancels_a_40_ms_echo_by_20_db() {
    let e = run_erle(sonora, "sonora");
    assert!(e >= 20.0, "ERLE {e:.1} dB");
}

#[test]
fn s8_sonora_lowers_noise_by_10_db() {
    let n = run_ns(sonora, "sonora");
    assert!(n >= 10.0, "NS {n:.1} dB");
}

/// An ERLE figure means nothing from a processor that mutes everything, so: with a quiet far end
/// and a talker at the microphone, the talker comes through at close to full level.
fn near_end_kept(mut a: Box<dyn Apm>, name: &str) -> f64 {
    a.set_noise_suppression(false);
    let near = far_end(10, 99);
    let mut out = near.clone();
    for k in 0..near.len() / FRAME {
        let r = k * FRAME..(k + 1) * FRAME;
        a.process_reverse(&[0.0; FRAME]);
        a.process_capture(&mut out[r]);
    }
    let from = 3 * 48_000;
    let kept = db(energy(&out[from..]) / energy(&near[from..]));
    println!("S8 near-end passes {name}: {kept:.1} dB");
    kept
}

#[test]
fn s8_the_near_end_talker_passes_when_nobody_else_is_speaking() {
    let kept = near_end_kept(Box::new(SonoraApm::new(false)), "sonora");
    assert!(kept > -3.0, "the talker lost {kept:.1} dB");
}

/// A backend whose S8 numbers have not been read is never the default, whatever the build links.
#[test]
fn s8_the_default_backend_is_the_measured_one() {
    let d = pa_audio::apm::default_backend();
    if pa_audio::apm::WEBRTC_S8_PASSED {
        assert_eq!(d == ApmBackend::Webrtc, cfg!(feature = "apm-webrtc"));
    } else {
        assert_eq!(
            d,
            ApmBackend::Sonora,
            "libwebrtc is unmeasured: not the default"
        );
    }
    assert_eq!(pa_audio::apm::new_apm(d).unwrap().backend(), d);
}

#[test]
fn s8_a_frame_of_the_wrong_size_is_ignored() {
    let mut a = SonoraApm::new(true);
    let mut x = vec![0.3f32; 100];
    a.process_capture(&mut x);
    assert!(x.iter().all(|v| *v == 0.3));
    a.process_reverse(&x);
    assert_eq!(a.backend(), ApmBackend::Sonora);
}

/// The libwebrtc backend, when the build links libwebrtc (feature `apm-webrtc`, which needs the
/// archive fetched by `native/scripts/fetch-webrtc.sh`). Not run in a default build.
#[cfg(feature = "apm-webrtc")]
mod webrtc {
    use super::*;

    fn mk() -> Box<dyn Apm> {
        pa_audio::apm::new_apm(ApmBackend::Webrtc).unwrap()
    }

    #[test]
    fn s8_webrtc_cancels_a_40_ms_echo_by_20_db() {
        assert!(run_erle(mk, "webrtc") >= 20.0);
    }

    #[test]
    fn s8_webrtc_lowers_noise_by_10_db() {
        assert!(run_ns(mk, "webrtc") >= 10.0);
    }

    #[test]
    fn s8_webrtc_near_end_talker_passes_when_nobody_else_is_speaking() {
        let kept = near_end_kept(mk(), "webrtc");
        assert!(kept > -3.0, "the talker lost {kept:.1} dB");
    }
}
