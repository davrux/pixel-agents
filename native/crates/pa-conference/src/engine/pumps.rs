//! The local media pumps: microphone frames from pa-audio's capture chain into a LiveKit audio
//! source (through the voice gate), camera frames through the filter into a video source, screen
//! frames likewise. Each runs on a thread of its own and never blocks the call's task.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libwebrtc::audio_frame::AudioFrame;
use libwebrtc::audio_source::native::NativeAudioSource;
use libwebrtc::video_frame::{VideoFrame, VideoRotation};
use libwebrtc::video_source::native::NativeVideoSource;
use pa_audio::{EngineHandle, LIVEKIT_FRAME, MicTap};
use pa_media::RgbaImage;
use tokio::runtime::Handle;
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use super::convert;
use crate::capture::{CameraBackend, Capture, ScreenBackend, ScreenFrame};
use crate::decide::CaptureError;
use crate::gate::{FRAMES_PER_LEVEL, GateGain, LevelMeter, VoiceGate};
use crate::{BgFilter, VideoSlot};

/// What the pumps and the background starts tell the call's task.
pub(crate) enum Internal {
    /// The 0..1 meter value (every 50 ms while the microphone pump runs, 0 when it stops).
    MicLevel(f32),
    /// The filter failed on the camera thread; the text is the notice.
    #[cfg_attr(not(feature = "bgfilter"), allow(dead_code))]
    FilterFellBack(String),
    /// The screen capture of this generation ended by itself (CONFERENCE-131), or was refused
    /// before its first frame (the person cancelled the OS's picker).
    ScreenEnded(u64),
    /// The camera capture of this generation stopped by itself (unplugged, or only errors).
    CameraEnded(u64),
    /// The OS's camera list, enumerated off the call's task.
    Cameras(Vec<pa_audio::DeviceInfo>),
    /// The camera open that was started with this generation finished.
    CameraOpened {
        seq: u64,
        result: Result<Opened<Option<String>>, CaptureError>,
    },
    /// The camera switch started with this generation finished.
    CameraSwitched {
        seq: u64,
        id: String,
        result: Result<Box<dyn Capture>, CaptureError>,
    },
    /// The screen share start of this generation finished.
    ScreenOpened {
        seq: u64,
        result: Result<Opened<String>, CaptureError>,
    },
}

impl std::fmt::Debug for Internal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::MicLevel(_) => "MicLevel",
            Self::FilterFellBack(_) => "FilterFellBack",
            Self::ScreenEnded(_) => "ScreenEnded",
            Self::CameraEnded(_) => "CameraEnded",
            Self::Cameras(_) => "Cameras",
            Self::CameraOpened { .. } => "CameraOpened",
            Self::CameraSwitched { .. } => "CameraSwitched",
            Self::ScreenOpened { .. } => "ScreenOpened",
        };
        f.write_str(name)
    }
}

/// A capture that is running and has delivered its first frame, ready to be published. `what` is
/// the device asked for (the camera's requested id, the share's chosen source id).
pub(crate) struct Opened<T> {
    pub capture: Box<dyn Capture>,
    pub out: Arc<VideoOut>,
    pub size: (u32, u32),
    pub what: T,
}

/// Stops a capture off the call's task and waits for the device to be let go, but not for ever: a
/// camera driver that does not answer must not stop the call (the thread finishes on its own).
pub(crate) async fn release(cap: Box<dyn Capture>) {
    let h = tokio::task::spawn_blocking(move || drop(cap));
    let _ = tokio::time::timeout(Duration::from_secs(1), h).await;
}

/// A thread with a stop flag.
pub(crate) struct Worker {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    pub(crate) fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            j.thread().unpark();
            let _ = j.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Opens the capture chain through a tap and waits for the first frame, which is how "no
/// microphone" is told from "a microphone" (the engine opens its devices lazily and reports a
/// failure on its own event stream, not as a result). `last_error` is the app's window onto that
/// stream: a refusal in it is [`CaptureError::Denied`], anything else `Failed`.
pub(crate) async fn acquire_mic(
    audio: &EngineHandle,
    last_error: Option<&(dyn Fn() -> Option<String> + Send + Sync)>,
) -> Result<MicTap, CaptureError> {
    let tap = audio.mic_tap(LIVEKIT_FRAME);
    let deadline = Instant::now() + Duration::from_millis(1500);
    while tap.available() == 0 {
        if Instant::now() >= deadline {
            return Err(mic_failure(last_error.and_then(|f| f())));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(tap)
}

/// What a microphone that delivered nothing is called, given the engine's latest error text.
pub(crate) fn mic_failure(last: Option<String>) -> CaptureError {
    match last.map(|m| crate::decide::classify_open_error(&m)) {
        Some(CaptureError::Denied) => CaptureError::Denied,
        _ => CaptureError::Failed("device unavailable".into()),
    }
}

/// Starts the microphone pump over an acquired tap. `threshold` is the voice gate's, as `f32`
/// bits, readable at any time.
pub(crate) fn start_mic(
    mut tap: MicTap,
    source: NativeAudioSource,
    rt: Handle,
    threshold: Arc<AtomicU32>,
    internal: UnboundedSender<Internal>,
) -> Worker {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let join = std::thread::Builder::new()
        .name("pa-conf-mic".into())
        .spawn(move || {
            let mut frame = [0.0f32; LIVEKIT_FRAME];
            let mut pcm = [0i16; LIVEKIT_FRAME];
            let mut gate = VoiceGate::new();
            let mut gain = GateGain::new();
            let mut meter = LevelMeter::new();
            let t0 = Instant::now();
            let mut n = 0u32;
            while !flag.load(Ordering::Relaxed) {
                let mut got = false;
                while tap.pop(&mut frame) {
                    got = true;
                    meter.push(&frame);
                    let level = meter.level();
                    let thr = f32::from_bits(threshold.load(Ordering::Relaxed));
                    let open = gate.update(level, thr, t0.elapsed().as_secs_f64() * 1000.0);
                    gain.apply(open, &frame, &mut pcm);
                    let f = AudioFrame {
                        data: Cow::Borrowed(&pcm[..]),
                        sample_rate: 48_000,
                        num_channels: 1,
                        samples_per_channel: LIVEKIT_FRAME as u32,
                    };
                    let _ = rt.block_on(source.capture_frame(&f));
                    n += 1;
                    if n.is_multiple_of(FRAMES_PER_LEVEL) {
                        let _ = internal.send(Internal::MicLevel(meter.level()));
                    }
                    if flag.load(Ordering::Relaxed) {
                        break;
                    }
                }
                if !got {
                    std::thread::park_timeout(Duration::from_millis(5));
                }
            }
            let _ = internal.send(Internal::MicLevel(0.0));
        })
        .ok();
    Worker { stop, join }
}

/// What the camera and screen sinks share with the call's task.
pub(crate) struct VideoOut {
    /// The LiveKit source frames are pushed into, once the track exists.
    pub source: Mutex<Option<NativeVideoSource>>,
    /// Told the size of the first frame (to publish with the right encodings).
    pub first: Mutex<Option<oneshot::Sender<(u32, u32)>>>,
    /// The local preview.
    pub preview: VideoSlot,
}

impl VideoOut {
    pub(crate) fn new(preview: VideoSlot) -> (Arc<Self>, oneshot::Receiver<(u32, u32)>) {
        let (tx, rx) = oneshot::channel();
        (
            Arc::new(Self {
                source: Mutex::new(None),
                first: Mutex::new(Some(tx)),
                preview,
            }),
            rx,
        )
    }

    /// The capture ended before its first frame: whoever waits for it hears at once.
    pub(crate) fn fail(&self) {
        drop(self.first.lock().ok().and_then(|mut g| g.take()));
    }

    fn announce(&self, w: u32, h: u32) {
        if let Some(tx) = self.first.lock().ok().and_then(|mut g| g.take()) {
            let _ = tx.send((w, h));
        }
    }

    fn push(&self, buf: libwebrtc::video_frame::I420Buffer) {
        let src = self.source.lock().ok().and_then(|g| g.clone());
        if let Some(src) = src {
            let _ = src.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buf));
        }
    }
}

/// The wanted filter, set by the call's task and read by the camera thread.
pub(crate) struct FilterCtl {
    pub want: BgFilter,
    pub custom: Option<RgbaImage>,
    pub generation: u64,
    #[cfg_attr(not(feature = "bgfilter"), allow(dead_code))]
    pub model: Option<Arc<[u8]>>,
}

/// Opens a camera with the filter pipeline between it and LiveKit.
pub(crate) fn open_camera(
    backend: &dyn CameraBackend,
    id: Option<&str>,
    out: Arc<VideoOut>,
    filter: Arc<Mutex<FilterCtl>>,
    internal: UnboundedSender<Internal>,
    seq: u64,
) -> Result<Box<dyn Capture>, CaptureError> {
    let ended_tx = internal.clone();
    let ended_out = out.clone();
    #[cfg(feature = "bgfilter")]
    let mut state: (Option<crate::filter::pipeline::FilterPipeline>, u64) = (None, u64::MAX);
    #[cfg(not(feature = "bgfilter"))]
    let _ = (&filter, &internal);
    let cap = crate::options::CAMERA_CAPTURE;
    backend.open(
        id,
        cap.width,
        cap.height,
        cap.max_framerate as u32,
        Box::new(move |#[allow(unused_mut)] mut frame: RgbaImage| {
            #[cfg(feature = "bgfilter")]
            {
                let (pipeline, applied) = &mut state;
                let mut changed = None;
                let mut want = BgFilter::None;
                if let Ok(c) = filter.lock() {
                    want = c.want;
                    if c.generation != *applied {
                        *applied = c.generation;
                        changed = Some((c.custom.clone(), c.model.clone()));
                    }
                }
                if let Some((custom, model)) = changed {
                    let p = pipeline
                        .get_or_insert_with(|| crate::filter::pipeline::FilterPipeline::new(model));
                    p.set_custom_background(custom);
                    if let Err(note) = p.select(want) {
                        let _ = internal.send(Internal::FilterFellBack(note));
                    }
                }
                if want != BgFilter::None
                    && let Some(p) = pipeline.as_mut()
                    && let Err(note) = p.process(&mut frame)
                {
                    let _ = internal.send(Internal::FilterFellBack(note));
                }
            }
            let (w, h) = (frame.width, frame.height);
            if !out.preview.is_hidden() {
                out.preview.publish(w, h, frame.pixels.clone());
            }
            out.announce(w, h);
            out.push(convert::rgba_to_i420(&frame.pixels, w, h));
        }),
        Box::new(move || {
            ended_out.fail();
            let _ = ended_tx.send(Internal::CameraEnded(seq));
        }),
    )
}

/// Opens a screen capture feeding a video source (scaled to fit 1080p).
pub(crate) fn open_screen(
    backend: &dyn ScreenBackend,
    id: &str,
    fps: u32,
    out: Arc<VideoOut>,
    internal: UnboundedSender<Internal>,
    seq: u64,
) -> Result<Box<dyn Capture>, CaptureError> {
    let ended = internal.clone();
    let ended_out = out.clone();
    backend.start(
        id,
        fps,
        Box::new(move |f: ScreenFrame| {
            if f.width == 0
                || f.height == 0
                || f.bgra.len() != f.width as usize * f.height as usize * 4
            {
                return;
            }
            // The preview is the capture itself (RGBA for the UI).
            if !out.preview.is_hidden() {
                let mut rgba = f.bgra.clone();
                for px in rgba.chunks_exact_mut(4) {
                    px.swap(0, 2);
                    px[3] = 255;
                }
                out.preview.publish(f.width, f.height, rgba);
            }
            let (max_w, max_h, _) = crate::options::SCREEN_CAPTURE;
            let buf = convert::fit_i420(
                convert::bgra_to_i420(&f.bgra, f.width, f.height),
                max_w,
                max_h,
            );
            use libwebrtc::video_frame::VideoBuffer;
            out.announce(buf.width(), buf.height());
            out.push(buf);
        }),
        Box::new(move || {
            ended_out.fail();
            let _ = ended.send(Internal::ScreenEnded(seq));
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_42_a_microphone_refusal_in_the_engines_error_text_is_denied() {
        assert_eq!(
            mic_failure(Some("microphone: Access Denied by the system".into())),
            CaptureError::Denied
        );
        assert_eq!(
            mic_failure(Some("microphone: device busy".into())),
            CaptureError::Failed("device unavailable".into())
        );
        assert_eq!(
            mic_failure(None),
            CaptureError::Failed("device unavailable".into())
        );
    }

    #[tokio::test]
    async fn a_capture_that_ends_before_its_first_frame_wakes_the_waiter_at_once() {
        let (out, first) = VideoOut::new(VideoSlot::default());
        out.fail();
        assert!(first.await.is_err(), "no size will ever come");
    }

    struct Slow;
    impl Capture for Slow {
        fn stop(&mut self) {
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    impl Drop for Slow {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// A camera driver that never lets go cannot stop the call: `release` gives up after a second.
    #[tokio::test]
    async fn releasing_a_hung_capture_does_not_hang_the_caller() {
        let t = Instant::now();
        release(Box::new(Slow)).await;
        assert!(
            t.elapsed() < Duration::from_millis(1800),
            "{:?}",
            t.elapsed()
        );
    }
}
