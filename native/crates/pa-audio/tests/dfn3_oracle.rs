//! MUMBLE-31: DeepFilterNet3 against the runtime the Electron client ships. The fixture is
//! `df_bg.wasm` (built from upstream libDF at the pinned commit) run under Node on a synthetic
//! noisy-speech signal (`native/oracle/pa-audio/gen.sh dfn3`); the Rust port must stay within 40 dB
//! SNR of its output, i.e. the difference must be at least 40 dB below the filter's own output.
#![cfg(feature = "dfn3")]

use pa_audio::dfn3::DeepFilter;
use std::path::PathBuf;
use std::time::Instant;

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model() -> PathBuf {
    let p = manifest().join("../../../client/public/deepfilter/DeepFilterNet3_onnx.tar.gz");
    assert!(
        p.is_file(),
        "the model archive is not at {}: run `pnpm vendor:deepfilter`",
        p.display()
    );
    p
}

fn load(name: &str) -> Vec<f32> {
    let bytes = std::fs::read(manifest().join("fixtures/dfn3").join(name)).unwrap();
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>()
}

fn run(df: &mut DeepFilter, input: &[f32]) -> Vec<f32> {
    let mut out = input.to_vec();
    for chunk in out.as_chunks_mut::<480>().0 {
        df.process_frame(chunk).unwrap();
    }
    out
}

#[test]
fn mumble_31_output_is_within_40_db_snr_of_the_wasm_runtime() {
    let input = load("input.f32");
    let want = load("output_wasm.f32");
    assert_eq!(input.len(), want.len());
    let t0 = Instant::now();
    let mut df = DeepFilter::from_archive(&model(), 100.0).unwrap();
    println!("model built in {:?}", t0.elapsed());
    let t1 = Instant::now();
    let got = run(&mut df, &input);
    let per_frame = t1.elapsed() / (input.len() / 480) as u32;
    println!("{per_frame:?} per 10 ms frame");
    let err: Vec<f32> = got.iter().zip(&want).map(|(a, b)| a - b).collect();
    let snr = 10.0 * (energy(&want) / energy(&err)).log10();
    println!("SNR against df_bg.wasm over the whole fixture: {snr:.1} dB");
    // Per stretch, so a branch that is wrong in a short passage cannot hide in the total.
    for (name, from, to) in [
        ("noisy speech", 0.5, 2.0),
        ("noise only", 2.2, 3.5),
        ("noisy speech, louder", 4.7, 6.0),
    ] {
        let r = (from * 48_000.0) as usize..(to * 48_000.0) as usize;
        let s = 10.0 * (energy(&want[r.clone()]) / energy(&err[r.clone()]).max(1e-30)).log10();
        println!("  {name}: {s:.1} dB");
        assert!(s >= 40.0, "{name}: {s:.1} dB");
    }
    assert!(snr >= 40.0, "SNR {snr:.1} dB");
    // And it did something: the noise-only stretch is attenuated by a lot, as in the original.
    let r = (2.2 * 48_000.0) as usize..(3.5 * 48_000.0) as usize;
    let drop = 10.0 * (energy(&input[r.clone()]) / energy(&got[r])).log10();
    assert!(drop > 25.0, "noise only dropped by {drop:.1} dB");
}

#[test]
fn mumble_31_the_filter_keeps_up_with_real_time() {
    let mut df = DeepFilter::from_archive(&model(), 100.0).unwrap();
    let input = load("input.f32");
    // Warm up, then time a second of audio: it must cost less than the second it represents. (A
    // debug build with the other tests running beside it is the pessimistic case; a release build
    // measures well under a third of that.)
    let mut chunk = input[..480].to_vec();
    for _ in 0..20 {
        df.process_frame(&mut chunk).unwrap();
    }
    let t = Instant::now();
    for i in 0..100 {
        let mut c = input[i * 480..(i + 1) * 480].to_vec();
        df.process_frame(&mut c).unwrap();
    }
    let used = t.elapsed();
    println!("100 frames (1 s of audio) in {used:?}");
    assert!(used.as_millis() < 1000, "{used:?}");
}

#[test]
fn mumble_31_a_wrong_sized_frame_is_an_error() {
    let mut df = DeepFilter::from_archive(&model(), 100.0).unwrap();
    assert!(df.process_frame(&mut [0.0; 100]).is_err());
}

/// The capture chain switches to the neural filter and back, and a missing or broken model leaves
/// the microphone working with the standard suppression and says why (MUMBLE-31).
mod chain {
    use super::*;
    use pa_audio::{ApmBackend, ChainProcessor, NoiseFilter};

    fn noise(n: usize) -> Vec<f32> {
        let mut s = 1u32;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                0.02 * ((s >> 8) as f32 / 8_388_608.0 - 1.0)
            })
            .collect()
    }

    fn rms_db(x: &[f32]) -> f64 {
        10.0 * (energy(x) / x.len() as f64).max(1e-30).log10()
    }

    #[test]
    fn mumble_31_the_chain_runs_the_neural_filter_when_asked() {
        let (mut p, chain) = ChainProcessor::standalone(ApmBackend::Sonora).unwrap();
        chain.set_gain(1.0);
        assert!(!chain.deepfilter_available(), "no model configured yet");
        chain.set_deepfilter_model(Some(model()));
        assert!(chain.deepfilter_available());
        chain.set_noise_filter(NoiseFilter::DeepFilter);
        let input = noise(48_000 * 3);
        let mut out = input.clone();
        for f in out.as_chunks_mut::<480>().0 {
            p.process_capture(f);
        }
        assert!(chain.filter_active(), "{:?}", chain.filter_error());
        assert_eq!(chain.filter_error(), None);
        // Steady noise is what the filter removes; by the last second it is far below the input.
        let tail = 48_000 * 2..48_000 * 3;
        assert!(rms_db(&out[tail.clone()]) < rms_db(&input[tail]) - 20.0);
        // Back to the standard suppression: the neural filter is let go.
        chain.set_noise_filter(NoiseFilter::Standard);
        let mut f = [0.01f32; 480];
        p.process_capture(&mut f);
        assert!(!chain.filter_active());
    }

    #[test]
    fn mumble_31_a_broken_model_falls_back_and_says_why() {
        let (mut p, chain) = ChainProcessor::standalone(ApmBackend::Sonora).unwrap();
        let dir = std::env::temp_dir().join(format!("pa-audio-df-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("not-a-model.tar.gz");
        std::fs::write(&bad, b"definitely not gzip").unwrap();
        chain.set_deepfilter_model(Some(bad));
        chain.set_noise_filter(NoiseFilter::DeepFilter);
        let mut f = [0.05f32; 480];
        p.process_capture(&mut f);
        assert!(!chain.filter_active());
        let why = chain.filter_error().expect("a reason");
        assert!(why.contains("DeepFilterNet3"), "{why}");
        assert_eq!(
            p.take_filter_error().as_deref(),
            Some(why.as_str()),
            "reported once"
        );
        assert_eq!(p.take_filter_error(), None);
        // The mic keeps working on the standard suppression, and the request stays what the user
        // asked for (the checkbox does not uncheck itself, as `pa-mb-denoise` does not).
        assert_eq!(chain.noise_filter(), NoiseFilter::DeepFilter);
        assert_eq!(chain.active_noise_filter(), NoiseFilter::Standard);
        // Frames after the failure do not retry the load every time.
        for _ in 0..5 {
            p.process_capture(&mut [0.05f32; 480]);
        }
        assert_eq!(p.take_filter_error(), None, "not retried every frame");
        assert!(f.iter().all(|v| v.is_finite()));
        let _ = std::fs::remove_dir_all(dir);

        // No model at all: the checkbox would be disabled, and asking anyway fails the same way.
        let (mut p2, chain2) = ChainProcessor::standalone(ApmBackend::Sonora).unwrap();
        chain2.set_noise_filter(NoiseFilter::DeepFilter);
        p2.process_capture(&mut [0.05f32; 480]);
        assert!(chain2.filter_error().is_some());
        assert!(!chain2.deepfilter_available());
    }
}
