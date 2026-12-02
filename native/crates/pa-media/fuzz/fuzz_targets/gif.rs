#![no_main]
//! The GIF decoder on arbitrary bytes: never a panic, and the work it is allowed to start stays
//! inside the documented bounds (4096 px per side, 5000 frames, 4e8 composited pixels).
use libfuzzer_sys::fuzz_target;
use pa_media::gif::{parse_gif, render_gif, MAX_FRAMES, MAX_SIDE, MAX_WORK_PIXELS};

fuzz_target!(|data: &[u8]| {
    let Ok(g) = parse_gif(data) else { return };
    assert!(g.width <= MAX_SIDE && g.height <= MAX_SIDE && g.frames.len() <= MAX_FRAMES);
    assert!(g.frames.len() as u64 * g.width as u64 * g.height as u64 <= MAX_WORK_PIXELS);
    // A legal file may ask for minutes of compositing (5000 frames of 4096x4096 is the bound);
    // the fuzzer only walks the ones that finish in fuzzing time.
    let cost: u64 = g.frames.len() as u64 * g.width as u64 * g.height as u64;
    if cost > 8_000_000 || g.frames.iter().any(|f| f.width as u64 * f.height as u64 > 4_000_000) {
        return;
    }
    let mut n = 0usize;
    render_gif(&g, data, |_| true, |_, rgba| {
        assert_eq!(rgba.len(), g.width as usize * g.height as usize * 4);
        n += 1;
    });
    assert_eq!(n, g.frames.len());
});
