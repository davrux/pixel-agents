//! MUMBLE-38/39/40 against ALSA's `null` PCM: enumerate, open, hot-plug, live input switch.
//!
//! The test layers its own user configuration over ALSA's stock one (`XDG_CONFIG_HOME/alsa/asoundrc`,
//! which the stock `alsa.conf` loads last) that defines two null PCMs and makes `default` one of them, so nothing here can open, record from or play through real
//! hardware, whatever the machine has. A null PCM runs flat out (it is not clocked), which makes
//! these tests short and the callbacks very busy.
//!
//! One test function runs the whole story, because the environment variable is process-global and
//! must be set before ALSA reads its configuration for the first time.
#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use pa_audio::{AudioEngine, EngineConfig, EngineEvent, NoiseFilter};
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const A: &str = "alsa:pa_null_a";
const B: &str = "alsa:pa_null_b";

fn pcm(name: &str, text: &str, show: bool) -> String {
    let show = if show { "on" } else { "off" };
    format!("pcm.{name} {{\n  type null\n  hint {{ show {show} description \"{text}\" }}\n}}\n")
}

fn write_conf(path: &Path, with_b: bool) {
    let mut s = String::new();
    // Both PCMs are always defined (ALSA opens through its loaded configuration); "plugging" B in
    // is making it show up in the hint list, which is what the enumeration the engine polls reads.
    s += &pcm("pa_null_a", "pa test null A", true);
    s += &pcm("pa_null_b", "pa test null B", with_b);
    // `default` must never reach hardware.
    s += "pcm.!default {\n  type plug\n  slave.pcm \"pa_null_a\"\n  hint { show on description \"pa default\" }\n}\n";
    std::fs::write(path, s).unwrap();
    // ALSA reloads a configuration file when its modification time (whole seconds) changes; two
    // writes inside one second would not be seen, so every write is stamped one second later than
    // the last.
    static STAMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = STAMP.fetch_add(2, std::sync::atomic::Ordering::Relaxed);
    let when = std::time::SystemTime::now() + Duration::from_secs(10 + n);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(when)
        .unwrap();
}

fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(
            t0.elapsed() < Duration::from_secs(secs),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn drain(rx: &Receiver<EngineEvent>) -> Vec<EngineEvent> {
    rx.try_iter().collect()
}

#[test]
fn mumble_38_39_40_devices_on_the_null_pcm() {
    let dir = std::env::temp_dir().join(format!("pa-audio-alsa-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(dir.join("alsa")).unwrap();
    let conf = dir.join("alsa/asoundrc");
    write_conf(&conf, false);
    // SAFETY: set before the first ALSA call in this process and before this test spawns a
    // thread; it is the only test in this binary, so nothing reads the environment concurrently.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &dir);
    }

    let (h, rx) = AudioEngine::start(EngineConfig {
        input: Some(A.into()),
        output: Some(A.into()),
        list_all_devices: true,
        direct_devices: true,
        ..Default::default()
    })
    .unwrap();

    // --- the list is there from the start and is announced, with nothing open and nobody asking:
    // a picker drawn before the first stream has only this to show
    let mut announced = false;
    wait_until("the engine to announce its first list", 5, || {
        announced |= drain(&rx).iter().any(
            |e| matches!(e, EngineEvent::DevicesChanged(d) if d.inputs.iter().any(|i| i.id == A)),
        );
        announced
    });
    assert!(h.devices().outputs.iter().any(|d| d.id == A));
    assert_eq!(h.active_devices(), (None, None), "listing opens nothing");

    // --- enumerate (never opens a device)
    let list = h.refresh_devices();
    let ids: Vec<&str> = list.inputs.iter().map(|d| d.id.as_str()).collect();
    assert!(ids.contains(&A), "inputs: {ids:?}");
    assert!(!ids.contains(&B));
    assert!(list.outputs.iter().any(|d| d.id == A));
    assert_eq!(h.active_devices(), (None, None), "listing opens nothing");

    // --- open: output lazily (a chime), input with the first tap
    assert!(h.sound().play_done());
    wait_until("the output to open on the null pcm", 5, || {
        h.active_devices().1.as_deref() == Some(A)
    });
    let mut tap = h.mic_tap(960);
    wait_until("the input to open on the null pcm", 5, || {
        h.active_devices().0.as_deref() == Some(A)
    });
    wait_until("audio to flow through the chain", 5, || {
        h.capture_frames() > 50
    });
    let mut f = [0f32; 960];
    wait_until("a frame at the tap", 5, || tap.pop(&mut f));

    // --- hot-plug: a second device appears; the list holds still 750 ms, then it is reported
    h.watch_devices(true);
    drain(&rx);
    write_conf(&conf, true);
    let t0 = Instant::now();
    let mut seen = None;
    while seen.is_none() && t0.elapsed() < Duration::from_secs(10) {
        for e in drain(&rx) {
            if let EngineEvent::DevicesChanged(d) = e
                && d.inputs.iter().any(|i| i.id == B)
            {
                seen = Some(t0.elapsed());
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let seen = seen.expect("the new device was reported");
    assert!(
        seen >= Duration::from_millis(750),
        "reported after {seen:?}: the settle time was skipped"
    );
    assert!(h.devices().inputs.iter().any(|i| i.id == B));

    // --- live input switch: no gap longer than one block
    let before = h.capture_frames();
    let mut last = Instant::now();
    let mut worst = Duration::ZERO;
    let mut popped = 0u64;
    let switcher = {
        let h = h.clone();
        std::thread::spawn(move || h.set_input(Some(B.into())))
    };
    while !switcher.is_finished() || popped < 20 {
        if tap.pop(&mut f) {
            popped += 1;
            worst = worst.max(last.elapsed());
            last = Instant::now();
        } else {
            std::thread::sleep(Duration::from_micros(500));
        }
        assert!(popped < 1_000_000);
    }
    switcher.join().unwrap().expect("the switch succeeded");
    assert_eq!(h.active_devices().0.as_deref(), Some(B));
    assert!(
        h.capture_frames() > before,
        "the chain kept running across the switch"
    );
    // The null pcm runs unclocked, so the bound that matters is that the tap never starved for
    // longer than the stream's own block (10 ms of audio) plus scheduling slack.
    assert!(
        worst < Duration::from_millis(250),
        "the tap starved for {worst:?} during the switch"
    );

    // --- the old device cannot be needed any more; a bad device keeps the working one
    let err = h.set_input(Some("alsa:does_not_exist".into()));
    assert!(err.is_err());
    assert_eq!(
        h.active_devices().0.as_deref(),
        Some(B),
        "if the new device cannot be opened the old one keeps working"
    );

    // --- output selection: switch to B and back
    h.set_output(Some(B.into())).unwrap();
    assert_eq!(h.active_devices().1.as_deref(), Some(B));
    assert!(h.sound().play_permission());
    wait_until("the chime on B to finish", 5, || h.mixer().voices() == 0);

    // --- unplug: B disappears, the default (A) takes over, and B returns when it is back
    drain(&rx);
    write_conf(&conf, false);
    wait_until("the engine to leave the vanished input", 15, || {
        h.active_devices().0.as_deref() != Some(B)
    });
    assert!(
        h.active_devices().0.is_some(),
        "a microphone stays open on the fallback"
    );
    wait_until("the engine to leave the vanished output", 15, || {
        h.active_devices().1.as_deref() != Some(B)
    });
    write_conf(&conf, true);
    wait_until("the chosen output to come back", 20, || {
        h.active_devices().1.as_deref() == Some(B)
    });

    // --- the whole thing stops cleanly
    h.capture().set_noise_filter(NoiseFilter::Off);
    drop(tap);
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}
