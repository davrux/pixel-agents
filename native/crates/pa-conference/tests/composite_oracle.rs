#![allow(clippy::chunks_exact_to_as_chunks, clippy::print_stderr)]
//! The compositor against `@livekit/track-processors` 0.7.2's own WebGL pipeline (CONFERENCE-90,
//! 92): the recorded outputs of `tools/oracle-composite.mts` for six camera-shaped frames and their
//! MediaPipe masks, five filters each. The acceptance bar is SSIM 0.98.

mod imgcmp;

use imgcmp::{diff, load, ssim};
use pa_conference::filter::{BgFilter, composite_filter};
use pa_media::RgbaImage;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/composite");
const SEG: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../pa-media/tests/fixtures/segment"
);

fn person_mask(n: &str) -> Vec<f32> {
    // MediaPipe's category mask: 0 on the person, 255 on the background.
    let cat = load(&format!("{SEG}/cat_{n}.png"));
    assert_eq!((cat.width, cat.height), (256, 256));
    cat.pixels
        .chunks_exact(4)
        .map(|p| if p[0] == 0 { 1.0 } else { 0.0 })
        .collect()
}

fn index() -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(format!("{DIR}/index.json")).expect("index.json"))
        .unwrap()
}

fn background(id: &str) -> Option<RgbaImage> {
    let f = match id {
        "bg-blue" => BgFilter::Blue,
        "bg-office" => BgFilter::Office,
        "bg-space" => BgFilter::Space,
        _ => return None,
    };
    f.generated_background()
}

fn filter(id: &str) -> BgFilter {
    BgFilter::from_id(id)
}

#[test]
fn conference_90_92_every_recorded_frame_is_within_ssim_098_of_track_processors() {
    let idx = index();
    let frames: Vec<String> = idx["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let variants: Vec<String> = idx["variants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let mut worst = (1.0f64, String::new());
    let mut report = String::new();
    let mut count = 0;
    for v in &variants {
        for n in &frames {
            let input = load(&format!("{DIR}/in_{n}.png"));
            let want = load(&format!("{DIR}/out_{v}_{n}.png"));
            let mut got = input.clone();
            composite_filter(
                &mut got,
                Some(&person_mask(n)),
                &filter(v),
                background(v).as_ref(),
            );
            assert_ne!(got, input, "{v} {n}: the filter changed nothing");
            let s = ssim(&got, &want);
            let (mean, max) = diff(&got, &want);
            report.push_str(&format!(
                "{v:12} {n}  ssim {s:.4}  mean|d| {mean:5.2}  max|d| {max}\n"
            ));
            if s < worst.0 {
                worst = (s, format!("{v} {n}"));
            }
            count += 1;
        }
    }
    eprintln!("{report}worst: {:.4} ({})", worst.0, worst.1);
    assert_eq!(count, 30);
    assert!(
        worst.0 >= 0.98,
        "worst SSIM {:.4} at {} is below 0.98\n{report}",
        worst.0,
        worst.1
    );
}

#[test]
fn conference_92_a_missing_mask_is_exactly_none() {
    let input = load(&format!("{DIR}/in_00.png"));
    for f in BgFilter::ALL {
        let mut got = input.clone();
        composite_filter(&mut got, None, &f, background(f.id()).as_ref());
        assert_eq!(got, input, "{}", f.id());
    }
}
