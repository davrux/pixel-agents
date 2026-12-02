#![allow(clippy::print_stderr)]
//! The generated backgrounds of `videoFilters.ts` against the canvas output recorded in headless
//! Chromium (`bg_<id>.png`, 1280x720, before the JPEG the pipeline puts them through), CONFERENCE-90.

mod imgcmp;

use imgcmp::{diff, load, ssim};
use pa_conference::filter::BgFilter;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/composite");

#[test]
fn conference_90_generated_backgrounds_match_the_canvas() {
    for (f, id) in [
        (BgFilter::Blue, "bg-blue"),
        (BgFilter::Office, "bg-office"),
        (BgFilter::Space, "bg-space"),
    ] {
        let want = load(&format!("{DIR}/bg_{id}.png"));
        let got = f.generated_background().expect("a generated background");
        assert_eq!((got.width, got.height), (want.width, want.height), "{id}");
        let s = ssim(&got, &want);
        let (mean, max) = diff(&got, &want);
        eprintln!("{id}: ssim {s:.4} mean|d| {mean:.2} max|d| {max}");
        assert!(s >= 0.98, "{id}: ssim {s:.4}");
        assert!(
            got.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
            "{id} is opaque"
        );
    }
}
