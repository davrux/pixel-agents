//! UI-91: a started engine with nothing to play and nobody on a call costs nothing. It opens no
//! device (a real cpal host is created, no stream is built), its threads sleep, and a few seconds
//! of idling use well under 1 % of a core. A binary of its own so no other test's threads share the
//! process whose CPU time is read.
#![cfg(target_os = "linux")]

use pa_audio::{AudioEngine, EngineConfig};
use std::time::Duration;

/// utime + stime of this process, in clock ticks (100 per second).
fn cpu_ticks() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    // The command name may contain spaces; the numbers follow the closing parenthesis.
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
}

#[test]
fn ui_91_an_idle_engine_opens_nothing_and_uses_no_cpu() {
    let (h, _ev) = AudioEngine::start(EngineConfig::default()).unwrap();
    // Let thread start-up settle, then measure.
    std::thread::sleep(Duration::from_millis(500));
    let before = cpu_ticks();
    std::thread::sleep(Duration::from_secs(4));
    let used = cpu_ticks() - before;
    assert_eq!(
        h.active_devices(),
        (None, None),
        "an idle engine opens no device"
    );
    // 4 s of idling: at most 4 ticks = 40 ms = 1 % of one core.
    assert!(used <= 4, "{used} ticks of CPU in 4 s of idling");
    // Asking for the sound setting or the lists does not wake a device either.
    h.sound().set_enabled(true);
    let _ = h.devices();
    assert_eq!(h.active_devices(), (None, None));
}
