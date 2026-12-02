//! Proves that sound goes out and comes back through whatever sound server the environment
//! points at: a tone is mixed to the default output, and the microphone side records that
//! output's monitor, so what the chain captures is what the engine played.
//!
//! It opens the DEFAULT devices, so it is only ever run against a private sound server whose
//! devices are null devices: `native/scripts/audio-server-check.sh` builds one, runs this and
//! tears it down. Exit code 0 when the tone came back.

use pa_audio::{AudioEngine, EngineConfig, NoiseFilter, SourceId};
use std::time::{Duration, Instant};

/// The tone must be back within this of the first push. Only the first arrival is timed: the
/// capture chain cancels echo, and a microphone that records the speakers is nothing but echo,
/// so the tone fades from the tap once the canceller has converged.
const FIRST_SOUND: Duration = Duration::from_secs(2);

fn main() {
    let (h, _events) = AudioEngine::start(EngineConfig::default()).expect("engine starts");
    // Nobody asked and nothing is open: the list a picker shows must be there anyway.
    let started = Instant::now();
    while h.devices().outputs.is_empty() && started.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    if h.devices().outputs.is_empty() || h.devices().inputs.is_empty() {
        println!("FAIL: the engine did not list its devices on its own");
        std::process::exit(1);
    }
    println!("listed unasked after {:?}", started.elapsed());
    let list = h.refresh_devices();
    println!("inputs:  {:?}", list.inputs);
    println!("outputs: {:?}", list.outputs);
    let Some(out) = list
        .outputs
        .iter()
        .find(|d| d.is_default)
        .or(list.outputs.first())
    else {
        println!("FAIL: the sound server lists no output");
        std::process::exit(1);
    };
    assert!(
        out.id.starts_with("pulseaudio:"),
        "not a sound server's device: {}",
        out.id
    );
    // The monitor is hidden from the pickers and still opens by id.
    let monitor = format!("{}.monitor", out.id);
    h.set_input(Some(monitor.clone()))
        .expect("the monitor is accepted as the input");
    h.capture().set_noise_filter(NoiseFilter::Off);

    let mixer = h.mixer();
    let mut src = mixer.add_source(SourceId("probe".into()));
    let mut tap = h.mic_tap(960);
    let mut frame = [0f32; 960];
    let mut tone = [0f32; 960];
    let mut phase = 0f32;
    let t0 = Instant::now();
    let (mut heard_at, mut peak, mut frames) = (None, 0f32, 0u32);
    while t0.elapsed() < Duration::from_secs(6) {
        for s in &mut tone {
            *s = 0.25 * phase.sin();
            phase += std::f32::consts::TAU * 440.0 / 48_000.0;
        }
        src.push(&tone);
        while tap.pop(&mut frame) {
            frames += 1;
            let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
            peak = peak.max(rms);
            if rms > 0.01 && heard_at.is_none() {
                heard_at = Some(t0.elapsed());
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (active_in, active_out) = h.active_devices();
    println!("playing on:   {active_out:?}");
    println!("recording on: {active_in:?}");
    println!("mixer blocks: {}", mixer.blocks());
    println!("captured 20 ms frames: {frames}, loudest rms {peak:.4}");
    match heard_at {
        // With the server's default buffers the tone takes more than five seconds or never
        // arrives in the six this listens for (measured); sized for a conversation it is there
        // in 60 ms on a warm server and well under a second on a cold one.
        Some(t) if active_in.as_deref() == Some(monitor.as_str()) && t < FIRST_SOUND => {
            println!("PASS: the tone came back after {t:?} (includes opening the output)");
        }
        Some(t) => {
            println!("FAIL: the tone took {t:?} to come back (limit {FIRST_SOUND:?})");
            std::process::exit(1);
        }
        None => {
            println!("FAIL: the tone never came back");
            std::process::exit(1);
        }
    }
}
