//! Gate S7 (ARCHITECTURE.md section 12): the patched `selfie_segmenter.tflite` on tract-tflite.
//!
//! * the model loads with no unsupported operator;
//! * 20 fixture frames (people, two people, backlit, low light, no person, a drawn empty room) give a 256x256 mask with
//!   IoU >= 0.98 (threshold 0.5) and mean absolute difference <= 0.02 against the masks recorded
//!   from MediaPipe's WASM segmenter in headless Chromium (`tools/oracle-segment.mts`);
//! * the hand-written tail equals tract running a reference transposed convolution to 1e-5;
//! * one frame costs <= 8 ms on one core in release (measured and logged; the gate fails above
//!   15 ms).
#![allow(clippy::print_stderr)] // the evidence of a run is printed, `--nocapture` shows it
#![cfg(feature = "segment")]

use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};
use pa_media::segment::SelfieSegmenter;
use std::path::PathBuf;

fn model_bytes() -> Vec<u8> {
    let p = std::env::var_os("PA_SELFIE_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../client/public/mediapipe/selfie_segmenter.tflite"
            ))
        });
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn dir() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/segment"
    ))
}

fn load_png(name: &str) -> RgbaImage {
    let p = dir().join(name);
    decode_png(
        &std::fs::read(&p)
            .unwrap_or_else(|e| panic!("{}: {e} (run tools/fixtures.sh segment)", p.display())),
        DecodeOpts::default(),
    )
    .unwrap()
}

fn index() -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(dir().join("index.json")).unwrap()).unwrap()
}

#[test]
fn the_patched_model_loads_and_a_bad_model_is_refused() {
    SelfieSegmenter::load(&model_bytes()).expect("the bundled model loads");
    assert!(SelfieSegmenter::load(b"not a model").is_err());
    assert!(SelfieSegmenter::load(&[]).is_err());
    // a flipped byte somewhere in the file is a clean error or a working model, never a panic
    let good = model_bytes();
    for k in 0..40usize {
        let mut b = good.clone();
        let pos = (k * 6151) % b.len();
        b[pos] ^= 0x5a;
        let _ = SelfieSegmenter::load(&b);
    }
}

#[test]
fn twenty_frames_match_mediapipe() {
    let mut seg = SelfieSegmenter::load(&model_bytes()).unwrap();
    let idx = index();
    let frames = idx["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 20);
    let mut rows = Vec::new();
    let mut failures = Vec::new();
    for f in frames {
        let i = f["index"].as_u64().unwrap();
        let (name, kind) = (f["name"].as_str().unwrap(), f["kind"].as_str().unwrap());
        let frame = load_png(&format!("frame_{i:02}.png"));
        assert_eq!((frame.width, frame.height), (256, 256));
        let want = load_png(&format!("mask_{i:02}.png"));
        let got = seg.mask(&frame).unwrap();
        assert_eq!(got.0.len(), 256 * 256);
        let (mut inter, mut union, mut sum) = (0usize, 0usize, 0f64);
        let mut worst = 0f32;
        for (k, &g) in got.0.iter().enumerate() {
            let w = want.pixels[k * 4] as f32 / 255.0;
            let (gb, wb) = (g > 0.5, w > 0.5);
            inter += (gb && wb) as usize;
            union += (gb || wb) as usize;
            let d = (g - w).abs();
            sum += d as f64;
            worst = worst.max(d);
        }
        // MediaPipe's category mask (what LiveKit's BackgroundProcessor reads) is 0 exactly where
        // the confidence is above 0.5; our mask thresholded the same way must agree with it.
        let cat = load_png(&format!("cat_{i:02}.png"));
        let cat_agree = got
            .0
            .iter()
            .enumerate()
            .filter(|(k, g)| (**g > 0.5) == (cat.pixels[k * 4] == 0))
            .count() as f64
            / got.0.len() as f64;
        if cat_agree < 0.999 {
            failures.push(format!(
                "{name}: thresholded mask agrees with the category mask on only {:.4}",
                cat_agree
            ));
        }
        let iou = if union == 0 {
            1.0
        } else {
            inter as f64 / union as f64
        };
        let mad = sum / got.0.len() as f64;
        let fg = got.0.iter().filter(|&&v| v > 0.5).count() as f64 / got.0.len() as f64;
        rows.push(format!("{i:2} {name:22} {kind:10} person {:5.1}%  IoU {iou:.5}  MAD {mad:.5}  worst {worst:.3}  category-mask agreement {cat_agree:.5}", fg * 100.0));
        if iou < 0.98 || mad > 0.02 {
            failures.push(format!(
                "{name}: IoU {iou:.5} (>= 0.98), MAD {mad:.5} (<= 0.02)"
            ));
        }
    }
    eprintln!("{}", rows.join("\n"));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_tail_equals_a_reference_transposed_convolution() {
    use tract_tflite::internal::tract_core::ops::cnn::{
        Deconv, KernelFormat, PaddingSpec, PoolSpec,
    };
    use tract_tflite::internal::tract_core::ops::nn::{DataFormat, sigmoid};
    use tract_tflite::internal::*;

    let mut seg = SelfieSegmenter::load(&model_bytes()).unwrap();
    let frame = load_png("frame_00.png");
    let feat = seg.cut_features(&frame).unwrap();
    assert_eq!(feat.len(), 128 * 128 * 16);
    let (w, bias) = seg.tail_weights();

    // The reference: tract's own Deconv, NHWC input, OHWI kernel [1,2,2,16] (the TFLite layout),
    // stride 2, no padding, bias [1], then tract's sigmoid.
    let mut m = TypedModel::default();
    let x = m.add_source("x", f32::fact([1, 128, 128, 16])).unwrap();
    let k = m
        .add_const("k", Tensor::from_shape(&[1, 2, 2, 16], w).unwrap())
        .unwrap();
    let b = m.add_const("b", tensor1(&[bias])).unwrap();
    let spec = PoolSpec {
        data_format: DataFormat::NHWC,
        kernel_shape: tvec![2, 2],
        padding: PaddingSpec::Valid,
        dilations: None,
        strides: Some(tvec![2, 2]),
        input_channels: 16,
        output_channels: 1,
    };
    let d = m
        .wire_node(
            "deconv",
            Deconv {
                pool_spec: spec,
                kernel_format: KernelFormat::OHWI,
                adjustments: tvec![0, 0],
                group: 1,
            },
            &[x, k, b],
        )
        .unwrap();
    let s = m.wire_node("sigmoid", sigmoid(), &d).unwrap();
    m.select_output_outlets(&s).unwrap();
    let plan = m.into_optimized().unwrap().into_runnable().unwrap();
    let out = plan
        .run(tvec!(
            Tensor::from_shape(&[1, 128, 128, 16], &feat)
                .unwrap()
                .into()
        ))
        .unwrap();
    let reference = out[0].to_plain_array_view::<f32>().unwrap();
    assert_eq!(reference.shape(), &[1, 256, 256, 1]);
    let reference = reference.as_slice().unwrap();

    let ours = seg.tail(&feat);
    let worst = ours
        .iter()
        .zip(reference)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    eprintln!("tail vs tract Deconv: worst absolute difference {worst:e}");
    assert!(worst <= 1e-5, "worst difference {worst}");
}

#[test]
fn any_frame_size_works_and_the_mask_stays_256() {
    let mut seg = SelfieSegmenter::load(&model_bytes()).unwrap();
    let base = load_png("frame_00.png");
    for (w, h) in [
        (256u32, 256u32),
        (640, 480),
        (1280, 720),
        (100, 300),
        (1, 1),
    ] {
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let p = base.get(
                    x * 255 / w.max(2).saturating_sub(1).max(1),
                    y * 255 / h.max(2).saturating_sub(1).max(1),
                );
                let i = (y * w + x) as usize * 4;
                img.pixels[i..i + 4].copy_from_slice(&p);
            }
        }
        let m = seg.mask(&img).unwrap();
        assert_eq!(m.0.len(), 256 * 256);
        assert!(m.0.iter().all(|v| (0.0..=1.0).contains(v)));
    }
    assert!(
        seg.mask(&RgbaImage {
            width: 0,
            height: 0,
            pixels: vec![]
        })
        .is_err()
    );
}

#[test]
fn frame_time_on_one_core() {
    let mut seg = SelfieSegmenter::load(&model_bytes()).unwrap();
    let frame = load_png("frame_00.png");
    for _ in 0..5 {
        seg.mask(&frame).unwrap();
    }
    // the minimum of many runs: the mean is dominated by whatever else the machine is doing
    let mut best = f64::MAX;
    for _ in 0..200 {
        let t = std::time::Instant::now();
        std::hint::black_box(seg.mask(&frame).unwrap());
        best = best.min(t.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!(
        "segmenter: best of 200 frames {best:.2} ms (target <= 8 ms, gate fails above 15 ms; debug builds are not measured)"
    );
    if !cfg!(debug_assertions) {
        assert!(best <= 15.0, "{best:.2} ms is over the 15 ms gate");
        if best > 8.0 {
            eprintln!("WARNING: over the 8 ms target");
        }
        // On a quiet machine pinned to one core (`taskset -c N`), `PA_MEDIA_STRICT_TIMING=1` makes the
        // 8 ms target itself the bar. Measured 2026-11-27 at load 8 on 16 threads: 7.57-7.64 ms.
        if std::env::var_os("PA_MEDIA_STRICT_TIMING").is_some() {
            assert!(best <= 8.0, "{best:.2} ms is over the 8 ms target");
        }
    }
}
