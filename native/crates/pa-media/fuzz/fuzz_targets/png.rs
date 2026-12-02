#![no_main]
//! The PNG decoder on arbitrary bytes: never a panic, never an image over the documented bounds
//! (16384 px per side, 64 Mpx).
use libfuzzer_sys::fuzz_target;
use pa_media::png::{decode_png, DecodeOpts, MAX_PIXELS, MAX_SIDE};

fuzz_target!(|data: &[u8]| {
    for quantise in [false, true] {
        if let Ok(img) = decode_png(data, DecodeOpts { premultiply_quantise: quantise }) {
            assert!(img.width <= MAX_SIDE && img.height <= MAX_SIDE);
            assert!(img.width as u64 * img.height as u64 <= MAX_PIXELS);
            assert_eq!(img.pixels.len(), img.width as usize * img.height as usize * 4);
        }
    }
});
