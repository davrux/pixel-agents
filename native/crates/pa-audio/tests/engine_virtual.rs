//! The whole engine on its virtual devices: no audio hardware, a steady 10 ms clock.
//!
//! SCENE-53/65, UI-91 (lazy open), MUMBLE-27 (capture chain), MUMBLE-29 (960-sample framing),
//! CONFERENCE-67 (reaction jingle through the sound gate).

use pa_audio::{AudioEngine, EngineConfig, EngineEvent, NoiseFilter, SourceConfig, SourceId};
use std::time::{Duration, Instant};

fn engine() -> (
    pa_audio::EngineHandle,
    std::sync::mpsc::Receiver<EngineEvent>,
) {
    AudioEngine::start(EngineConfig {
        null_devices: true,
        ..Default::default()
    })
    .unwrap()
}

fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(
            t0.elapsed() < Duration::from_secs(secs),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn ui_91_nothing_opens_until_a_sound_is_due() {
    let (h, _ev) = engine();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(h.active_devices(), (None, None), "start-up opens no device");
    // A chime opens the playback side, and plays without any prior gesture.
    h.sound().unlock();
    assert!(h.sound().play_done());
    wait_until("the output to open", 3, || h.active_devices().1.is_some());
    assert_eq!(
        h.active_devices().0,
        None,
        "playing a chime does not open the microphone"
    );
    // The chime is 0.28 s; the voice retires once it has played out.
    wait_until("the chime to finish", 3, || h.mixer().voices() == 0);
}

#[test]
fn ui_91_the_output_closes_again_when_idle() {
    let (h, _ev) = engine();
    assert!(h.sound().play_done());
    wait_until("the output to open", 3, || h.active_devices().1.is_some());
    // Idle for OUTPUT_IDLE (3 s), noticed on the 2 s health beat: closed within six seconds.
    wait_until("the output to close", 8, || h.active_devices().1.is_none());
}

#[test]
fn scene_65_the_sound_gate_and_volume() {
    let (h, _ev) = engine();
    let s = h.sound();
    s.set_enabled(false);
    assert!(!s.play_done(), "sound off: nothing plays");
    assert!(!s.play_reaction("up"));
    s.set_enabled(true);
    s.set_volume(0.0);
    assert!(
        !s.play_notes(&[pa_audio::synth::Note::sine(440.0, 0.0, 0.1, 0.5)]),
        "a zero volume plays nothing"
    );
    s.set_volume(7.0);
    assert_eq!(s.volume(), 1.0, "setAlertVolume clamps to 0..1");
    s.set_volume(f32::NAN);
    assert_eq!(s.volume(), 1.0, "a non-finite volume is ignored");
    assert!(
        !s.play_reaction("nope"),
        "an id from the network that is not ours"
    );
    assert!(s.play_reaction("party"));
}

#[test]
fn scene_53_the_race_voice_starts_sounds_and_goes_quiet() {
    let (h, _ev) = engine();
    let race = h.sound().race();
    assert!(!race.running());
    race.update(200.0, 320.0, false);
    wait_until("the engine voice to be installed and started", 5, || {
        h.mixer().busy()
    });
    assert!(race.running());
    race.silence();
    assert!(!race.running());
    wait_until("the engine to be silent", 3, || !h.mixer().busy());
    // Sound off silences it too, and refuses to start it again.
    race.update(100.0, 320.0, true);
    assert!(race.running());
    h.sound().set_enabled(false);
    assert!(!race.running(), "switching sound off reaches silence()");
    race.update(100.0, 320.0, true);
    assert!(!race.running(), "no engine while sound is off");
}

/// Getting back into the kart after the output idled shut must make noise again: the control
/// block alone never reopened the output. Measured in produced blocks, not in the control flag.
#[test]
fn scene_53_the_engine_note_comes_back_after_the_output_idled_shut() {
    let (h, _ev) = engine();
    let race = h.sound().race();
    race.update(200.0, 320.0, false);
    wait_until("the engine voice to sound", 5, || h.mixer().busy());
    race.silence();
    wait_until("the output to close as idle", 12, || {
        h.active_devices().1.is_none()
    });
    let blocks = h.mixer().blocks();
    // Driving again, as a frame loop does.
    let t0 = Instant::now();
    while h.active_devices().1.is_none() && t0.elapsed() < Duration::from_secs(5) {
        race.update(200.0, 320.0, false);
        std::thread::sleep(Duration::from_millis(16));
    }
    assert!(h.active_devices().1.is_some(), "the output reopened");
    wait_until("blocks to be produced again", 3, || {
        race.update(200.0, 320.0, false);
        h.mixer().blocks() > blocks + 20
    });
    wait_until("the engine voice to sound again", 3, || h.mixer().busy());
    race.silence();
}

#[test]
fn mumble_29_taps_deliver_exact_frames_of_960_and_480() {
    let (h, _ev) = engine();
    h.capture().set_noise_filter(NoiseFilter::Off);
    let mut mumble = h.mic_tap(960);
    let mut livekit = h.mic_tap(480);
    wait_until("the microphone to open", 3, || {
        h.active_devices().0.is_some()
    });
    // A 440 Hz tone at 0.1: 0.5 s of it.
    let total = 24_000usize;
    let tone: Vec<f32> = (0..total)
        .map(|i| 0.1 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin())
        .collect();
    let mut f960 = [0f32; 960];
    let mut f480 = [0f32; 480];
    let (mut n960, mut n480) = (0, 0);
    let mut fed = 0;
    let mut peak_level = 0f32;
    let t0 = Instant::now();
    // A consumer that keeps up, as Mumble's and LiveKit's are: feed 10 ms at a time and pop.
    while t0.elapsed() < Duration::from_millis(900) {
        if fed < total {
            fed += h.inject_capture(&tone[fed..(fed + 480).min(total)]);
        }
        while mumble.pop(&mut f960) {
            n960 += 1;
        }
        while livekit.pop(&mut f480) {
            n480 += 1;
        }
        peak_level = peak_level.max(h.capture().level());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(n960 >= 20, "{n960}");
    assert!(n480 >= 40, "{n480}");
    assert!(
        (n480 as i64 - 2 * n960 as i64).abs() <= 3,
        "both taps see the same stream: {n480} vs {n960}"
    );
    assert_eq!(h.dropped_tap_frames(), 0);
    assert!(
        !mumble.pop(&mut [0f32; 100]),
        "a wrong-sized buffer is refused"
    );
    // The chain ran: the meter saw a signal.
    assert!(peak_level > 0.2, "{peak_level}");
}

#[test]
fn mumble_27_the_capture_stream_closes_with_the_last_tap() {
    let (h, _ev) = engine();
    let tap = h.mic_tap(960);
    wait_until("the microphone to open", 3, || {
        h.active_devices().0.is_some()
    });
    drop(tap);
    wait_until("the microphone to close", 3, || {
        h.active_devices().0.is_none()
    });
    // And a new tap opens it again.
    let _tap = h.mic_tap(960);
    wait_until("the microphone to reopen", 3, || {
        h.active_devices().0.is_some()
    });
}

#[test]
fn mumble_33_source_prebuffers_then_plays_and_trims_the_backlog() {
    let (h, _ev) = engine();
    let mixer = h.mixer();
    // Mumble's jitter buffer: 80 ms target, 250 ms ceiling.
    let mut src = mixer.add_source_with(
        SourceId("speaker-1".into()),
        SourceConfig {
            capacity: 24_000,
            prebuffer: 3_840,
            ceiling: 12_000,
        },
    );
    wait_until("the output to open", 3, || h.active_devices().1.is_some());
    // Less than the prebuffer: stays silent (nothing is consumed).
    assert_eq!(src.push(&vec![0.5; 1_000]), 1_000);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        src.buffered(),
        1_000,
        "silent until the target depth is reached"
    );
    assert!(!src.playing());
    // Reaching the target releases audio, which then drains at the playback rate.
    src.push(&vec![0.5; 3_000]);
    wait_until("the source to drain", 3, || src.buffered() == 0);
    // An underrun re-arms the prebuffer.
    wait_until("the underrun to be noticed", 2, || src.underruns() >= 1);
    // A burst over the ceiling is trimmed back to the target.
    let mut burst = vec![0.25; 14_000];
    burst[0] = 0.9;
    assert_eq!(src.push(&burst), 14_000);
    wait_until("the backlog to be trimmed", 3, || src.trimmed() > 0);
    assert!(
        src.trimmed() >= 14_000 - 3_840 - 480,
        "trimmed {}",
        src.trimmed()
    );
}

#[test]
fn mumble_18_deafen_silences_speech_but_not_the_apps_own_sound() {
    let (h, _ev) = engine();
    let mixer = h.mixer();
    let mut src = mixer.add_source(SourceId("speaker-2".into()));
    wait_until("the output to open", 3, || h.active_devices().1.is_some());
    mixer.set_deaf(true);
    assert!(mixer.deaf());
    src.push(&vec![0.5; 4_800]);
    // Deafened speech is consumed (the stream moves on) but not heard; the chime still plays.
    wait_until("the speech to be consumed", 3, || src.buffered() == 0);
    assert!(h.sound().play_done());
    wait_until("the chime to finish", 3, || mixer.voices() == 1); // only the speech source remains
}

#[test]
fn mumble_36_master_volume_is_clamped() {
    let (h, _ev) = engine();
    h.mixer().set_master(9.0);
    assert_eq!(h.mixer().master(), 2.0, "the slider is 0..200 %");
    h.mixer().set_master(f32::NAN);
    assert_eq!(h.mixer().master(), 1.0);
    h.mixer().set_master(0.5);
    assert_eq!(h.mixer().master(), 0.5);
}

#[test]
fn mumble_40_switching_the_input_live_loses_at_most_one_block() {
    let (h, _ev) = engine();
    let mut tap = h.mic_tap(480);
    wait_until("the microphone to open", 3, || {
        h.active_devices().0.is_some()
    });
    wait_until("audio to flow", 3, || h.capture_frames() > 10);
    let mut f = [0f32; 480];
    let switches = 6;
    let start_frames = h.capture_frames();
    let t0 = Instant::now();
    let mut popped = 0u64;
    for i in 0..switches {
        let end = Instant::now() + Duration::from_millis(300);
        while Instant::now() < end {
            while tap.pop(&mut f) {
                popped += 1;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // The virtual backend accepts any id; each switch builds a new stream and retires the old.
        h.set_input(Some(format!("virtual:mic-{i}")))
            .expect("the switch succeeds");
    }
    let elapsed = t0.elapsed().as_secs_f64();
    let frames = h.capture_frames() - start_frames;
    let expected = (elapsed * 100.0) as u64;
    let lost = expected.saturating_sub(frames);
    println!(
        "{frames} frames in {elapsed:.2} s over {switches} switches: {lost} blocks short of the 100/s clock"
    );
    // One 10 ms block per switch at most, plus the clock's own slack.
    assert!(lost <= switches as u64 + 3, "{lost} blocks lost");
    assert!(
        popped as f64 >= frames as f64 * 0.9,
        "the tap saw {popped} of {frames} frames"
    );
}
