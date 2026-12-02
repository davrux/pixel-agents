#![allow(clippy::print_stderr, clippy::field_reassign_with_default)]
//! Live tests of what a call does when things take long or go away (run through `tools/s3.sh`):
//!
//! * a screen share that sits behind the OS's picker (Wayland portal, macOS) must not stop the call
//!   from handling chat, mute and Leave, and a picker that is cancelled must turn the button back
//!   at once, not after the capturer's 30 s (CONFERENCE-47, 110, 113, SHELL-25);
//! * a drop the server causes is reported once (CONFERENCE-132): one teardown state, one
//!   `Disconnected`, however the SDK's own close and its event stream interleave.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use common::*;
use pa_conference::capture::{Capture, ScreenBackend, ScreenSink, ScreenSourceInfo};
use pa_conference::{CallEvent, CaptureError, DataPacket, ScreenSource, SyntheticScreen};
use serde_json::Value;

/// The tests share two identities (the tokens name them), and the SFU drops the older of two
/// connections with one identity: they take turns.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn tokens() -> (Vec<Value>, String) {
    let path = std::env::var("PA_S3_TOKENS").unwrap_or_else(|_| {
        panic!("s3_resilience: PA_S3_TOKENS is not set; this live test is ignored by default, run it with tools/s3.sh")
    });
    let sfu = std::env::var("PA_S3_LIVEKIT").expect("PA_S3_LIVEKIT");
    pa_net::livekit_transports(pa_net::tls::tofu_client_config_for(
        &pa_net::tls::TrustHandle::default(),
    ));
    let tokens = serde_json::from_slice(&std::fs::read(path).expect("tokens file")).expect("json");
    (tokens, sfu)
}

/// A picker nobody answers: `start` blocks until the test releases it, as the portal's dialog
/// does for as long as the person looks at it.
struct Hang {
    release: Mutex<mpsc::Receiver<()>>,
    entered: Arc<AtomicUsize>,
}

impl ScreenBackend for Hang {
    fn sources(&self) -> Result<Vec<ScreenSourceInfo>, String> {
        Ok(vec![ScreenSourceInfo {
            id: "screen:os-picker".into(),
            title: "Choose what to share".into(),
        }])
    }

    fn start(
        &self,
        _id: &str,
        _fps: u32,
        _sink: ScreenSink,
        _ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn Capture>, CaptureError> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let _ = self
            .release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(60));
        Err(CaptureError::Denied)
    }
}

/// The first start is a picker that is cancelled (the capturer reports a permanent error before any
/// frame, which `DesktopScreen` turns into `ended`); the second shares the synthetic screen.
struct CancelThenShare {
    starts: AtomicUsize,
    inner: SyntheticScreen,
}

struct Nothing;
impl Capture for Nothing {
    fn stop(&mut self) {}
}

impl ScreenBackend for CancelThenShare {
    fn sources(&self) -> Result<Vec<ScreenSourceInfo>, String> {
        self.inner.sources()
    }

    fn start(
        &self,
        id: &str,
        fps: u32,
        sink: ScreenSink,
        ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn Capture>, CaptureError> {
        if self.starts.fetch_add(1, Ordering::SeqCst) == 0 {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                ended();
            });
            return Ok(Box::new(Nothing));
        }
        self.inner.start(id, fps, sink, ended)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "live: needs the servers of tools/s3.sh (PA_S3_TOKENS)"]
async fn conference_110_a_share_behind_the_picker_does_not_stall_the_call() {
    let _turn = TURN.lock().await;
    let (tokens, _sfu) = tokens();
    let (hold, release) = mpsc::channel();
    let entered = Arc::new(AtomicUsize::new(0));
    let backend = Arc::new(Hang {
        release: Mutex::new(release),
        entered: entered.clone(),
    });
    // Two workers on purpose: the app's I/O runtime has no more, and one blocked start per worker
    // would have stopped everything.
    let a = start(&tokens[0], false, |o| o.screen = Some(backend));
    let b = start(&tokens[1], false, |_| {});
    for c in [&a, &b] {
        assert!(
            c.log.wait(0, 30, state_is(|s| s.connected)).await.is_some(),
            "{} connected",
            c.name
        );
    }
    assert!(
        eventually(30, || (participants(&a.log).len() == 2).then_some(()))
            .await
            .is_some(),
        "A sees B"
    );

    let t0 = Instant::now();
    a.call.set_screen(Some(ScreenSource::Picker));
    assert!(
        eventually(10, || (entered.load(Ordering::SeqCst) == 1).then_some(()))
            .await
            .is_some(),
        "the share reached the picker"
    );

    // Chat both ways, a mute request, and the microphone toggle: all while the picker is open.
    b.call.send_chat("while the picker is open");
    assert!(
        a.log
            .wait(0, 10, |e| matches!(e, CallEvent::Data { local: false, packet: DataPacket::Chat { text, .. }, .. } if text == "while the picker is open"))
            .await
            .is_some(),
        "A hears B's chat during the share start"
    );
    a.call.send_chat("from behind the picker");
    assert!(
        b.log
            .wait(0, 10, |e| matches!(e, CallEvent::Data { local: false, packet: DataPacket::Chat { text, .. }, .. } if text == "from behind the picker"))
            .await
            .is_some(),
        "B hears A's chat during the share start"
    );
    let at = a.log.len();
    b.call.request_mute(&a.identity);
    assert!(
        a.log.wait(at, 10, state_is(|s| !s.mic_on)).await.is_some(),
        "a mute request is acted on during the share start"
    );
    a.call.set_mic(true);
    assert!(
        a.log.wait(at, 10, state_is(|s| s.mic_on)).await.is_some(),
        "the microphone toggle answers during the share start"
    );

    // Leave while the picker is still up.
    a.call.leave();
    assert!(
        eventually(15, || (!participants(&b.log)
            .iter()
            .any(|p| p.identity == a.identity))
        .then_some(()))
        .await
        .is_some(),
        "B drops A although A's picker never answered"
    );
    assert!(
        t0.elapsed() < Duration::from_secs(40),
        "all of it took {:?}; a stall on the 30 s start would show here",
        t0.elapsed()
    );
    let _ = hold.send(());
    b.call.leave();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "live: needs the servers of tools/s3.sh (PA_S3_TOKENS)"]
async fn conference_113_a_cancelled_picker_turns_the_button_back_at_once_and_a_retry_works() {
    let _turn = TURN.lock().await;
    let (tokens, _sfu) = tokens();
    let backend = Arc::new(CancelThenShare {
        starts: AtomicUsize::new(0),
        inner: SyntheticScreen {
            width: 960,
            height: 540,
        },
    });
    let a = start(&tokens[0], false, |o| o.screen = Some(backend));
    assert!(
        a.log
            .wait(0, 30, state_is(|s| s.connected && s.mic_on))
            .await
            .is_some()
    );
    // Let the join's own notifications land, so the next State is the share's.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let at = a.log.len();
    let t0 = Instant::now();
    a.call.set_screen(Some(ScreenSource::Picker));
    // The answer to the cancelled start is a state with the share off, soon: the first frame never
    // comes, and the old code waited out the capturer's 30 s for it.
    let answered = a.log.wait(at, 10, state_is(|s| !s.screen_on)).await;
    assert!(
        answered.is_some() && t0.elapsed() < Duration::from_secs(8),
        "a cancelled picker is answered at once ({:?})",
        t0.elapsed()
    );
    assert!(
        !a.log
            .snapshot()
            .iter()
            .skip(at)
            .any(|e| matches!(e, CallEvent::State(s) if s.screen_on)),
        "the share never showed as on"
    );
    // The button works again.
    let at = a.log.len();
    a.call.set_screen(Some(ScreenSource::Picker));
    assert!(
        a.log
            .wait(at, 30, state_is(|s| s.screen_on))
            .await
            .is_some(),
        "the second attempt shares"
    );
    a.call.leave();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "live: needs the servers of tools/s3.sh (PA_S3_TOKENS)"]
async fn conference_132_a_drop_the_server_causes_is_reported_once() {
    let _turn = TURN.lock().await;
    let (tokens, sfu) = tokens();
    let room = tokens[0]["room"].as_str().expect("room").to_owned();
    let a = start(&tokens[0], false, |_| {});
    assert!(
        a.log
            .wait(0, 30, state_is(|s| s.connected && s.mic_on))
            .await
            .is_some(),
        "A is in the call"
    );
    let at = a.log.len();
    twirp(
        &sfu,
        "RemoveParticipant",
        &room,
        serde_json::json!({"room": room, "identity": a.identity}),
    )
    .await;
    assert!(
        a.log
            .wait(at, 20, |e| matches!(e, CallEvent::Disconnected(_)))
            .await
            .is_some(),
        "the drop is reported"
    );
    // The SDK closes itself after the event and ends its stream; give that time to arrive.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let after: Vec<CallEvent> = a.log.snapshot().into_iter().skip(at).collect();
    let disconnects = after
        .iter()
        .filter(|e| matches!(e, CallEvent::Disconnected(_)))
        .count();
    let teardowns = after
        .iter()
        .filter(|e| matches!(e, CallEvent::State(s) if !s.connected))
        .count();
    assert_eq!(disconnects, 1, "one Disconnected: {after:?}");
    assert_eq!(
        teardowns, 1,
        "one teardown state, not one per path: {after:?}"
    );
    assert!(
        after
            .iter()
            .any(|e| matches!(e, CallEvent::State(s) if !s.connected && s.error.is_none())),
        "connected: false with no error (CONFERENCE-132)"
    );
    a.call.leave();
}
