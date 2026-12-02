//! Screen capture through libwebrtc's `DesktopCapturer` (conference.md 7.4): X11 (XShm /
//! XComposite) and Windows enumerate screens and windows; Wayland (xdg desktop portal and
//! PipeWire) and macOS (ScreenCaptureKit's system picker) show the OS's own picker, so there the
//! one source is a stand-in that stands for "whatever the OS asks the user to choose".
//!
//! Platform note: none of this can be exercised from a headless test without capturing somebody's
//! screen or opening a dialog on their session, so it is compiled everywhere and verified by
//! hand (`native/docs/OPEN.md`, "Screen share on Wayland and macOS").

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use libwebrtc::desktop_capturer::{
    CaptureError as DcError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
};

use crate::capture::{Capture, ScreenBackend, ScreenFrame, ScreenSink, ScreenSourceInfo};
use crate::decide::CaptureError;

/// The platform's desktop capturer.
#[derive(Debug, Clone, Default)]
pub struct DesktopScreen;

/// Whether the OS shows its own picker (Wayland portal, macOS system picker), in which case the
/// capturer is the generic one and takes no source. The answer is the platform module's.
fn os_picker() -> bool {
    crate::platform::current().screen_picker_is_os()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn generic_type() -> Option<DesktopCaptureSourceType> {
    Some(DesktopCaptureSourceType::Generic)
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn generic_type() -> Option<DesktopCaptureSourceType> {
    None
}

fn list(kind: DesktopCaptureSourceType, prefix: &str, out: &mut Vec<ScreenSourceInfo>) {
    if let Some(cap) = DesktopCapturer::new(DesktopCapturerOptions::new(kind)) {
        for s in cap.get_source_list() {
            out.push(ScreenSourceInfo {
                id: format!("{prefix}:{}", s.id()),
                title: s.title(),
            });
        }
    }
}

impl ScreenBackend for DesktopScreen {
    fn sources(&self) -> Result<Vec<ScreenSourceInfo>, String> {
        if os_picker() {
            return Ok(vec![ScreenSourceInfo {
                id: "screen:os-picker".into(),
                title: "Choose what to share".into(),
            }]);
        }
        let mut out = Vec::new();
        list(DesktopCaptureSourceType::Screen, "screen", &mut out);
        list(DesktopCaptureSourceType::Window, "window", &mut out);
        if out.is_empty() {
            Err("no screen can be captured".into())
        } else {
            Ok(out)
        }
    }

    fn start(
        &self,
        id: &str,
        fps: u32,
        mut sink: ScreenSink,
        ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn Capture>, CaptureError> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), CaptureError>>();
        let picker = os_picker();
        let (kind, raw_id) = match id.split_once(':') {
            Some(("window", n)) => (DesktopCaptureSourceType::Window, n.parse::<u64>().ok()),
            Some((_, n)) => (DesktopCaptureSourceType::Screen, n.parse::<u64>().ok()),
            None => (DesktopCaptureSourceType::Screen, None),
        };
        let period = Duration::from_micros(1_000_000 / u64::from(fps.max(1)));
        let join = std::thread::Builder::new()
            .name("pa-conf-screen".into())
            .spawn(move || {
                // The capturer is created and driven on this thread only.
                let kind = if picker {
                    generic_type().unwrap_or(kind)
                } else {
                    kind
                };
                let Some(mut cap) = DesktopCapturer::new(DesktopCapturerOptions::new(kind)) else {
                    let _ = ready_tx.send(Err(CaptureError::Failed(
                        "screen capture is not available".into(),
                    )));
                    return;
                };
                let source = if picker {
                    None
                } else {
                    raw_id
                        .and_then(|want| cap.get_source_list().into_iter().find(|s| s.id() == want))
                };
                if source.is_none() && !picker {
                    let _ = ready_tx.send(Err(CaptureError::Failed("that source is gone".into())));
                    return;
                }
                let dead = Arc::new(AtomicBool::new(false));
                let dead_cb = dead.clone();
                cap.start_capture(source, move |res| match res {
                    Ok(frame) => {
                        let (w, h, stride) = (
                            frame.width().max(0) as usize,
                            frame.height().max(0) as usize,
                            frame.stride() as usize,
                        );
                        let data = frame.data();
                        if w == 0 || h == 0 || stride < w * 4 || data.len() < stride * h {
                            return;
                        }
                        let mut bgra = Vec::with_capacity(w * h * 4);
                        for row in data.chunks(stride).take(h) {
                            bgra.extend_from_slice(&row[..w * 4]);
                        }
                        sink(ScreenFrame {
                            width: w as u32,
                            height: h as u32,
                            bgra,
                        });
                    }
                    Err(DcError::Permanent) => dead_cb.store(true, Ordering::Relaxed),
                    Err(DcError::Temporary) => {}
                });
                let _ = ready_tx.send(Ok(()));
                let mut ended = Some(ended);
                while !flag.load(Ordering::Relaxed) {
                    cap.capture_frame();
                    if dead.load(Ordering::Relaxed) {
                        // The OS or the user ended the share (CONFERENCE-131).
                        if let Some(e) = ended.take() {
                            e();
                        }
                        break;
                    }
                    std::thread::sleep(period);
                }
            })
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        match ready_rx.recv_timeout(Duration::from_secs(30)) {
            Ok(Ok(())) => Ok(Box::new(Running {
                stop,
                join: Some(join),
            })),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err(CaptureError::Failed("the share was not started".into()))
            }
        }
    }
}

struct Running {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Capture for Running {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}
