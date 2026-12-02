//! Where video comes from: the camera and the screen, each behind a trait so a platform backend
//! (nokhwa for cameras, libwebrtc's `DesktopCapturer` for screens) and the synthetic sources of
//! the tests and of a machine with neither are interchangeable (conference.md 7.2, 7.4).
//!
//! Also the screen-source policy of SHELL-25 / CONFERENCE-110, 111, 113, which is a pure function
//! and does not need a capturer to be tested.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pa_audio::DeviceInfo;
use pa_media::RgbaImage;

/// A source the OS offers for sharing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenSourceInfo {
    /// Backend id; `screen:<n>` for a whole screen, `window:<n>` for a window, as Electron's
    /// `desktopCapturer` names them (the policy below only looks at the `screen:` prefix).
    pub id: String,
    /// Title shown by a picker.
    pub title: String,
}

impl ScreenSourceInfo {
    /// Whether this is a whole screen.
    pub fn is_screen(&self) -> bool {
        self.id.starts_with("screen:")
    }
}

/// `selectScreenSource` (`desktop/src/main.ts`): the pending one-shot choice if it is still among
/// the current sources, else the first `screen:` source, else the first source of any kind.
pub fn select_screen_source<'a>(
    pending: Option<&str>,
    sources: &'a [ScreenSourceInfo],
) -> Option<&'a ScreenSourceInfo> {
    pending
        .and_then(|id| sources.iter().find(|s| s.id == id))
        .or_else(|| sources.iter().find(|s| s.is_screen()))
        .or_else(|| sources.first())
}

/// The one-shot pending choice of `pickScreenSource` and the display-media handler that consumes
/// it (SHELL-25).
#[derive(Debug, Clone, Default)]
pub struct ScreenPicker {
    pending: Option<String>,
}

impl ScreenPicker {
    /// `pickScreenSource()`: an error or no source gives `None`; otherwise the first source,
    /// remembered as the pending choice. (No list is shown: "first source" IS the picker.)
    pub fn pick(&mut self, sources: Result<&[ScreenSourceInfo], ()>) -> Option<String> {
        let first = sources.ok().and_then(|s| s.first())?;
        self.pending = Some(first.id.clone());
        Some(first.id.clone())
    }

    /// An explicit choice (a native picker the owner offers, D-2): the same one-shot slot.
    pub fn choose(&mut self, id: impl Into<String>) {
        self.pending = Some(id.into());
    }

    /// The display-media request: selects with [`select_screen_source`] and clears the pending
    /// id regardless of the outcome, including a failed enumeration (`None` is a denial).
    pub fn request(
        &mut self,
        sources: Result<&[ScreenSourceInfo], ()>,
    ) -> Option<ScreenSourceInfo> {
        let pending = self.pending.take();
        let sources = sources.ok()?;
        select_screen_source(pending.as_deref(), sources).cloned()
    }

    /// The pending id (tests).
    pub fn pending(&self) -> Option<&str> {
        self.pending.as_deref()
    }
}

/// A running capture. Dropping it stops it.
pub trait Capture: Send {
    /// Stops the capture and joins its thread. Idempotent.
    fn stop(&mut self);
}

/// A camera frame sink: called on the capture thread.
pub type CameraSink = Box<dyn FnMut(RgbaImage) + Send>;

/// A screen frame: tightly packed BGRA (libwebrtc's `ARGB`), the format capturers produce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenFrame {
    /// Width px.
    pub width: u32,
    /// Height px.
    pub height: u32,
    /// `width * height * 4` bytes, B G R A.
    pub bgra: Vec<u8>,
}

/// A screen frame sink.
pub type ScreenSink = Box<dyn FnMut(ScreenFrame) + Send>;

/// Cameras (conference.md 7.2): listing never asks for a permission (CONFERENCE-80).
pub trait CameraBackend: Send + Sync {
    /// The cameras present. May block (the OS enumerates synchronously): the engine calls it off the
    /// call's task.
    fn devices(&self) -> Vec<DeviceInfo>;
    /// Opens a camera (`None` = the default one) at about `width` x `height` and `fps`. The sink
    /// receives RGBA frames on a thread of the backend's own. The error text is shown after
    /// `No camera: `. `ended` fires once when the camera stops by itself (unplugged, or it only
    /// returns errors). May block for seconds (a consent prompt, a slow device): the engine calls
    /// it off the call's task.
    fn open(
        &self,
        id: Option<&str>,
        width: u32,
        height: u32,
        fps: u32,
        sink: CameraSink,
        ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn Capture>, crate::CaptureError>;
}

/// Screens and windows (conference.md 7.4).
pub trait ScreenBackend: Send + Sync {
    /// The sources on offer; `Err` when they cannot be listed.
    fn sources(&self) -> Result<Vec<ScreenSourceInfo>, String>;
    /// Starts capturing `id` at about `fps`. May block for as long as the person takes to answer
    /// the OS's picker: the engine calls it off the call's task. `ended` fires once when the backend ends the capture
    /// by itself (the user pressed the system's stop, the window closed): CONFERENCE-131.
    fn start(
        &self,
        id: &str,
        fps: u32,
        sink: ScreenSink,
        ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn Capture>, crate::CaptureError>;
}

/// A thread that calls `tick` every `period` until stopped.
struct Ticker {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Ticker {
    fn spawn(name: &str, period: Duration, mut tick: impl FnMut(u64) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let join = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut n = 0u64;
                let mut next = std::time::Instant::now();
                while !flag.load(Ordering::Relaxed) {
                    tick(n);
                    n += 1;
                    next += period;
                    let now = std::time::Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else {
                        next = now;
                    }
                }
            })
            .ok();
        Self { stop, join }
    }
}

impl Capture for Ticker {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A test-pattern camera: colour bars with a moving bar and a frame counter, at any size. It is
/// what the headless gate publishes ("a synthetic video source") and what a machine without a
/// camera could offer; it is never the default of a shipped build.
#[derive(Debug, Clone, Default)]
pub struct SyntheticCamera;

/// Paints frame `n` of the test pattern.
pub fn test_pattern(width: u32, height: u32, n: u64) -> RgbaImage {
    const BARS: [[u8; 3]; 7] = [
        [235, 235, 235],
        [235, 235, 16],
        [16, 235, 235],
        [16, 235, 16],
        [235, 16, 235],
        [235, 16, 16],
        [16, 16, 235],
    ];
    let mut img = RgbaImage::new(width, height);
    let bar_w = (width as usize / BARS.len()).max(1);
    let sweep = (n as usize * 8) % (width as usize).max(1);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let mut c = BARS[(x / bar_w).min(BARS.len() - 1)];
            if x >= sweep && x < sweep + 8 {
                c = [0, 0, 0];
            }
            if y > height as usize * 3 / 4 {
                let g = (x * 255 / (width as usize).max(1)) as u8;
                c = [g, g, g];
            }
            let i = (y * width as usize + x) * 4;
            img.pixels[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    img
}

impl CameraBackend for SyntheticCamera {
    fn devices(&self) -> Vec<DeviceInfo> {
        vec![DeviceInfo {
            id: "synthetic".into(),
            label: "Test pattern".into(),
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
    ) -> Result<Box<dyn Capture>, crate::CaptureError> {
        let period = Duration::from_micros(1_000_000 / u64::from(fps.max(1)));
        Ok(Box::new(Ticker::spawn(
            "pa-conf-synth-cam",
            period,
            move |n| {
                sink(test_pattern(width, height, n));
            },
        )))
    }
}

/// A synthetic screen of one fixed size: what a headless gate shares.
#[derive(Debug, Clone)]
pub struct SyntheticScreen {
    /// Width px.
    pub width: u32,
    /// Height px.
    pub height: u32,
}

impl Default for SyntheticScreen {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
        }
    }
}

impl ScreenBackend for SyntheticScreen {
    fn sources(&self) -> Result<Vec<ScreenSourceInfo>, String> {
        Ok(vec![ScreenSourceInfo {
            id: "screen:0".into(),
            title: "Synthetic screen".into(),
        }])
    }

    fn start(
        &self,
        _id: &str,
        fps: u32,
        mut sink: ScreenSink,
        _ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn Capture>, crate::CaptureError> {
        let (w, h) = (self.width, self.height);
        let period = Duration::from_micros(1_000_000 / u64::from(fps.max(1)));
        Ok(Box::new(Ticker::spawn(
            "pa-conf-synth-screen",
            period,
            move |n| {
                let rgba = test_pattern(w, h, n);
                let mut bgra = rgba.pixels;
                for px in bgra.chunks_exact_mut(4) {
                    px.swap(0, 2);
                }
                sink(ScreenFrame {
                    width: w,
                    height: h,
                    bgra,
                });
            },
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(id: &str) -> ScreenSourceInfo {
        ScreenSourceInfo {
            id: id.into(),
            title: id.into(),
        }
    }

    #[test]
    fn shell_25_default_is_the_first_screen_else_the_first_source() {
        let mut p = ScreenPicker::default();
        let s = [src("window:1"), src("screen:2"), src("screen:3")];
        assert_eq!(p.request(Ok(&s)).unwrap().id, "screen:2");
        let only_windows = [src("window:1"), src("window:2")];
        assert_eq!(p.request(Ok(&only_windows)).unwrap().id, "window:1");
        assert_eq!(p.request(Ok(&[])), None, "no source: denied");
        assert_eq!(p.request(Err(())), None, "enumeration failed: denied");
    }

    #[test]
    fn shell_25_pick_remembers_the_first_source_one_shot() {
        let mut p = ScreenPicker::default();
        let s = [src("window:1"), src("screen:2")];
        assert_eq!(p.pick(Ok(&s)), Some("window:1".into()));
        assert_eq!(p.pending(), Some("window:1"));
        assert_eq!(
            p.request(Ok(&s)).unwrap().id,
            "window:1",
            "the pending id wins"
        );
        assert_eq!(p.pending(), None, "and is consumed");
        assert_eq!(p.request(Ok(&s)).unwrap().id, "screen:2");
        assert_eq!(p.pick(Err(())), None);
        assert_eq!(p.pick(Ok(&[])), None);
    }

    #[test]
    fn shell_25_pending_is_cleared_even_when_enumeration_fails_or_the_id_is_gone() {
        let mut p = ScreenPicker::default();
        p.choose("window:9");
        assert_eq!(p.request(Err(())), None);
        assert_eq!(p.pending(), None);
        p.choose("window:9");
        let s = [src("screen:1")];
        assert_eq!(
            p.request(Ok(&s)).unwrap().id,
            "screen:1",
            "gone: falls back to the default"
        );
        assert_eq!(p.pending(), None);
    }

    #[test]
    fn the_synthetic_camera_delivers_frames_of_the_asked_size() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut cap = SyntheticCamera
            .open(
                None,
                64,
                36,
                100,
                Box::new(move |f| {
                    let _ = tx.send(f);
                }),
                Box::new(|| {}),
            )
            .unwrap();
        let f = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!((f.width, f.height, f.pixels.len()), (64, 36, 64 * 36 * 4));
        cap.stop();
    }
}
