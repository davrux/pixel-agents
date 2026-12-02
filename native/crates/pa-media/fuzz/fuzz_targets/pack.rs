#![no_main]
//! The television packer on arbitrary bytes (every format it opens): never a panic, and a packed
//! picture always satisfies what the server checks.
use libfuzzer_sys::fuzz_target;
use pa_media::tv::{pack_picture, tv_grid, MAX_FRAMES, MAX_FRAME_H, MAX_FRAME_W};

fuzz_target!(|data: &[u8]| {
    let Ok(p) = pack_picture(data, "") else { return };
    assert!((1..=MAX_FRAMES).contains(&p.delays.len()));
    assert!((1..=MAX_FRAME_W).contains(&p.frame_w) && (1..=MAX_FRAME_H).contains(&p.frame_h));
    assert!(p.delays.iter().all(|&d| (1..=65_535).contains(&d)));
    let g = tv_grid(p.frame_w, p.frame_h, p.delays.len());
    let sheet = pa_media::png::decode_png(&p.png, Default::default()).expect("the packer's own PNG decodes");
    assert_eq!((sheet.width, sheet.height), (g.width, g.height));
});
