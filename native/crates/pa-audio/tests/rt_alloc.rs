//! The cpal callbacks never allocate, free or wait: proven with `assert_no_alloc` as the global
//! allocator while the engine runs on ALSA's null PCM with everything switched on (a speech
//! source, chimes retiring, the race voice, the capture chain, a tap).
//!
//! The callbacks run under `assert_no_alloc` in debug builds (`engine::rt`); this binary installs
//! the allocator that makes a violation visible and asserts that none was seen while the
//! callbacks demonstrably ran. A planted allocation proves the check can fail.
#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use pa_audio::engine::callback_violations;
use pa_audio::synth::Note;
use pa_audio::{AudioEngine, EngineConfig, NoiseFilter, SourceId};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

/// The violation counters are process-wide and one test plants an allocation on purpose, so the
/// tests of this binary take turns.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn the_check_can_fail() {
    let _turn = serial();
    // Nothing else in this binary runs a callback during this test's allocation: it only proves the
    // counter counts, so the real test below means something.
    reset_violation_count();
    let before = violation_count();
    assert_no_alloc(|| {
        let v = std::hint::black_box(Vec::<u8>::with_capacity(64));
        drop(v);
    });
    assert!(
        violation_count() > before,
        "a planted allocation was not seen"
    );
    reset_violation_count();
}

/// The playback callback's resampling path (a device that will not run at 48 kHz) under the same
/// check: it is a different code path from the one the engine test above exercises, with a queue
/// and a converter in it, and it had never run against the counting allocator.
#[test]
fn the_resampling_playback_path_never_allocates_either() {
    let _turn = serial();
    use pa_audio::engine::FeedProbe;
    for rate in [8_000u32, 16_000, 44_100, 96_000] {
        let mut probe = FeedProbe::new(rate).expect("a converter for the rate");
        let before = callback_violations();
        // Callback sizes from tiny to bigger than the queue holds (rate / 2).
        for frames in [64usize, 441, 1_024, 4_096, 8_192] {
            let mut out = vec![0f32; frames];
            probe.fill(&mut out);
            assert!(out.iter().all(|v| v.is_finite()));
        }
        assert_eq!(
            callback_violations(),
            before,
            "the {rate} Hz playback path allocated or freed"
        );
    }
}

#[test]
fn scene_53_mumble_27_the_callbacks_never_allocate() {
    let _turn = serial();
    let dir = std::env::temp_dir().join(format!("pa-audio-rt-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("alsa")).unwrap();
    std::fs::write(
        dir.join("alsa/asoundrc"),
        "pcm.pa_null_a {\n  type null\n  hint { show on description \"pa test null A\" }\n}\n\
         pcm.!default {\n  type plug\n  slave.pcm \"pa_null_a\"\n  hint { show on description \"pa default\" }\n}\n",
    )
    .unwrap();
    // SAFETY: set before any ALSA call and before this test starts a thread of its own. The other
    // test in this binary does not read the environment.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &dir);
    }
    let (h, _ev) = AudioEngine::start(EngineConfig {
        input: Some("alsa:pa_null_a".into()),
        output: Some("alsa:pa_null_a".into()),
        list_all_devices: true,
        direct_devices: true,
        ..Default::default()
    })
    .unwrap();
    h.capture().set_noise_filter(NoiseFilter::Standard);
    let mut tap = h.mic_tap(960);
    let mixer = h.mixer();
    let mut src = mixer.add_source(SourceId("speaker".into()));
    let race = h.sound().race();
    let t0 = Instant::now();
    let mut f = [0f32; 960];
    let mut n = 0u32;
    while t0.elapsed() < Duration::from_millis(2500) {
        // Every kind of voice the callback has to handle, coming and going.
        src.push(&[0.1; 480]);
        if n.is_multiple_of(20) {
            h.sound().play_done();
            h.sound().play_notes(&[Note::sine(660.0, 0.0, 0.05, 0.3)]);
        }
        if n.is_multiple_of(3) {
            race.update(100.0 + (n % 200) as f32, 320.0, n % 7 < 3);
        }
        if n == 150 {
            race.silence();
        }
        while tap.pop(&mut f) {}
        n += 1;
        std::thread::sleep(Duration::from_millis(5));
    }
    let blocks = mixer.blocks();
    let frames = h.capture_frames();
    assert!(blocks > 50, "the playback callback ran only {blocks} times");
    assert!(frames > 50, "the capture chain saw only {frames} frames");
    assert!(h.active_devices().0.is_some() && h.active_devices().1.is_some());
    assert_eq!(callback_violations(), 0, "a callback allocated or freed");
    // And the counter is live: an allocation inside the same wrapper is counted. (Last, so it
    // cannot disturb the assertion above; the counter is process-wide.)
    pa_audio::engine::rt_probe_allocate();
    assert!(
        callback_violations() > 0,
        "an allocation inside the callback wrapper was not counted"
    );
    drop(tap);
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}
