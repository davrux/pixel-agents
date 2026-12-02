#![allow(clippy::print_stderr, clippy::chunks_exact_to_as_chunks)]
//! The live half of CONFERENCE-90..92: a background filter on the published camera track, over a
//! real call (feature `bgfilter`, run through `tools/s3.sh`).
//!
//! 1. With the real `selfie_segmenter.tflite` and a camera that shows a photograph of a person,
//!    the filter is applied before the track is encoded: the local preview, and what the peer
//!    receives, are the composited frame, not the raw one.
//! 2. With a model that cannot be loaded (a forced segmenter failure), the filter falls back to
//!    `none` with a notice, and nothing else notices: the camera track keeps publishing and
//!    frames keep arriving at the peer, the microphone stays published and is still heard.

mod common;
mod imgcmp;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::*;
use pa_conference::capture::{CameraBackend, CameraSink, Capture};
use pa_conference::{BgFilter, CallEvent, CaptureError, composite_filter, cover_fit};
use pa_media::RgbaImage;
use serde_json::Value;

const SEG: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../pa-media/tests/fixtures/segment"
);
const MODEL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../client/public/mediapipe/selfie_segmenter.tflite"
);

/// A camera that shows one photograph, stretched to the size asked for.
struct PhotoCamera(RgbaImage);

struct Pump {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Capture for Pump {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        self.stop();
    }
}

impl CameraBackend for PhotoCamera {
    fn devices(&self) -> Vec<pa_audio::DeviceInfo> {
        vec![pa_audio::DeviceInfo {
            id: "photo".into(),
            label: "Photograph".into(),
            is_default: true,
        }]
    }

    fn open(
        &self,
        _id: Option<&str>,
        width: u32,
        height: u32,
        fps: u32,
        mut sink: CameraSink,
        _ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn Capture>, CaptureError> {
        let frame = cover_fit(&self.0, width, height);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let join = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                sink(frame.clone());
                std::thread::sleep(Duration::from_millis(1000 / u64::from(fps.max(1))));
            }
        });
        Ok(Box::new(Pump {
            stop,
            join: Some(join),
        }))
    }
}

fn mean_abs_diff(a: &RgbaImage, b: &RgbaImage) -> f64 {
    imgcmp::diff(a, b).0
}

fn photo() -> RgbaImage {
    imgcmp::load(&format!("{SEG}/frame_00.png"))
}

fn tokens() -> Option<(Vec<Value>, String)> {
    let path = std::env::var("PA_S3_TOKENS").ok()?;
    let sfu = std::env::var("PA_S3_LIVEKIT").ok()?;
    let t: Vec<Value> = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some((t, sfu))
}

fn as_image(f: &pa_conference::RgbaFrame) -> RgbaImage {
    RgbaImage {
        width: f.width,
        height: f.height,
        pixels: f.pixels.clone(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "live: needs the servers of tools/s3.sh (PA_S3_TOKENS)"]
async fn conference_90_92_filter_on_the_published_track_and_the_fallback() {
    let Some((tokens, _sfu)) = tokens() else {
        panic!(
            "s3_filter: PA_S3_TOKENS is not set; this live test is ignored by default, run it with tools/s3.sh"
        );
    };
    pa_net::livekit_transports(pa_net::tls::tofu_client_config_for(
        &pa_net::tls::TrustHandle::default(),
    ));
    let model: Arc<[u8]> = std::fs::read(MODEL)
        .expect("the vendored segmenter model")
        .into();
    let camera = Arc::new(PhotoCamera(photo())) as Arc<dyn CameraBackend>;

    // ---- 1. a working filter ------------------------------------------------------------------
    let m = model.clone();
    let cam = camera.clone();
    let a = start(&tokens[0], true, move |o| {
        o.camera = Some(cam);
        o.segmenter_model = Some(m);
        o.filter = BgFilter::Blue;
    });
    let b = start(&tokens[1], true, |_| {});
    assert!(
        a.log
            .wait(0, 40, state_is(|s| s.cam_on && s.mic_on))
            .await
            .is_some(),
        "A publishes"
    );
    assert!(
        !a.log
            .snapshot()
            .iter()
            .any(|e| matches!(e, CallEvent::FilterFellBack(_))),
        "the filter did not fall back: {:?}",
        a.log
            .snapshot()
            .iter()
            .filter(|e| matches!(e, CallEvent::Filter(_) | CallEvent::Notice(_)))
            .collect::<Vec<_>>()
    );
    assert_eq!(a.call.filter(), BgFilter::Blue);

    // What the compositor makes of that photograph at the camera size, computed here by the same
    // library code on the same model: the preview must be it (up to the frame the track sent).
    let raw = cover_fit(
        &photo(),
        pa_conference::options::CAMERA_CAPTURE.width,
        pa_conference::options::CAMERA_CAPTURE.height,
    );
    let mut want = raw.clone();
    {
        let mut seg = pa_media::segment::SelfieSegmenter::load(&model).expect("model loads");
        let mask = seg.mask(&raw).expect("mask");
        composite_filter(
            &mut want,
            Some(&mask.0),
            &BgFilter::Blue,
            BgFilter::Blue.generated_background().as_ref(),
        );
    }
    assert!(
        mean_abs_diff(&raw, &want) > 5.0,
        "the oracle frame really differs from the raw one"
    );

    let preview = a.call.video(None);
    preview.hide(false);
    let got = eventually(40, || {
        preview
            .latest()
            .filter(|f| f.width == want.width && mean_abs_diff(&as_image(f), &raw) > 5.0)
    })
    .await
    .expect("a filtered preview frame");
    let got = as_image(&got);
    let d = mean_abs_diff(&got, &want);
    println!(
        "preview vs offline composite: mean|d| {d:.3}; vs raw {:.3}",
        mean_abs_diff(&got, &raw)
    );
    assert!(
        d < 1.0,
        "the preview is the composited frame (mean |d| {d})"
    );

    // The peer gets the filtered picture through the encoder: closer to it than to the raw one.
    let view = b.call.video(Some(&a.identity));
    view.set_wanted(1280, 720);
    let seen = eventually(40, || view.latest().filter(|f| f.width >= 640))
        .await
        .expect("B receives A's camera");
    let seen = cover_fit(&as_image(&seen), want.width, want.height);
    let (to_want, to_raw) = (mean_abs_diff(&seen, &want), mean_abs_diff(&seen, &raw));
    println!("peer frame: to filtered {to_want:.2}, to raw {to_raw:.2}");
    assert!(to_want < to_raw, "the peer sees the filtered picture");
    a.call.leave();
    b.call.leave();
    drop((a, b));
    tokio::time::sleep(Duration::from_secs(2)).await;

    // ---- 2. a forced segmenter failure ------------------------------------------------------
    let cam = camera.clone();
    let a = start(&tokens[0], true, move |o| {
        o.camera = Some(cam);
        o.segmenter_model = Some(Arc::from(&b"this is not a tflite model"[..]));
        o.filter = BgFilter::Blur;
    });
    let b = start(&tokens[1], true, |_| {});
    let fell = a
        .log
        .wait(0, 40, |e| matches!(e, CallEvent::FilterFellBack(_)))
        .await
        .expect("the failure is reported");
    let CallEvent::FilterFellBack(text) = &a.log.snapshot()[fell] else {
        unreachable!()
    };
    println!("fallback notice: {text}");
    assert!(!text.is_empty());
    assert_eq!(a.call.filter(), BgFilter::None, "the filter is none");
    assert!(
        a.log
            .snapshot()
            .iter()
            .any(|e| matches!(e, CallEvent::Filter(BgFilter::None))),
        "and says so"
    );
    // ... and nothing else noticed: both tracks are up, the picture is the raw one, and audio flows.
    assert!(
        a.log
            .wait(
                0,
                40,
                state_is(|s| s.cam_on && s.mic_on && s.error.is_none())
            )
            .await
            .is_some(),
        "camera and microphone stay published"
    );
    let report = a.call.publish_report().await;
    assert!(report.iter().any(|p| p.source == "camera" && !p.muted));
    assert!(report.iter().any(|p| p.source == "microphone" && !p.muted));
    let preview = a.call.video(None);
    preview.hide(false);
    let frame = eventually(20, || preview.latest())
        .await
        .expect("preview frames keep coming");
    assert!(
        mean_abs_diff(&as_image(&frame), &raw) < 1.0,
        "the picture is the unfiltered camera"
    );
    let (view, before) = {
        let v = b.call.video(Some(&a.identity));
        v.set_wanted(1280, 720);
        let first = eventually(40, || v.latest().filter(|f| f.width > 0))
            .await
            .expect("B receives A");
        (v, first.seq)
    };
    assert!(
        eventually(20, || (view.seq() > before + 3).then_some(()))
            .await
            .is_some(),
        "frames keep arriving at the peer"
    );
    let feeder = {
        let audio = a.audio.clone();
        tokio::spawn(async move {
            let mut at = 0usize;
            loop {
                let chunk = speechy_tone(480, at);
                at += 480;
                let mut left = &chunk[..];
                while !left.is_empty() {
                    let n = audio.inject_capture(left);
                    left = &left[n..];
                    if n == 0 {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }
                tokio::time::sleep(Duration::from_millis(9)).await;
            }
        })
    };
    assert!(
        eventually(30, || {
            participants(&b.log)
                .iter()
                .any(|p| p.identity == a.identity && p.speaking && !p.mic_muted)
                .then_some(())
        })
        .await
        .is_some(),
        "the peer still hears A"
    );
    feeder.abort();
    a.call.leave();
    b.call.leave();
}
