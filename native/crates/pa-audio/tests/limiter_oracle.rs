//! MUMBLE-27 / DEV-AUDIO-2: the microphone safety limiter against Chromium's DynamicsCompressorNode
//! with `micGraph.ts`'s settings, recorded by `native/oracle/pa-audio/gen.sh limiter`. The Rust
//! limiter is a feed-forward compressor, not a port of Chromium's (adaptive release); this test
//! states how close it is, instead of leaving "approximation" as an unmeasured word.
use pa_audio::chain::Limiter;
use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/limiter")
}

fn load(name: &str) -> Vec<f32> {
    std::fs::read(dir().join(name))
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}

fn run(input: &[f32]) -> Vec<f32> {
    let mut l = Limiter::new();
    let mut out = input.to_vec();
    // The chain calls it per 10 ms frame.
    for c in out.chunks_mut(480) {
        l.process(c);
    }
    out
}

fn scenario(name: &str) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let input = load(&format!("{name}_in.f32"));
    let theirs = load(&format!("{name}_out.f32"));
    let ours = run(&input);
    assert_eq!(theirs.len(), ours.len());
    (input, theirs, ours)
}

fn error_db(theirs: &[f32], ours: &[f32]) -> f64 {
    let e: f64 = ours
        .iter()
        .zip(theirs)
        .map(|(a, b)| f64::from(a - b).powi(2))
        .sum();
    let s: f64 = theirs.iter().map(|b| f64::from(*b).powi(2)).sum();
    10.0 * (e / s).log10()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0f32, |m, v| m.max(v.abs()))
}

/// The static curve and the attack: a level that is held, as the limiter works at each step.
#[test]
fn mumble_27_the_limiter_holds_levels_where_chromiums_does() {
    let (_, theirs, ours) = scenario("steps");
    let burst = (0.35 * 48_000.0) as usize;
    let stride = burst * 2;
    for k in 0..8 {
        let a = k * stride;
        // The last 100 ms of each burst: settled.
        let tail = a + burst - 4_800..a + burst;
        let (t, o) = (db(rms(&theirs[tail.clone()])), db(rms(&ours[tail])));
        println!("burst {k}: chromium {t:.2} dB, ours {o:.2} dB");
        assert!(
            (t - o).abs() < 0.3,
            "burst {k}: {t:.2} dB against {o:.2} dB"
        );
        // The first 50 ms after the look-ahead, attack included (the very first burst has the
        // node's own start-up in it and is left out).
        if k > 0 {
            let head = a + 288..a + 288 + 2_400;
            let (t, o) = (db(rms(&theirs[head.clone()])), db(rms(&ours[head])));
            assert!(
                (t - o).abs() < 0.3,
                "burst {k} attack: {t:.2} dB against {o:.2} dB"
            );
        }
    }
    // It never clips, and it does not let through more than the browser's does.
    assert!(peak(&ours) <= 1.0);
    assert!(
        peak(&ours) <= peak(&theirs) + 0.05,
        "{} vs {}",
        peak(&ours),
        peak(&theirs)
    );
    let e = error_db(&theirs, &ours);
    println!("steps: waveform error {e:.1} dB");
    assert!(e < -25.0, "{e:.1} dB");
}

/// The release, which DEV-AUDIO-2 used to get badly wrong: a loud burst into quiet speech. Chromium
/// has the gain back within ~150 ms; the first version of this limiter kept it down for over a second.
#[test]
fn mumble_27_the_limiter_lets_quiet_speech_back_as_fast_as_chromiums() {
    for name in ["release1", "release2", "release4"] {
        let (_, theirs, ours) = scenario(name);
        let start = (0.65 * 48_000.0) as usize;
        for k in 0..16 {
            let a = start + k * 2_400;
            let (t, o) = (db(rms(&theirs[a..a + 2_400])), db(rms(&ours[a..a + 2_400])));
            // The first window still holds the look-ahead's loud tail.
            let bound = match k {
                0..=1 => 1.5,
                2..=3 => 0.5,
                _ => 0.2,
            };
            assert!(
                (t - o).abs() <= bound,
                "{name}, {} ms after the burst: chromium {t:.2} dB, ours {o:.2} dB",
                k * 50
            );
        }
        assert!(peak(&ours) <= 1.0);
        let e = error_db(&theirs, &ours);
        println!("{name}: waveform error {e:.1} dB");
        assert!(e < -17.0, "{name}: {e:.1} dB");
    }
}

/// A boosted voice: the level, block by block (measured worst 1.4 dB; the node's release is adaptive,
/// this one is a single time constant, which is what the remaining difference is).
#[test]
fn mumble_27_the_limiter_follows_a_boosted_voice_within_1_5_db() {
    let (input, theirs, ours) = scenario("speech");
    assert!(peak(&input) > 1.5, "the fixture is boosted past full scale");
    assert!(peak(&ours) <= 1.0);
    let mut worst = 0f64;
    let mut blocks = 0;
    for a in (4_800..theirs.len() - 2_400).step_by(2_400) {
        let t = rms(&theirs[a..a + 2_400]);
        if db(t) < -40.0 {
            continue;
        }
        let o = rms(&ours[a..a + 2_400]);
        worst = worst.max((db(t) - db(o)).abs());
        blocks += 1;
    }
    println!(
        "speech: {blocks} blocks of 50 ms, worst level difference {worst:.2} dB, waveform error {:.1} dB",
        error_db(&theirs, &ours)
    );
    assert!(blocks > 30, "{blocks}");
    assert!(worst < 1.5, "{worst:.2} dB");
    assert!(error_db(&theirs, &ours) < -17.0);
}
