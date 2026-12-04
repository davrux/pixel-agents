//! The platform camera (feature `camera`): `nokhwa` 0.10.11 on V4L2 (Linux), AVFoundation (macOS)
//! and Media Foundation (Windows), behind [`CameraBackend`] like every other source.
//!
//! Listing never opens a device (CONFERENCE-80). A camera is asked for MJPEG at the requested size
//! and rate (`Closest`), because a webcam's raw formats top out at a few frames per second at 720p
//! over USB 2, and decoded to RGBA on the capture thread; the frame size is whatever the device
//! agreed to, and everything downstream takes any size.
//!
//! MJPEG is decoded here, with the pure-Rust decoder of the `image` crate, and not by nokhwa:
//! nokhwa's own decoder is mozjpeg, whose libjpeg symbols collide with the libjpeg-turbo inside
//! libwebrtc at link time (`duplicate symbol: jpeg_natural_order`), so a build with both `livekit`
//! and `camera` did not link at all while that was on. nokhwa is therefore built without its
//! `decoding` feature (workspace `Cargo.toml`); every other raw format still goes through its
//! converters.
//!
//! Consent: macOS asks the person the first time (AVFoundation), through nokhwa's
//! `nokhwa_initialize`, which [`request_consent`] drives; a refusal there, and a `Permission denied`
//! from V4L2, are [`CaptureError::Denied`] so the notice carries the OS's hint (CONFERENCE-42, 46).
//!
//! A camera that stops by itself (unplugged, or it only returns errors) calls the `ended` callback
//! of [`CameraBackend::open`], and the call turns the camera off and says so.
//!
//! macOS and Windows are not built or run on this machine: `nokhwa`'s AVFoundation and Media
//! Foundation backends are reached through target-specific dependencies and are reported
//! unverified in `native/docs/OPEN.md`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::lk::media::RgbaImage;
use nokhwa::Camera;
use nokhwa::pixel_format::RgbAFormat;
use nokhwa::utils::{
    ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution,
};
use pa_audio::DeviceInfo;

use crate::lk::capture::{CameraBackend, CameraSink, Capture};
use crate::lk::decide::CaptureError;

/// The platform's cameras through nokhwa.
#[derive(Debug, Clone, Copy, Default)]
pub struct NokhwaCamera;

/// One camera as the OS lists it: index, name.
type Listed = (String, String);

/// A camera can be listed more than once: V4L2 registers a capture node and a metadata node (and
/// sometimes a second capture node) for one device, all under the same name. The first node of a
/// name is the capture node (the driver registers it first), so that is the one kept; the order of
/// the rest is the OS's.
pub fn one_node_per_camera(listed: Vec<Listed>) -> Vec<Listed> {
    let mut sorted = listed;
    // Numeric index order where the ids are numbers (V4L2, AVFoundation), the OS's otherwise.
    sorted.sort_by_key(|(id, _)| id.parse::<u32>().unwrap_or(u32::MAX));
    let mut seen = std::collections::HashSet::new();
    sorted
        .into_iter()
        .filter(|(_, name)| seen.insert(name.clone()))
        .collect()
}

fn listed() -> Vec<Listed> {
    nokhwa::query(ApiBackend::Auto)
        .map(|v| v.into_iter().map(|c| (c.index().as_string(), c.human_name())).collect())
        .unwrap_or_default()
}

fn index_of(id: &str) -> CameraIndex {
    id.parse::<u32>()
        .map_or_else(|_| CameraIndex::String(id.to_owned()), CameraIndex::Index)
}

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

/// The cameras a capture thread of this process holds, by device id. A V4L2 device opened a second
/// time while its last owner is still letting go does not refuse: the open succeeds and then
/// delivers no picture. So walking straight from one meeting area into the next (the old call
/// releases in the background, about two seconds) left the new call with a dead camera. A capture
/// therefore claims its device here, and the next one waits for the claim to go.
static HELD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static RELEASED: std::sync::Condvar = std::sync::Condvar::new();
/// How long a new capture waits for the last one to let go of the device.
const CLAIM_WAIT: Duration = Duration::from_secs(6);

/// A claim on a device, released on drop (after the stream is stopped).
struct Claim(String);

impl Claim {
    /// Waits until no other capture of this process holds `id`, up to `wait` or until `stop`.
    fn take(id: &str, wait: Duration, stop: &AtomicBool) -> Claim {
        let deadline = std::time::Instant::now() + wait;
        let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
        let mut logged = false;
        while held.iter().any(|h| h == id) && !stop.load(Ordering::Relaxed) {
            let now = std::time::Instant::now();
            if now >= deadline {
                tracing::warn!("camera: the last capture still holds {id}, opening anyway");
                break;
            }
            if !logged {
                tracing::info!("camera: waiting for the last capture to release {id}");
                logged = true;
            }
            let step = (deadline - now).min(Duration::from_millis(100));
            held = RELEASED.wait_timeout(held, step).unwrap_or_else(|p| p.into_inner()).0;
        }
        held.push(id.to_owned());
        Claim(id.to_owned())
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = held.iter().position(|h| *h == self.0) {
            held.remove(i);
        }
        RELEASED.notify_all();
    }
}

/// How often, and how far apart, a busy camera is asked again (3 s in all; see `open`).
const BUSY_RETRIES: u32 = 15;
const BUSY_PAUSE: Duration = Duration::from_millis(200);

/// An open error that means another capture still holds the device (EBUSY on V4L2, the
/// "in use" wording of AVFoundation and Media Foundation).
fn is_busy(msg: &str) -> bool {
    let l = msg.to_lowercase();
    ["busy", "in use", "ebusy"].iter().any(|m| l.contains(m))
}

/// Consecutive frames that may fail before the camera counts as dead (about 1.2 s).
const MAX_FAILURES: u32 = 60;

/// An error text that means the device is gone for good: no point waiting for 60 more.
fn is_fatal(msg: &str) -> bool {
    let l = msg.to_lowercase();
    ["no such device", "enodev", "disconnected", "no device"]
        .iter()
        .any(|m| l.contains(m))
}

/// One frame of whatever format the camera delivers, as RGBA.
///
/// MJPEG goes through the `image` crate's pure-Rust decoder (see the module note); the raw formats
/// (YUYV, NV12, BGR...) go through nokhwa's converters.
pub fn decode_frame(format: FrameFormat, data: &[u8], res: Resolution) -> Result<RgbaImage, String> {
    if format == FrameFormat::MJPEG {
        let img = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        return Ok(RgbaImage {
            width: img.width(),
            height: img.height(),
            pixels: img.into_raw(),
        });
    }
    let buf = nokhwa::Buffer::new(res, data, format);
    let img = buf.decode_image::<RgbAFormat>().map_err(|e| e.to_string())?;
    Ok(RgbaImage {
        width: img.width(),
        height: img.height(),
        pixels: img.into_raw(),
    })
}

/// How a capture loop ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PumpEnd {
    /// `stop` was set.
    Stopped,
    /// The device stopped delivering; the text is the last error.
    Died(String),
}

/// The capture loop, over any source of frames: delivers decoded frames to the sink until `stop`,
/// and ends with [`PumpEnd::Died`] when the device only fails (a corrupt MJPEG frame now and then
/// is normal on a USB camera, 60 in a row is not).
pub(crate) fn pump(
    mut next: impl FnMut() -> Result<nokhwa::Buffer, String>,
    stop: &AtomicBool,
    sink: &mut CameraSink,
    mut pause: impl FnMut(Duration),
) -> PumpEnd {
    let mut failures = 0u32;
    while !stop.load(Ordering::Relaxed) {
        let got = next().and_then(|b| decode_frame(b.source_frame_format(), b.buffer(), b.resolution()));
        match got {
            Ok(img) => {
                failures = 0;
                sink(img);
            }
            Err(e) => {
                failures += 1;
                if failures > MAX_FAILURES || is_fatal(&e) {
                    return PumpEnd::Died(e);
                }
                pause(Duration::from_millis(20));
            }
        }
    }
    PumpEnd::Stopped
}

/// The OS's camera consent (macOS asks the person the first time; everywhere else `check` is
/// already true). `init` starts the prompt and hands its answer to the callback; the answer is
/// waited for here, so this belongs on a thread that may block.
pub fn request_consent(
    check: impl Fn() -> bool,
    init: impl FnOnce(Box<dyn Fn(bool) + Send + Sync>),
    timeout: Duration,
) -> Result<(), CaptureError> {
    if check() {
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let tx = std::sync::Mutex::new(tx);
    init(Box::new(move |ok| {
        if let Ok(t) = tx.lock() {
            let _ = t.send(ok);
        }
    }));
    match rx.recv_timeout(timeout) {
        Ok(true) => Ok(()),
        Ok(false) => Err(CaptureError::Denied),
        Err(_) => Err(CaptureError::Failed(
            "the camera permission prompt was not answered".into(),
        )),
    }
}

impl CameraBackend for NokhwaCamera {
    fn devices(&self) -> Vec<DeviceInfo> {
        one_node_per_camera(listed())
            .into_iter()
            .enumerate()
            .map(|(i, (id, label))| DeviceInfo {
                id,
                label,
                is_default: i == 0,
            })
            .collect()
    }

    fn open(
        &self,
        id: Option<&str>,
        width: u32,
        height: u32,
        fps: u32,
        mut sink: CameraSink,
        ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn Capture>, CaptureError> {
        request_consent(nokhwa::nokhwa_check, nokhwa::nokhwa_initialize, Duration::from_secs(60))?;
        let id = match id {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => one_node_per_camera(listed())
                .into_iter()
                .next()
                .map(|(id, _)| id)
                .ok_or_else(|| CaptureError::Failed("no camera found".into()))?,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let join = std::thread::Builder::new()
            .name("pa-conf-camera".into())
            .spawn(move || {
                // The camera is created on this thread and never leaves it.
                let _claim = Claim::take(&id, CLAIM_WAIT, &flag);
                let want = CameraFormat::new(Resolution::new(width, height), FrameFormat::MJPEG, fps);
                let attempt = || -> Result<Camera, String> {
                    let format = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::Closest(want));
                    let mut cam = Camera::new(index_of(&id), format).map_err(|e| e.to_string())?;
                    cam.open_stream().map_err(|e| e.to_string())?;
                    Ok(cam)
                };
                // The claim covers this process; another application (or a capture the claim
                // gave up waiting for) can still hold the device, and then the open answers
                // "busy". Such a device is asked again for a while instead of failing the camera.
                let mut tries = 0;
                let mut cam = loop {
                    match attempt() {
                        Ok(c) => break c,
                        Err(e) if is_busy(&e) && tries < BUSY_RETRIES && !flag.load(Ordering::Relaxed) => {
                            if tries == 0 {
                                tracing::debug!("camera: busy, waiting for it ({e})");
                            }
                            tries += 1;
                            std::thread::sleep(BUSY_PAUSE);
                        }
                        Err(e) => {
                            tracing::warn!("camera: open failed after {tries} retries: {e}");
                            let _ = ready_tx.send(Err(e));
                            return;
                        }
                    }
                };
                let _ = ready_tx.send(Ok(()));
                let end = pump(
                    || cam.frame().map_err(|e| e.to_string()),
                    &flag,
                    &mut sink,
                    std::thread::sleep,
                );
                let _ = cam.stop_stream();
                drop(cam);
                tracing::debug!("camera: device released");
                if matches!(end, PumpEnd::Died(_)) {
                    ended();
                }
            })
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        // The claim may wait for the last capture (CLAIM_WAIT) before the open itself.
        match ready_rx.recv_timeout(CLAIM_WAIT + Duration::from_secs(8)) {
            Ok(Ok(())) => Ok(Box::new(Pump { stop, join: Some(join) })),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(crate::lk::decide::classify_open_error(&e))
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                // The thread is left to finish opening on its own; it sees the flag and exits.
                Err(CaptureError::Failed("the camera did not start".into()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(id: &str, name: &str) -> Listed {
        (id.to_owned(), name.to_owned())
    }

    #[test]
    fn a_capture_waits_until_the_last_one_released_its_device() {
        let stop = AtomicBool::new(false);
        let first = Claim::take("test-cam-a", Duration::from_secs(1), &stop);
        let t0 = std::time::Instant::now();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(first);
        });
        let second = Claim::take("test-cam-a", Duration::from_secs(2), &stop);
        assert!(t0.elapsed() >= Duration::from_millis(140));
        release.join().unwrap();
        // Another device does not wait.
        let t1 = std::time::Instant::now();
        let other = Claim::take("test-cam-b", Duration::from_secs(2), &stop);
        assert!(t1.elapsed() < Duration::from_millis(100));
        drop((second, other));
    }

    #[test]
    fn a_camera_still_held_by_the_last_call_counts_as_busy() {
        assert!(is_busy("Could not open device: Device or resource busy (os error 16)"));
        assert!(is_busy("The device is in use by another application"));
        assert!(!is_busy("No such device"));
        assert!(!is_busy("Permission denied"));
    }

    #[test]
    fn conference_80_a_camera_listed_twice_by_its_nodes_is_one_camera() {
        // The listing of a real machine: capture and metadata nodes, in the OS's order.
        let got = one_node_per_camera(vec![
            l("5", "HD Pro Webcam C920"),
            l("4", "HD Pro Webcam C920"),
            l("3", "FHD WebCam: IR Camera"),
            l("2", "FHD WebCam: IR Camera"),
            l("1", "FHD WebCam: FHD WebCam"),
            l("0", "FHD WebCam: FHD WebCam"),
        ]);
        assert_eq!(
            got,
            vec![
                l("0", "FHD WebCam: FHD WebCam"),
                l("2", "FHD WebCam: IR Camera"),
                l("4", "HD Pro Webcam C920"),
            ]
        );
    }

    #[test]
    fn conference_80_non_numeric_ids_keep_the_os_order_and_still_dedupe_by_name() {
        // AVFoundation and Media Foundation ids are strings: they keep the OS's order, and the
        // same name twice is still one entry (their duplicates do not exist; this is the cost of
        // the V4L2 rule and is recorded in OPEN.md).
        let got = one_node_per_camera(vec![l("uid-a", "Cam"), l("uid-b", "Cam")]);
        assert_eq!(got, vec![l("uid-a", "Cam")]);
    }

    fn jpeg_of(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        for p in img.pixels_mut() {
            *p = image::Rgb(rgb);
        }
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
            .encode_image(&img)
            .unwrap();
        out
    }

    fn jpeg_buffer(w: u32, h: u32, rgb: [u8; 3]) -> nokhwa::Buffer {
        nokhwa::Buffer::new(Resolution::new(w, h), &jpeg_of(w, h, rgb), FrameFormat::MJPEG)
    }

    #[test]
    fn conference_42_an_mjpeg_frame_decodes_to_rgba_without_mozjpeg() {
        let img = decode_frame(
            FrameFormat::MJPEG,
            &jpeg_of(64, 48, [200, 40, 40]),
            Resolution::new(64, 48),
        )
        .unwrap();
        assert_eq!((img.width, img.height, img.pixels.len()), (64, 48, 64 * 48 * 4));
        let px = &img.pixels[(24 * 64 + 32) * 4..][..4];
        assert!(px[0] > 180 && px[1] < 70 && px[2] < 70 && px[3] == 255, "{px:?}");
        assert!(decode_frame(FrameFormat::MJPEG, b"not a jpeg", Resolution::new(2, 2)).is_err());
    }

    #[test]
    fn conference_42_a_raw_yuyv_frame_decodes_too() {
        // 4x2 grey (Y=128, U=V=128), two bytes per pixel.
        let data = vec![128u8; 4 * 2 * 2];
        let img = decode_frame(FrameFormat::YUYV, &data, Resolution::new(4, 2)).unwrap();
        assert_eq!((img.width, img.height), (4, 2));
        for c in img.pixels.chunks_exact(4) {
            assert!(
                (100..160).contains(&c[0]) && (100..160).contains(&c[1]) && c[3] == 255,
                "{c:?}"
            );
        }
    }

    #[test]
    fn the_capture_loop_delivers_decoded_frames_until_stopped() {
        let stop = AtomicBool::new(false);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut sink: CameraSink = Box::new(move |f| {
            let _ = tx.send(f);
        });
        let mut n = 0;
        let end = pump(
            || {
                n += 1;
                if n >= 5 {
                    stop.store(true, Ordering::Relaxed);
                }
                Ok(jpeg_buffer(32, 24, [10, 200, 10]))
            },
            &stop,
            &mut sink,
            |_| {},
        );
        assert_eq!(end, PumpEnd::Stopped);
        let frames: Vec<_> = rx.try_iter().collect();
        assert_eq!(frames.len(), 5, "five frames before the stop took hold");
        assert!(frames.iter().all(|f| (f.width, f.height) == (32, 24)));
    }

    #[test]
    fn conference_46_a_camera_that_only_fails_ends_instead_of_freezing_the_tile() {
        let stop = AtomicBool::new(false);
        let mut sink: CameraSink = Box::new(|_| {});
        let mut calls = 0u32;
        let mut pauses = 0u32;
        let end = pump(
            || {
                calls += 1;
                Err("timed out".to_string())
            },
            &stop,
            &mut sink,
            |_| pauses += 1,
        );
        assert_eq!(end, PumpEnd::Died("timed out".into()));
        assert_eq!(calls, MAX_FAILURES + 1);
        assert_eq!(pauses, MAX_FAILURES);
    }

    #[test]
    fn a_vanished_device_ends_at_once_and_a_good_frame_resets_the_count() {
        let stop = AtomicBool::new(false);
        let mut sink: CameraSink = Box::new(|_| {});
        let end = pump(
            || Err("ioctl: No such device (os error 19)".into()),
            &stop,
            &mut sink,
            |_| {},
        );
        assert!(matches!(end, PumpEnd::Died(_)));

        // 50 bad frames, one good, 50 bad, then the stop: never reaches 60 in a row.
        let mut i = 0u32;
        let stop2 = AtomicBool::new(false);
        let end = pump(
            || {
                i += 1;
                if i > 101 {
                    stop2.store(true, Ordering::Relaxed);
                }
                if i == 51 {
                    Ok(jpeg_buffer(16, 16, [1, 2, 3]))
                } else {
                    Err("corrupt".into())
                }
            },
            &stop2,
            &mut sink,
            |_| {},
        );
        assert_eq!(end, PumpEnd::Stopped);
    }

    #[test]
    fn conference_46_consent_is_asked_once_and_a_refusal_is_denied() {
        let t = Duration::from_secs(2);
        // Already allowed: the prompt is never started.
        let r = request_consent(|| true, |_| panic!("no prompt needed"), t);
        assert_eq!(r, Ok(()));
        // Not yet: the prompt answers yes or no through its callback, possibly from another thread.
        let yes = request_consent(
            || false,
            |cb| {
                std::thread::spawn(move || cb(true));
            },
            t,
        );
        assert_eq!(yes, Ok(()));
        let no = request_consent(|| false, |cb| cb(false), t);
        assert_eq!(no, Err(CaptureError::Denied));
        // Nobody answers: a failure, not a hang.
        let silent = request_consent(|| false, |_| {}, Duration::from_millis(50));
        assert!(matches!(silent, Err(CaptureError::Failed(_))));
    }
}
