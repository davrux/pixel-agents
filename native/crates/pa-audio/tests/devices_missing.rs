//! MUMBLE-38 on ALSA's `null` PCM, for the speakers that are not there to be opened: a stored
//! headset that is unplugged at launch, and one that is listed and refuses to open. The system
//! default must go on playing through both, and through the retries that follow. A probe on the
//! first version of the engine found the default stream dropped by the first retry (the old stream
//! was torn down before the chosen device had been looked up), after which nothing played and
//! `active_devices` still named the default.
//!
//! As in `devices_null.rs`, a private ALSA configuration keeps the test away from real hardware and
//! the environment variable is set before ALSA reads it, in the one test of this binary.
#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use pa_audio::{AudioEngine, EngineConfig, SourceId};
use std::time::{Duration, Instant};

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

#[test]
fn mumble_38_the_default_keeps_playing_while_the_chosen_speaker_is_missing_or_refuses() {
    let dir = std::env::temp_dir().join(format!("pa-audio-missing-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("alsa")).unwrap();
    // `pa_broken` is listed (it has a hint) and cannot be opened: a card that does not exist.
    std::fs::write(
        dir.join("alsa/asoundrc"),
        "pcm.pa_null_a {\n  type null\n  hint { show on description \"pa test null A\" }\n}\n\
         pcm.pa_broken {\n  type hw\n  card 97\n  hint { show on description \"pa broken\" }\n}\n\
         pcm.!default {\n  type plug\n  slave.pcm \"pa_null_a\"\n  hint { show on description \"pa default\" }\n}\n",
    )
    .unwrap();
    // SAFETY: set before the first ALSA call and before this test starts a thread of its own; the
    // only test in this binary.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &dir);
    }

    for chosen in ["alsa:does_not_exist", "alsa:pa_broken"] {
        let (h, _ev) = AudioEngine::start(EngineConfig {
            output: Some(chosen.into()),
            list_all_devices: true,
            direct_devices: true,
            ..Default::default()
        })
        .unwrap();
        let mixer = h.mixer();
        // Speech keeps arriving, as it does on a call.
        let mut src = mixer.add_source(SourceId("speaker".into()));
        wait_until(&format!("{chosen}: a stream to open"), 5, || {
            h.active_devices().1.is_some()
        });
        let playing = h.active_devices().1.expect("an output is open");
        assert_ne!(playing, chosen, "{chosen} cannot be what is playing");
        // Long enough for the first sink retry (health beat 2 s) and the second.
        let t0 = Instant::now();
        let mut last = mixer.blocks();
        let mut advanced_at = Instant::now();
        while t0.elapsed() < Duration::from_millis(5_500) {
            src.push(&[0.05; 960]);
            std::thread::sleep(Duration::from_millis(20));
            let b = mixer.blocks();
            if b != last {
                last = b;
                advanced_at = Instant::now();
            }
            assert!(
                advanced_at.elapsed() < Duration::from_secs(1),
                "{chosen}: the playback callback stopped after {:?}",
                t0.elapsed()
            );
            assert_eq!(
                h.active_devices().1.as_deref(),
                Some(playing.as_str()),
                "{chosen}: the default is still the device in use"
            );
        }
        drop(src);
        drop(h);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
