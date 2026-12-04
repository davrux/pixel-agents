//! The call engine (feature `livekit`): `LiveKitConference.ts` on the Rust SDK.
//!
//! One tokio task owns the room and everything that belongs to a call (participants, tiles,
//! publications, volumes, the reaction table); the [`CallHandle`] only sends it commands. The
//! blocking, real-time parts (microphone frames, camera frames, screen frames) run on threads of
//! their own ([`pumps`]) and report back through an internal channel.
//!
//! Ordering follows conference.md 4.3 and 4.4: connect (fatal on failure, CONFERENCE-41), then
//! publish what works (microphone first, then the camera, CONFERENCE-42), then tiles, roster,
//! filter and devices.

mod convert;
mod pumps;
mod remote;
mod screen;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use libwebrtc::audio_source::native::NativeAudioSource;
use libwebrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use libwebrtc::video_source::native::NativeVideoSource;
use libwebrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit::options::{AudioEncoding, VideoCodec, VideoEncoding, VideoPreset};
use livekit::prelude::*;
use pa_audio::{EngineHandle, Mixer, SourceGroup};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::lk::capture::{CameraBackend, Capture, ScreenBackend, ScreenPicker};
use crate::lk::decide::{self, AudioSettings, CallState, CaptureError, MicToggle, SettingAction, Settle};
use crate::lk::dispatch::Incoming;
use crate::lk::options::{self, CallOptions};
use crate::lk::packet::DataPacket;
use crate::lk::throttle::ReactionThrottle;
use crate::lk::volume::VolumeBook;
use crate::lk::{
    BgFilter, CallError, CallEvent, CallHandle, Cmd, DeviceReport, EventRx, Participant, Shared, Tile, TokenReply,
    slot_key,
};
use pumps::{FilterCtl, Internal, Opened, VideoOut, Worker, release};

pub use screen::DesktopScreen;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The platform's camera backend, if this build has one.
fn default_camera() -> Option<Arc<dyn CameraBackend>> {
    #[cfg(feature = "camera")]
    {
        Some(Arc::new(crate::lk::camera::NokhwaCamera))
    }
    #[cfg(not(feature = "camera"))]
    {
        None
    }
}

pub(crate) fn connect(
    token: TokenReply,
    audio: &EngineHandle,
    mut opts: CallOptions,
) -> Result<(CallHandle, EventRx<CallEvent>), CallError> {
    opts.video = token.video;
    let (tx, cmd_rx) = unbounded_channel();
    let (ev_tx, ev_rx) = unbounded_channel();
    let shared = Arc::new(Shared::default());
    let (rt, owned) = match Handle::try_current() {
        Ok(h) => (h, None),
        Err(_) => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("pa-conference")
                .enable_all()
                .build()
                .map_err(|e| CallError::Engine(e.to_string()))?;
            (rt.handle().clone(), Some(rt))
        }
    };
    let audio = audio.clone();
    let sh = shared.clone();
    let rt2 = rt.clone();
    let task = rt.spawn(async move {
        run(token, audio, opts, cmd_rx, ev_tx, sh, rt2).await;
    });
    Ok((CallHandle::new(tx, shared, owned.map(|rt| (rt, task))), ev_rx))
}

/// A published camera (or screen) with its capture.
struct LocalVideo {
    publication: LocalTrackPublication,
    out: Arc<VideoOut>,
    capture: Option<Box<dyn Capture>>,
    /// The device the capture is on (camera only).
    device: Option<String>,
    /// The generation of the capture, which its `ended` callback names.
    seq: u64,
}

/// Why a camera open was started, which decides what its outcome sets.
enum CamOrigin {
    /// The join: the outcome joins the microphone's into one notice (conference.md 4.4).
    Join(Result<(), CaptureError>),
    /// The control bar's toggle.
    Toggle,
}

/// A camera open in flight: it runs on a thread of its own and answers as `Internal::CameraOpened`.
struct CamStart {
    seq: u64,
    origin: CamOrigin,
}

struct RemoteVideoTask {
    task: tokio::task::JoinHandle<()>,
}

impl Drop for RemoteVideoTask {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Engine {
    room: Room,
    lp: LocalParticipant,
    rt: Handle,
    audio: EngineHandle,
    mixer: Mixer,
    opts: CallOptions,
    ev: UnboundedSender<CallEvent>,
    internal_tx: UnboundedSender<Internal>,
    shared: Arc<Shared>,
    state: CallState,
    settings: AudioSettings,
    master: f32,
    threshold: Arc<AtomicU32>,
    volumes: VolumeBook,
    throttle: ReactionThrottle,
    settle: Settle,
    speaking: HashSet<String>,
    /// Remote identities in the order they appeared (the roster is never reordered).
    order: Vec<String>,
    tiles: Vec<Tile>,
    remote_audio: HashMap<String, remote::RemoteAudio>,
    remote_video: HashMap<String, RemoteVideoTask>,
    // Local media.
    mic_source: Option<NativeAudioSource>,
    mic_pub: Option<LocalTrackPublication>,
    mic_pump: Option<Worker>,
    mic_id: Option<String>,
    cam: Option<LocalVideo>,
    cam_source: Option<NativeVideoSource>,
    screen: Option<LocalVideo>,
    screen_source: Option<NativeVideoSource>,
    picker: ScreenPicker,
    filter_ctl: Arc<Mutex<FilterCtl>>,
    filter: BgFilter,
    camera_backend: Option<Arc<dyn CameraBackend>>,
    /// The camera to open when no device is named (`CallOptions::camera_pref`; a pick made while
    /// no camera ever ran replaces it).
    camera_pref: Option<(String, String)>,
    screen_backend: Option<Arc<dyn ScreenBackend>>,
    /// Generation counters: one per capture started, so a result or an `ended` that belongs to a
    /// capture the call has since moved on from is recognised and dropped.
    cam_gen: u64,
    cam_start: Option<CamStart>,
    screen_gen: u64,
    /// A share being started (the OS's picker may be open): its generation.
    screen_start: Option<u64>,
    /// The OS's camera list as last enumerated (off the call's task, `refresh_cameras`).
    cameras: Vec<pa_audio::DeviceInfo>,
    cameras_refreshing: bool,
    cameras_again: bool,
    left: bool,
}

async fn run(
    token: TokenReply,
    audio: EngineHandle,
    opts: CallOptions,
    mut cmd_rx: UnboundedReceiver<Cmd>,
    ev: UnboundedSender<CallEvent>,
    shared: Arc<Shared>,
    rt: Handle,
) {
    // `RoomOptions` is non-exhaustive: start from the default and set what livekit-client sets.
    let mut room_opts = RoomOptions::default();
    room_opts.auto_subscribe = true;
    room_opts.adaptive_stream = opts.adaptive_stream;
    room_opts.dynacast = opts.dynacast;
    room_opts.single_peer_connection = true;
    room_opts.join_retries = 1;
    room_opts.connect_timeout = opts.connect_timeout;
    let (room, mut room_events) = match Room::connect(&token.url, &token.token, room_opts).await {
        Ok(r) => r,
        Err(e) => {
            // CONFERENCE-41: the connect is the one fatal step, and it is only reported.
            let msg = e.to_string();
            let st = CallState {
                error: Some(if msg.is_empty() {
                    "connection failed".into()
                } else {
                    msg
                }),
                ..CallState::default()
            };
            set_state(&shared, &st);
            let _ = ev.send(CallEvent::State(st));
            return;
        }
    };
    let (internal_tx, mut internal_rx) = unbounded_channel();
    let mixer = audio.mixer();
    // The per-participant gain below already contains the master; the group's own must stay at 1.
    mixer.set_group_master(SourceGroup::Conference, 1.0);
    let threshold = Arc::new(AtomicU32::new(opts.audio.mic_threshold.to_bits()));
    let filter_ctl = Arc::new(Mutex::new(FilterCtl {
        want: BgFilter::None,
        custom: opts.custom_background.clone(),
        generation: 0,
        model: opts.segmenter_model.clone(),
    }));
    let mut eng = Engine {
        lp: room.local_participant(),
        room,
        rt,
        mixer,
        settings: opts.audio.clone(),
        master: crate::lk::volume::clamp_master(opts.audio.master),
        volumes: VolumeBook::with_saved(opts.saved_volumes.clone()),
        camera_backend: opts.camera.clone().or_else(default_camera),
        camera_pref: opts.camera_pref.clone(),
        screen_backend: opts
            .screen
            .clone()
            .or_else(|| Some(Arc::new(DesktopScreen) as Arc<dyn ScreenBackend>)),
        audio,
        opts,
        ev,
        internal_tx,
        shared,
        state: CallState {
            connected: true,
            ..CallState::default()
        },
        threshold,
        throttle: ReactionThrottle::new(),
        settle: Settle::default(),
        speaking: HashSet::new(),
        order: Vec::new(),
        tiles: Vec::new(),
        remote_audio: HashMap::new(),
        remote_video: HashMap::new(),
        mic_source: None,
        mic_pub: None,
        mic_pump: None,
        mic_id: None,
        cam: None,
        cam_source: None,
        screen: None,
        screen_source: None,
        picker: ScreenPicker::default(),
        filter_ctl,
        filter: BgFilter::None,
        cam_gen: 0,
        cam_start: None,
        screen_gen: 0,
        screen_start: None,
        cameras: Vec::new(),
        cameras_refreshing: false,
        cameras_again: false,
        left: false,
    };
    eng.emit(CallEvent::Connected);
    let remote = eng.room.remote_participants();
    for (id, p) in remote {
        eng.add_remote(&id.0, &p);
    }
    let want = eng.opts.filter;
    eng.set_filter_quiet(want);
    eng.publish_local_media().await;
    eng.rebuild_tiles();
    eng.notify(None);
    eng.emit_participants();
    eng.emit(CallEvent::Filter(eng.filter));
    eng.refresh_cameras();
    eng.emit_devices();

    let mut settle_tick = tokio::time::interval(Duration::from_millis(100));
    loop {
        tokio::select! {
            ev = room_events.recv() => match ev {
                Some(ev) => {
                    // The room is gone: the SDK closes itself and ends the stream, so stop here.
                    if eng.on_room_event(ev).await { break; }
                }
                None => {
                    eng.on_dropped("connection closed".into()).await;
                    break;
                }
            },
            cmd = cmd_rx.recv() => match cmd {
                Some(Cmd::Leave) | None => {
                    eng.leave().await;
                    break;
                }
                Some(c) => eng.on_cmd(c).await,
            },
            Some(i) = internal_rx.recv() => eng.on_internal(i).await,
            _ = settle_tick.tick(), if eng.settle.deadline().is_some() => {
                if eng.settle.take_due(now_ms()) {
                    eng.refresh_cameras();
                    eng.emit_devices();
                }
            }
        }
    }
}

fn set_state(shared: &Shared, st: &CallState) {
    if let Ok(mut g) = shared.state.lock() {
        *g = st.clone();
    }
}

impl Engine {
    fn emit(&self, e: CallEvent) {
        let _ = self.ev.send(e);
    }

    fn notice(&self, text: impl Into<String>) {
        self.emit(CallEvent::Notice(text.into()));
    }

    /// `notify`: the state callback (CONFERENCE-48).
    fn notify(&mut self, error: Option<String>) {
        self.state.error = error;
        set_state(&self.shared, &self.state);
        self.emit(CallEvent::State(self.state.clone()));
    }

    fn my_identity(&self) -> String {
        self.lp.identity().0
    }

    fn remote_name(&self, identity: &str) -> Option<String> {
        self.room
            .remote_participants()
            .get(&ParticipantIdentity::from(identity))
            .map(|p| p.name())
    }

    // ---------------------------------------------------------------- local media (4.4)
    //
    // Nothing here may stall the call's task. Opening a camera, enumerating cameras and starting a
    // screen capture (which can sit behind the OS's picker for as long as the person likes) run on
    // threads of their own and come back as `Internal` messages; the call goes on handling room
    // events, chat, reactions, mute requests and Leave in the meantime.

    async fn publish_local_media(&mut self) {
        let enable_camera = self.opts.video;
        // The microphone first: a meeting survives without a picture, not without sound.
        let mic = self.start_mic().await;
        self.state.mic_on = mic.is_ok();
        if decide::no_media_devices(self.camera_backend.is_some(), self.audio.devices().inputs.len(), &mic) {
            // CONFERENCE-43: nothing to publish with at all; the camera is not even tried.
            self.state.cam_on = false;
            self.notice(decide::NO_MEDIA_DEVICES_NOTICE);
            return;
        }
        if enable_camera {
            // The outcome of both devices is told together when the camera answers.
            self.begin_camera(None, CamOrigin::Join(mic));
        } else {
            let out = decide::publish_outcome(false, &mic, None);
            self.state.cam_on = out.cam_on;
            if let Some(n) = out.notice {
                self.notice(n);
            }
        }
    }

    /// Captures the processed microphone and publishes it (`publishProcessedMic`).
    async fn start_mic(&mut self) -> Result<(), CaptureError> {
        let last = self.opts.mic_last_error.clone();
        let tap = pumps::acquire_mic(&self.audio, last.as_deref()).await?;
        let source = match &self.mic_source {
            Some(s) => s.clone(),
            None => {
                // The capture chain already did echo cancellation, suppression and gain.
                let s = NativeAudioSource::new(AudioSourceOptions::default(), 48_000, 1, 100);
                self.mic_source = Some(s.clone());
                s
            }
        };
        if self.mic_pub.is_none() {
            let track = LocalAudioTrack::create_audio_track("microphone", RtcAudioSource::Native(source.clone()));
            let publish = TrackPublishOptions {
                source: TrackSource::Microphone,
                audio_encoding: Some(AudioEncoding {
                    max_bitrate: u64::from(self.opts.audio_bitrate),
                }),
                dtx: true,
                red: true,
                ..TrackPublishOptions::default()
            };
            match self.lp.publish_track(LocalTrack::Audio(track), publish).await {
                Ok(p) => self.mic_pub = Some(p),
                Err(e) => return Err(CaptureError::Failed(e.to_string())),
            }
        } else if let Some(p) = &self.mic_pub {
            p.unmute();
        }
        self.mic_id = self
            .audio
            .active_devices()
            .0
            .or_else(|| (!self.settings.mic_id.is_empty()).then(|| self.settings.mic_id.clone()));
        self.mic_pump = Some(pumps::start_mic(
            tap,
            source,
            self.rt.clone(),
            self.threshold.clone(),
            self.internal_tx.clone(),
        ));
        Ok(())
    }

    fn stop_mic_capture(&mut self) {
        if let Some(mut w) = self.mic_pump.take() {
            w.stop();
        }
    }

    /// Starts opening the camera in the background (`id` `None` = the default one). The answer is
    /// `Internal::CameraOpened`, handled by [`on_camera_opened`](Self::on_camera_opened).
    fn begin_camera(&mut self, id: Option<String>, origin: CamOrigin) {
        tracing::debug!(
            "camera: opening {id:?} (remembered {:?})",
            self.camera_pref.as_ref().map(|p| &p.1)
        );
        self.cam_gen += 1;
        let seq = self.cam_gen;
        self.cam_start = Some(CamStart { seq, origin });
        let internal = self.internal_tx.clone();
        let Some(backend) = self.camera_backend.clone() else {
            let _ = internal.send(Internal::CameraOpened {
                seq,
                result: Err(CaptureError::Failed("device unavailable".into())),
            });
            return;
        };
        let preview = self.shared.slot(&slot_key(None, false));
        let (out, first) = VideoOut::new(preview);
        if let Ok(mut c) = self.filter_ctl.lock() {
            c.generation += 1;
        }
        let filter = self.filter_ctl.clone();
        let pref = if id.is_none() { self.camera_pref.clone() } else { None };
        self.rt.spawn(async move {
            let (o, i, req) = (out.clone(), internal.clone(), id.clone());
            let opened = tokio::task::spawn_blocking(move || {
                // No device named: the remembered one, if this machine still has it (the listing
                // blocks, hence here and not on the engine's task).
                let req = req.or_else(|| {
                    let (pid, plabel) = pref?;
                    let devs = backend.devices();
                    crate::devices::remembered_camera(
                        Some(&pid),
                        Some(&plabel),
                        devs.iter().map(|d| (d.id.as_str(), d.label.as_str())),
                    )
                    .map(str::to_owned)
                });
                pumps::open_camera(backend.as_ref(), req.as_deref(), o, filter, i, seq)
            })
            .await;
            let result = match opened {
                Ok(Ok(capture)) => match tokio::time::timeout(Duration::from_secs(5), first).await {
                    Ok(Ok(size)) => Ok(Opened {
                        capture,
                        out,
                        size,
                        what: id,
                    }),
                    _ => {
                        release(capture).await;
                        Err(CaptureError::Failed("the camera delivered no picture".into()))
                    }
                },
                Ok(Err(e)) => Err(e),
                Err(e) => Err(CaptureError::Failed(e.to_string())),
            };
            let _ = internal.send(Internal::CameraOpened { seq, result });
        });
    }

    /// A camera open finished: publish it, or report why not, by what started it.
    async fn on_camera_opened(&mut self, seq: u64, result: Result<Opened<Option<String>>, CaptureError>) {
        let origin = match self.cam_start.take() {
            Some(s) if s.seq == seq => s.origin,
            other => {
                // Stale: the camera was switched off (or the call left) while it opened.
                self.cam_start = other;
                if let Ok(o) = result {
                    release(o.capture).await;
                }
                return;
            }
        };
        let res = match result {
            Ok(o) => self.finish_camera(seq, o).await,
            Err(e) => Err(e),
        };
        match &res {
            Ok(()) => tracing::debug!("camera: running"),
            Err(e) => tracing::warn!("camera: {e:?}"),
        }
        match origin {
            CamOrigin::Join(mic) => {
                let out = decide::publish_outcome(true, &mic, Some(&res));
                self.state.cam_on = out.cam_on;
                self.state.mic_on = out.mic_on;
                if let Some(n) = out.notice {
                    self.notice(n);
                }
            }
            CamOrigin::Toggle => match res {
                Ok(()) => self.state.cam_on = true,
                Err(_) => {
                    self.state.cam_on = false;
                    self.notice(format!("Camera unavailable. {}", decide::permission_hint()));
                }
            },
        }
        self.notify(None);
        self.rebuild_tiles();
        self.emit_participants();
        self.emit_devices();
    }

    /// Publishes an opened camera, or restarts the capture of a published one.
    async fn finish_camera(&mut self, seq: u64, opened: Opened<Option<String>>) -> Result<(), CaptureError> {
        let Opened {
            capture,
            out,
            size,
            what,
        } = opened;
        // Reuse the source and the publication of an earlier session of the camera.
        let source = match &self.cam_source {
            Some(s) => s.clone(),
            None => {
                let s = NativeVideoSource::new(
                    VideoResolution {
                        width: size.0,
                        height: size.1,
                    },
                    false,
                );
                self.cam_source = Some(s.clone());
                s
            }
        };
        if let Ok(mut g) = out.source.lock() {
            *g = Some(source.clone());
        }
        let publication = match self.cam.take() {
            Some(old) => {
                old.publication.unmute();
                old.publication
            }
            None => {
                let track = LocalVideoTrack::create_video_track("camera", RtcVideoSource::Native(source));
                match self
                    .lp
                    .publish_track(LocalTrack::Video(track), camera_publish_options(size.0, size.1))
                    .await
                {
                    Ok(p) => p,
                    Err(e) => {
                        release(capture).await;
                        return Err(CaptureError::Failed(e.to_string()));
                    }
                }
            }
        };
        self.cam = Some(LocalVideo {
            publication,
            out,
            capture: Some(capture),
            device: what,
            seq,
        });
        Ok(())
    }

    /// Stops the camera (the device is released, the publication is muted: CONFERENCE-52).
    async fn stop_camera(&mut self) {
        let cap = self.cam.as_mut().and_then(|c| c.capture.take());
        if let Some(c) = &self.cam {
            c.publication.mute();
        }
        self.shared.slot(&slot_key(None, false)).clear();
        if let Some(cap) = cap {
            release(cap).await;
        }
    }

    /// Starts a screen share in the background: the OS's picker (or the capturer's source list),
    /// the capture and its first frame can take as long as the person does, and none of it may
    /// stall the call. The answer is `Internal::ScreenOpened`.
    fn begin_screen(&mut self, source: crate::lk::ScreenSource) {
        self.screen_gen += 1;
        let seq = self.screen_gen;
        self.screen_start = Some(seq);
        if let crate::lk::ScreenSource::Id(id) = &source {
            self.picker.choose(id.clone());
        }
        // The one-shot choice moves into the start; whatever happens it is spent (SHELL-25).
        let mut picker = std::mem::take(&mut self.picker);
        let internal = self.internal_tx.clone();
        let Some(backend) = self.screen_backend.clone() else {
            let _ = internal.send(Internal::ScreenOpened {
                seq,
                result: Err(CaptureError::Failed("no screen source".into())),
            });
            return;
        };
        let preview = self.shared.slot(&slot_key(None, true));
        let (out, first) = VideoOut::new(preview);
        let fps = self.opts.screen_fps;
        self.rt.spawn(async move {
            let (o, i) = (out.clone(), internal.clone());
            let started = tokio::task::spawn_blocking(move || {
                let sources = backend.sources();
                let list = sources.as_deref().map_err(|_| ());
                let Some(chosen) = picker.request(list) else {
                    // No source or enumeration failed: denied, silently (CONFERENCE-47, SHELL-25).
                    return Err(CaptureError::Denied);
                };
                pumps::open_screen(backend.as_ref(), &chosen.id, fps, o, i, seq).map(|c| (c, chosen.id))
            })
            .await;
            let result = match started {
                Ok(Ok((capture, id))) => match tokio::time::timeout(Duration::from_secs(30), first).await {
                    Ok(Ok(size)) => Ok(Opened {
                        capture,
                        out,
                        size,
                        what: id,
                    }),
                    _ => {
                        release(capture).await;
                        Err(CaptureError::Denied)
                    }
                },
                Ok(Err(e)) => Err(e),
                Err(e) => Err(CaptureError::Failed(e.to_string())),
            };
            let _ = internal.send(Internal::ScreenOpened { seq, result });
        });
    }

    /// A share start finished: publish it, or just turn the button back (CONFERENCE-47).
    async fn on_screen_opened(&mut self, seq: u64, result: Result<Opened<String>, CaptureError>) {
        if self.screen_start != Some(seq) {
            // The person pressed Stop (or the call left) while the picker was open.
            if let Ok(o) = result {
                release(o.capture).await;
            }
            return;
        }
        self.screen_start = None;
        let ok = match result {
            Ok(o) => self.finish_screen(seq, o).await.is_ok(),
            Err(_) => false,
        };
        self.state.screen_on = ok;
        self.notify(None);
        self.rebuild_tiles();
        self.emit_participants();
    }

    async fn finish_screen(&mut self, seq: u64, opened: Opened<String>) -> Result<(), CaptureError> {
        let Opened {
            capture,
            out,
            size,
            what,
        } = opened;
        let src = NativeVideoSource::new(
            VideoResolution {
                width: size.0,
                height: size.1,
            },
            true,
        );
        self.screen_source = Some(src.clone());
        if let Ok(mut g) = out.source.lock() {
            *g = Some(src.clone());
        }
        let track = LocalVideoTrack::create_video_track("screen", RtcVideoSource::Native(src));
        match self
            .lp
            .publish_track(LocalTrack::Video(track), screen_publish_options(size.0, size.1))
            .await
        {
            Ok(publication) => {
                self.screen = Some(LocalVideo {
                    publication,
                    out,
                    capture: Some(capture),
                    device: Some(what),
                    seq,
                });
                Ok(())
            }
            Err(e) => {
                release(capture).await;
                Err(CaptureError::Failed(e.to_string()))
            }
        }
    }

    async fn stop_screen(&mut self) {
        if let Some(mut s) = self.screen.take() {
            let cap = s.capture.take();
            let _ = self.lp.unpublish_track(&s.publication.sid()).await;
            if let Some(cap) = cap {
                release(cap).await;
            }
        }
        self.screen_source = None;
        self.shared.slot(&slot_key(None, true)).clear();
    }

    // ---------------------------------------------------------------- commands

    async fn on_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::Mic(on) => self.toggle_mic(on).await,
            Cmd::Camera(on) => self.toggle_camera(on).await,
            Cmd::Screen(src) => self.toggle_screen(src).await,
            Cmd::Chat(text) => self.send_chat(text).await,
            Cmd::Reaction(id) => self.send_reaction(id).await,
            Cmd::RequestMute(identity) => self.request_mute(identity).await,
            Cmd::Volume(identity, v) => {
                let name = self.remote_name(&identity);
                self.volumes.set_volume(name.as_deref(), &identity, v);
                self.sync_saved_volumes();
                self.apply_volume(&identity);
                self.emit_participants();
            }
            Cmd::Muted(identity, m) => {
                self.volumes.set_muted(&identity, m);
                self.apply_volume(&identity);
                self.emit_participants();
            }
            Cmd::Master(m) => {
                self.master = crate::lk::volume::clamp_master(m);
                self.settings.master = self.master;
                self.apply_all_volumes();
                self.emit_participants();
            }
            Cmd::Threshold(t) => self.threshold.store(t.to_bits(), Ordering::Relaxed),
            Cmd::SwitchCamera(id) => self.switch_camera(id).await,
            Cmd::SwitchMic(id) => self.switch_mic(id),
            Cmd::SwitchSpeaker(id) => self.switch_speaker(id),
            Cmd::Settings(next) => self.apply_settings(next),
            Cmd::Filter(f) => self.set_filter(f),
            Cmd::CustomBackground(img) => {
                if let Ok(mut c) = self.filter_ctl.lock() {
                    c.custom = img;
                    c.generation += 1;
                }
            }
            Cmd::RefreshDevices => {
                self.refresh_cameras();
                self.emit_devices();
            }
            Cmd::DevicesChanged => {
                self.refresh_cameras();
                self.emit_devices();
                self.settle.changed(now_ms());
            }
            Cmd::Report(reply) => {
                let r = self.publish_report().await;
                let _ = reply.send(r);
            }
            Cmd::Leave => {}
        }
    }

    /// The sender-side facts of every publication (see [`crate::lk::PublishInfo`]).
    async fn publish_report(&mut self) -> Vec<crate::lk::PublishInfo> {
        use libwebrtc::stats::RtcStats;
        let mut out = Vec::new();
        let pubs = [
            ("microphone", self.mic_pub.clone()),
            ("camera", self.cam.as_ref().map(|c| c.publication.clone())),
            ("screen", self.screen.as_ref().map(|c| c.publication.clone())),
        ];
        for (source, p) in pubs {
            let Some(p) = p else { continue };
            let mut info = crate::lk::PublishInfo {
                source: source.into(),
                mime_type: p.mime_type(),
                simulcasted: p.simulcasted(),
                muted: p.is_muted(),
                ..Default::default()
            };
            if let Some(track) = p.track()
                && let Ok(stats) = track.get_stats().await
            {
                let mut codec_ids = Vec::new();
                for s in &stats {
                    if let RtcStats::OutboundRtp(o) = s {
                        codec_ids.push(o.stream.codec_id.clone());
                        info.layers.push(crate::lk::LayerInfo {
                            rid: o.outbound.rid.clone(),
                            active: o.outbound.active,
                            width: o.outbound.frame_width,
                            height: o.outbound.frame_height,
                            fps: o.outbound.frames_per_second,
                            target_bitrate: o.outbound.target_bitrate,
                            encoder: o.outbound.encoder_implementation.clone(),
                        });
                    }
                }
                for s in &stats {
                    if let RtcStats::Codec(c) = s
                        && codec_ids.contains(&c.rtc.id)
                        && !c.codec.mime_type.contains("rtx")
                    {
                        info.mime_type = c.codec.mime_type.clone();
                        info.fmtp = c.codec.sdp_fmtp_line.clone();
                    }
                }
            }
            info.layers.sort_by(|a, b| a.rid.cmp(&b.rid));
            out.push(info);
        }
        out
    }

    /// `toggleMic` (4.5). Turning off keeps the publication (muted) and releases the capture;
    /// turning on re-acquires it. A failure leaves the mic off with the notice.
    async fn toggle_mic(&mut self, next: bool) {
        match decide::decide_mic_toggle(self.mic_pub.is_some(), false) {
            MicToggle::MutePublication | MicToggle::ForeignPublication => {
                if next {
                    match self.start_mic().await {
                        Ok(()) => self.state.mic_on = true,
                        Err(_) => {
                            self.state.mic_on = false;
                            self.notice(format!("Microphone unavailable. {}", decide::permission_hint()));
                        }
                    }
                } else {
                    if let Some(p) = &self.mic_pub {
                        p.mute();
                    }
                    self.stop_mic_capture();
                    self.state.mic_on = false;
                }
            }
            MicToggle::Publish => {
                if next {
                    match self.start_mic().await {
                        Ok(()) => self.state.mic_on = true,
                        Err(_) => {
                            self.state.mic_on = false;
                            self.notice(format!("Microphone unavailable. {}", decide::permission_hint()));
                        }
                    }
                } else {
                    self.state.mic_on = false;
                }
            }
        }
        self.notify(None);
        self.emit_participants();
    }

    async fn toggle_camera(&mut self, next: bool) {
        if next {
            if self.cam_start.is_some() {
                // Already opening: the answer will say how it went.
                return;
            }
            let id = self.cam.as_ref().and_then(|c| c.device.clone());
            // The state changes when the open answers (`on_camera_opened`).
            self.begin_camera(id, CamOrigin::Toggle);
            return;
        }
        if self.cam_start.take().is_some() {
            // Switched off while it was still opening: the late capture is dropped on arrival.
            self.cam_gen += 1;
        }
        self.stop_camera().await;
        self.state.cam_on = false;
        self.notify(None);
        self.emit_participants();
    }

    async fn toggle_screen(&mut self, src: Option<crate::lk::ScreenSource>) {
        match src {
            Some(s) => {
                if self.screen_start.is_some() {
                    // The picker is already open: pressing Share again changes nothing.
                    return;
                }
                // A share that is already on is stopped first (one at a time).
                if self.screen.is_some() {
                    self.stop_screen().await;
                    self.state.screen_on = false;
                    self.notify(None);
                    self.rebuild_tiles();
                    self.emit_participants();
                }
                // The state changes when the start answers (`on_screen_opened`).
                self.begin_screen(s);
            }
            None => {
                // Stop while the picker is open cancels the start; its capture is dropped on arrival.
                self.screen_start = None;
                self.stop_screen().await;
                self.state.screen_on = false;
                self.notify(None);
                self.rebuild_tiles();
                self.emit_participants();
            }
        }
    }

    /// CONFERENCE-86: a failed switch leaves the camera as it was and re-emits nothing. The new
    /// device opens in the background and replaces the old capture when it is delivering.
    async fn switch_camera(&mut self, id: String) {
        let running = self.cam.as_ref().is_some_and(|c| c.capture.is_some());
        let (Some(backend), true) = (self.camera_backend.clone(), running) else {
            // Camera off: the choice is only remembered for the next start.
            if let Some(cam) = self.cam.as_mut() {
                cam.device = Some(id);
                self.emit_devices();
            } else {
                // No camera has run in this call yet: the first start opens this one.
                let label = self
                    .cameras
                    .iter()
                    .find(|d| d.id == id)
                    .map(|d| d.label.clone())
                    .unwrap_or_default();
                self.camera_pref = Some((id, label));
            }
            return;
        };
        let Some(cam) = self.cam.as_ref() else { return };
        self.cam_gen += 1;
        let seq = self.cam_gen;
        let (out, filter, internal) = (cam.out.clone(), self.filter_ctl.clone(), self.internal_tx.clone());
        self.rt.spawn(async move {
            let req = id.clone();
            let i = internal.clone();
            let result = tokio::task::spawn_blocking(move || {
                pumps::open_camera(backend.as_ref(), Some(&req), out, filter, i, seq)
            })
            .await
            .unwrap_or_else(|e| Err(CaptureError::Failed(e.to_string())));
            let _ = internal.send(Internal::CameraSwitched { seq, id, result });
        });
    }

    async fn on_camera_switched(&mut self, seq: u64, id: String, result: Result<Box<dyn Capture>, CaptureError>) {
        let Ok(new) = result else { return };
        let current = self.cam_gen == seq;
        match self.cam.as_mut() {
            Some(cam) if current && cam.capture.is_some() => {
                let old = cam.capture.replace(new);
                cam.device = Some(id);
                cam.seq = seq;
                if let Some(old) = old {
                    release(old).await;
                }
                self.emit_devices();
            }
            // A newer request, or the camera went off meanwhile: this capture is not wanted.
            _ => release(new).await,
        }
    }

    fn switch_mic(&mut self, id: String) {
        // The capture stream stays; the engine swaps its source. The requested id is recorded
        // even when it could not be opened (CONFERENCE-86), and the picker then shows what is
        // actually captured (CONFERENCE-82).
        let _ = self.audio.set_input(Some(id.clone()));
        self.mic_id = Some(id);
        self.emit_devices();
    }

    fn switch_speaker(&mut self, id: String) {
        let _ = self.audio.set_output(Some(id.clone()));
        self.settings.speaker_id = id;
        self.emit_devices();
    }

    fn apply_settings(&mut self, next: AudioSettings) {
        for a in decide::settings_actions(&self.settings, &next) {
            match a {
                SettingAction::Speaker(id) => {
                    let _ = self.audio.set_output(Some(id));
                }
                SettingAction::Mic(id) => {
                    let _ = self.audio.set_input(Some(id.clone()));
                    self.mic_id = Some(id);
                }
                SettingAction::Gain(g) => self.audio.capture().set_gain(g),
                SettingAction::Threshold(t) => self.threshold.store(t.to_bits(), Ordering::Relaxed),
                SettingAction::Volumes => {
                    self.master = crate::lk::volume::clamp_master(next.master);
                    self.apply_all_volumes();
                }
            }
        }
        self.settings = next;
        self.emit_devices();
        self.emit_participants();
    }

    // ---------------------------------------------------------------- filter (2.H)

    fn set_filter_quiet(&mut self, f: BgFilter) {
        if f != BgFilter::None
            && let Some(why) = crate::lk::filter::unavailable_reason(self.opts.segmenter_model.is_some())
        {
            self.fell_back(why.to_owned());
            return;
        }
        self.filter = f;
        if let Ok(mut g) = self.shared.filter.lock() {
            *g = f;
        }
        if let Ok(mut c) = self.filter_ctl.lock() {
            c.want = f;
            c.generation += 1;
        }
    }

    fn set_filter(&mut self, f: BgFilter) {
        self.set_filter_quiet(f);
        self.emit(CallEvent::Filter(self.filter));
        if self.filter != BgFilter::None && self.cam.as_ref().is_none_or(|c| c.capture.is_none()) {
            self.notice(decide::FILTER_SAVED_NOTICE);
        }
    }

    /// CONFERENCE-92: any failure falls back to `none` and says why.
    fn fell_back(&mut self, text: String) {
        self.filter = BgFilter::None;
        if let Ok(mut g) = self.shared.filter.lock() {
            *g = BgFilter::None;
        }
        if let Ok(mut c) = self.filter_ctl.lock() {
            c.want = BgFilter::None;
            c.generation += 1;
        }
        self.notice(text.clone());
        self.emit(CallEvent::FilterFellBack(text));
        self.emit(CallEvent::Filter(BgFilter::None));
    }

    // ---------------------------------------------------------------- data channel (2.E)

    async fn send_chat(&mut self, text: String) {
        let at = now_ms();
        let packet = DataPacket::Chat {
            text: text.clone(),
            at: Some(at as f64),
        };
        let _ = self
            .lp
            .publish_data(livekit::DataPacket {
                payload: packet.encode(),
                reliable: true,
                ..Default::default()
            })
            .await;
        self.emit(CallEvent::Data {
            from: "You".into(),
            identity: self.my_identity(),
            packet,
            local: true,
        });
    }

    async fn send_reaction(&mut self, id: String) {
        if !crate::lk::packet::is_reaction(&id) {
            return;
        }
        let me = self.my_identity();
        if !self.throttle.allow(&me, now_ms()) {
            return;
        }
        let packet = DataPacket::Reaction { r: id };
        let _ = self
            .lp
            .publish_data(livekit::DataPacket {
                payload: packet.encode(),
                reliable: true,
                ..Default::default()
            })
            .await;
        self.emit(CallEvent::Data {
            from: "You".into(),
            identity: me,
            packet,
            local: true,
        });
    }

    async fn request_mute(&mut self, identity: String) {
        if identity == self.my_identity() {
            return;
        }
        let packet = DataPacket::Mute {
            target: identity.clone(),
        };
        let _ = self
            .lp
            .publish_data(livekit::DataPacket {
                payload: packet.encode(),
                reliable: true,
                destination_identities: vec![ParticipantIdentity::from(identity.as_str())],
                ..Default::default()
            })
            .await;
        let name = self
            .remote_name(&identity)
            .filter(|n| !n.is_empty())
            .unwrap_or(identity);
        self.notice(decide::asked_to_mute_notice(&name));
    }

    /// `onData`: decode, then the three branches ([`crate::lk::dispatch`]). Everything malformed is
    /// dropped.
    async fn on_data(&mut self, payload: &[u8], from: Option<RemoteParticipant>) {
        let sender = from.as_ref().map(|p| (p.name(), p.identity().0));
        let me = self.my_identity();
        let incoming = crate::lk::dispatch::handle_data(
            payload,
            sender.as_ref().map(|(n, i)| (n.as_str(), i.as_str())),
            &me,
            now_ms(),
            &mut self.throttle,
        );
        match incoming {
            Some(Incoming::Chat {
                from,
                identity,
                text,
                at,
            }) => self.emit(CallEvent::Data {
                from,
                identity,
                packet: DataPacket::Chat { text, at: Some(at) },
                local: false,
            }),
            Some(Incoming::Reaction { from, identity, r }) => self.emit(CallEvent::Data {
                from,
                identity,
                packet: DataPacket::Reaction { r },
                local: false,
            }),
            Some(Incoming::MuteMe { by }) => self.mute_self(by).await,
            None => {}
        }
    }

    /// Someone asked us to mute: comply and say who (CONFERENCE-64, 133).
    async fn mute_self(&mut self, by: String) {
        if !self.state.mic_on {
            return;
        }
        self.state.mic_on = false;
        if let Some(p) = &self.mic_pub {
            p.mute();
        }
        self.stop_mic_capture();
        self.notify(None);
        self.emit_participants();
        self.notice(decide::muted_you_notice(&by));
    }

    // ---------------------------------------------------------------- remote media

    fn add_remote(&mut self, identity: &str, p: &RemoteParticipant) {
        if !self.order.iter().any(|i| i == identity) {
            self.order.push(identity.to_owned());
        }
        let name = p.name();
        self.volumes.adopt_saved(Some(&name), identity);
    }

    fn drop_remote(&mut self, identity: &str) {
        self.order.retain(|i| i != identity);
        let prefix = format!("{identity}/");
        self.remote_audio.retain(|k, _| !k.starts_with(&prefix));
        self.remote_video.retain(|k, _| !k.starts_with(&prefix));
        self.speaking.remove(identity);
        if let Ok(mut m) = self.shared.slots.lock() {
            m.remove(&slot_key(Some(identity), false));
        }
    }

    fn apply_volume(&self, identity: &str) {
        let g = self.volumes.gain(identity, self.master);
        for a in self.remote_audio.values().filter(|a| a.identity == identity) {
            a.set_gain(g);
        }
    }

    fn apply_all_volumes(&self) {
        let ids: HashSet<&str> = self.remote_audio.values().map(|a| a.identity.as_str()).collect();
        for id in ids {
            self.apply_volume(id);
        }
    }

    fn sync_saved_volumes(&self) {
        if let Ok(mut m) = self.shared.saved_volumes.lock() {
            *m = self.volumes.saved().clone();
        }
    }

    fn on_subscribed(&mut self, track: RemoteTrack, publication: RemoteTrackPublication, p: RemoteParticipant) {
        let identity = p.identity().0;
        let key = format!("{identity}/{}", publication.sid());
        match track {
            RemoteTrack::Audio(t) => {
                let gain = self.volumes.gain(&identity, self.master);
                self.remote_audio.insert(
                    key.clone(),
                    remote::spawn_audio(t, self.mixer.clone(), key, identity, gain),
                );
            }
            RemoteTrack::Video(t) => {
                let screen = publication.source() == TrackSource::Screenshare;
                let slot_k = if screen {
                    format!("s:{}", publication.sid())
                } else {
                    slot_key(Some(&identity), false)
                };
                let slot = self.shared.slot(&slot_k);
                let task = remote::spawn_video(t, publication, slot);
                self.remote_video.insert(key, RemoteVideoTask { task });
            }
        }
        self.rebuild_tiles();
        self.emit_participants();
    }

    fn on_unsubscribed(&mut self, publication: &RemoteTrackPublication, p: &RemoteParticipant) {
        let identity = p.identity().0;
        let key = format!("{identity}/{}", publication.sid());
        self.remote_audio.remove(&key);
        self.remote_video.remove(&key);
        let slot_k = if publication.source() == TrackSource::Screenshare {
            format!("s:{}", publication.sid())
        } else {
            slot_key(Some(&identity), false)
        };
        if let Some(s) = self.shared.slots.lock().ok().and_then(|m| m.get(&slot_k).cloned()) {
            s.clear();
        }
        if publication.source() == TrackSource::Screenshare
            && let Ok(mut m) = self.shared.slots.lock()
        {
            m.remove(&slot_k);
        }
        self.rebuild_tiles();
        self.emit_participants();
    }

    // ---------------------------------------------------------------- roster and tiles

    fn local_screen_on(&self) -> bool {
        self.screen.is_some()
    }

    /// One tile per participant, plus one per screen share (CONFERENCE-50, 51).
    fn rebuild_tiles(&mut self) {
        let me = self.my_identity();
        let mut tiles = vec![Tile {
            key: format!("p:{me}"),
            identity: me.clone(),
            screen: false,
            local: true,
            slot: self.shared.slot(&slot_key(None, false)),
        }];
        let remotes = self.room.remote_participants();
        for id in &self.order {
            if remotes.contains_key(&ParticipantIdentity::from(id.as_str())) {
                tiles.push(Tile {
                    key: format!("p:{id}"),
                    identity: id.clone(),
                    screen: false,
                    local: false,
                    slot: self.shared.slot(&slot_key(Some(id), false)),
                });
            }
        }
        if self.local_screen_on() {
            tiles.push(Tile {
                key: format!("s:{me}-screen"),
                identity: me.clone(),
                screen: true,
                local: true,
                slot: self.shared.slot(&slot_key(None, true)),
            });
        }
        for id in &self.order {
            if let Some(p) = remotes.get(&ParticipantIdentity::from(id.as_str())) {
                for (sid, pubn) in p.track_publications() {
                    if pubn.source() == TrackSource::Screenshare && pubn.is_subscribed() {
                        tiles.push(Tile {
                            key: format!("s:{sid}"),
                            identity: id.clone(),
                            screen: true,
                            local: false,
                            slot: self.shared.slot(&format!("s:{sid}")),
                        });
                    }
                }
            }
        }
        let screens = tiles.iter().filter(|t| t.screen).count();
        let changed = tiles.len() != self.tiles.len() || tiles.iter().zip(&self.tiles).any(|(a, b)| a.key != b.key);
        let screens_changed = screens != self.tiles.iter().filter(|t| t.screen).count();
        self.tiles = tiles;
        if changed {
            self.emit(CallEvent::Tiles(self.tiles.clone()));
        }
        if screens_changed {
            self.emit(CallEvent::Screens(screens));
        }
    }

    fn emit_participants(&self) {
        let mut list = vec![Participant {
            identity: self.my_identity(),
            name: "You".into(),
            speaking: self.speaking.contains(&self.my_identity()),
            mic_muted: !self.state.mic_on,
            camera: self
                .cam
                .as_ref()
                .is_some_and(|c| !c.publication.is_muted() && c.capture.is_some()),
            screen: self.local_screen_on(),
            is_local: true,
            volume: 1.0,
            muted_locally: false,
        }];
        let remotes = self.room.remote_participants();
        for id in &self.order {
            let Some(p) = remotes.get(&ParticipantIdentity::from(id.as_str())) else {
                continue;
            };
            let pubs = p.track_publications();
            let enabled = |src: TrackSource| pubs.values().any(|t| t.source() == src && !t.is_muted());
            let name = p.name();
            list.push(Participant {
                identity: id.clone(),
                name: if name.is_empty() { id.clone() } else { name },
                speaking: self.speaking.contains(id),
                mic_muted: !enabled(TrackSource::Microphone),
                camera: enabled(TrackSource::Camera),
                screen: pubs.values().any(|t| t.source() == TrackSource::Screenshare),
                is_local: false,
                volume: self.volumes.volume(id),
                muted_locally: self.volumes.muted(id),
            });
        }
        self.emit(CallEvent::Participants(list));
    }

    // ---------------------------------------------------------------- devices (2.G)

    fn device_report(&self) -> DeviceReport {
        let d = self.audio.devices();
        let (active_in, active_out) = self.audio.active_devices();
        DeviceReport {
            cameras: self.cameras.clone(),
            mics: d.inputs,
            speakers: d.outputs,
            cam_id: self.cam.as_ref().and_then(|c| c.device.clone()),
            mic_id: active_in.or_else(|| self.mic_id.clone()),
            speaker_id: active_out
                .or_else(|| (!self.settings.speaker_id.is_empty()).then(|| self.settings.speaker_id.clone())),
        }
    }

    fn emit_devices(&self) {
        self.emit(CallEvent::Devices(self.device_report()));
    }

    /// Enumerates the cameras on a thread of its own (the OS lists them synchronously, which can
    /// take long on a busy USB bus) and reports them as `Internal::Cameras`; `device_report` reads
    /// the last answer. A request that arrives while one runs is answered by one more run after it.
    fn refresh_cameras(&mut self) {
        let Some(backend) = self.camera_backend.clone() else {
            return;
        };
        if self.cameras_refreshing {
            self.cameras_again = true;
            return;
        }
        self.cameras_refreshing = true;
        let internal = self.internal_tx.clone();
        self.rt.spawn(async move {
            let list = tokio::task::spawn_blocking(move || backend.devices())
                .await
                .unwrap_or_default();
            let _ = internal.send(Internal::Cameras(list));
        });
    }

    // ---------------------------------------------------------------- events

    async fn on_internal(&mut self, i: Internal) {
        match i {
            Internal::MicLevel(l) => self.emit(CallEvent::MicLevel(l)),
            Internal::FilterFellBack(text) => {
                if self.filter != BgFilter::None {
                    self.fell_back(text);
                }
            }
            Internal::ScreenEnded(seq) => {
                // CONFERENCE-131 fixed (DEV-CONF-3): the share is gone and the state says so. One
                // that ended before it began is told by its start (it answers `Denied` at once).
                if self.screen.as_ref().is_some_and(|s| s.seq == seq) {
                    self.stop_screen().await;
                    self.state.screen_on = false;
                    self.notify(None);
                    self.rebuild_tiles();
                    self.emit_participants();
                }
            }
            Internal::CameraEnded(seq) => {
                // The camera stopped by itself: the tile must not freeze on its last picture while
                // the bar says the camera is on.
                if self.cam.as_ref().is_some_and(|c| c.seq == seq && c.capture.is_some()) {
                    self.stop_camera().await;
                    self.state.cam_on = false;
                    self.notify(None);
                    self.emit_participants();
                    self.notice(decide::CAMERA_ENDED_NOTICE);
                }
            }
            Internal::Cameras(list) => {
                self.cameras_refreshing = false;
                let changed = self.cameras != list;
                self.cameras = list;
                if changed {
                    self.emit_devices();
                }
                if std::mem::take(&mut self.cameras_again) {
                    self.refresh_cameras();
                }
            }
            Internal::CameraOpened { seq, result } => self.on_camera_opened(seq, result).await,
            Internal::CameraSwitched { seq, id, result } => {
                self.on_camera_switched(seq, id, result).await;
            }
            Internal::ScreenOpened { seq, result } => self.on_screen_opened(seq, result).await,
        }
    }

    /// Returns true when the room is gone.
    async fn on_room_event(&mut self, ev: RoomEvent) -> bool {
        match ev {
            RoomEvent::ParticipantConnected(p) => {
                self.add_remote(&p.identity().0, &p);
                self.rebuild_tiles();
                self.emit_participants();
            }
            RoomEvent::ParticipantDisconnected(p) => {
                self.drop_remote(&p.identity().0);
                self.rebuild_tiles();
                self.emit_participants();
            }
            RoomEvent::TrackSubscribed {
                track,
                publication,
                participant,
            } => {
                self.on_subscribed(track, publication, participant);
            }
            RoomEvent::TrackUnsubscribed {
                publication,
                participant,
                ..
            } => {
                self.on_unsubscribed(&publication, &participant);
            }
            RoomEvent::TrackPublished { .. }
            | RoomEvent::TrackUnpublished { .. }
            | RoomEvent::TrackMuted { .. }
            | RoomEvent::TrackUnmuted { .. }
            | RoomEvent::LocalTrackPublished { .. }
            | RoomEvent::LocalTrackUnpublished { .. } => {
                self.rebuild_tiles();
                self.emit_participants();
            }
            RoomEvent::ActiveSpeakersChanged { speakers } => {
                self.speaking = speakers.iter().map(|s| s.identity().0).collect();
                self.emit_participants();
            }
            RoomEvent::DataReceived {
                payload, participant, ..
            } => {
                self.on_data(&payload, participant).await;
            }
            RoomEvent::Disconnected { reason } => {
                self.on_dropped(format!("{reason:?}")).await;
                return true;
            }
            _ => {}
        }
        false
    }

    /// The room is gone without us asking (CONFERENCE-132): everything is released, the state
    /// says `connected: false` with no error, and nothing reconnects by itself.
    async fn on_dropped(&mut self, reason: String) {
        // Once only: the SDK closes itself after `Disconnected` and its event stream then ends,
        // which used to run this a second time (two teardown states, two `Disconnected`).
        if self.left {
            return;
        }
        self.left = true;
        self.cleanup().await;
        self.emit(CallEvent::Disconnected(reason));
    }

    async fn leave(&mut self) {
        tracing::debug!(
            "call: leaving (camera open: {})",
            self.cam.as_ref().is_some_and(|c| c.capture.is_some())
        );
        self.left = true;
        // The devices first, the room after: closing the room waits on the server, and the next
        // call (walking straight into the next meeting area) wants this camera right now.
        self.stop_mic_capture();
        self.stop_camera().await;
        tracing::debug!("call: devices released");
        let _ = tokio::time::timeout(Duration::from_secs(3), self.room.close()).await;
        self.cleanup().await;
        tracing::debug!("call: left");
    }

    /// `cleanup` (CONFERENCE-49, 4.7): the flags are reset first, then the notify.
    async fn cleanup(&mut self) {
        if let Ok(mut c) = self.filter_ctl.lock() {
            c.want = BgFilter::None;
            c.generation += 1;
        }
        self.state = self.state.torn_down();
        self.settle.cancel();
        self.stop_mic_capture();
        // Starts still in flight are void: their captures are dropped when they arrive.
        self.cam_start = None;
        self.screen_start = None;
        self.cam_gen += 1;
        self.screen_gen += 1;
        self.stop_camera().await;
        self.cam = None;
        self.cam_source = None;
        self.mic_pub = None;
        self.mic_source = None;
        self.mic_id = None;
        if let Some(mut s) = self.screen.take()
            && let Some(c) = s.capture.take()
        {
            release(c).await;
        }
        self.screen_source = None;
        self.remote_audio.clear();
        self.remote_video.clear();
        self.tiles.clear();
        self.order.clear();
        self.speaking.clear();
        self.volumes.clear_call();
        self.throttle.clear();
        if let Ok(mut m) = self.shared.slots.lock() {
            m.clear();
        }
        self.emit(CallEvent::MicLevel(0.0));
        self.notify(None);
        self.emit(CallEvent::Tiles(Vec::new()));
    }
}

/// The camera's publish options: livekit-client's, as explicit numbers (CONFERENCE-130).
fn camera_publish_options(w: u32, h: u32) -> TrackPublishOptions {
    let top = options::camera_top_preset(w, h);
    // livekit-client takes the LOWEST layer for a two-layer publish (480..960 px), the Rust SDK
    // takes the one before last, so below 960 px only the lowest preset is offered.
    let all = options::camera_simulcast_presets(w, h);
    let lower: Vec<VideoPreset> = (if w.max(h) >= 960 { &all[..] } else { &all[..1] })
        .iter()
        .map(|p| VideoPreset::new(p.width, p.height, p.max_bitrate, p.max_framerate))
        .collect();
    TrackPublishOptions {
        source: TrackSource::Camera,
        video_codec: VideoCodec::VP8,
        simulcast: true,
        video_encoding: Some(VideoEncoding {
            max_bitrate: top.max_bitrate,
            max_framerate: top.max_framerate,
        }),
        simulcast_layers: Some(lower),
        ..TrackPublishOptions::default()
    }
}

/// The screen share's: `h1080fps15` at whatever size it really is, one extra layer at half size.
fn screen_publish_options(w: u32, h: u32) -> TrackPublishOptions {
    let top = options::SCREEN_ENCODING;
    let low = options::screen_simulcast_preset(w, h, top);
    TrackPublishOptions {
        source: TrackSource::Screenshare,
        video_codec: VideoCodec::VP8,
        simulcast: true,
        video_encoding: Some(VideoEncoding {
            max_bitrate: top.max_bitrate,
            max_framerate: top.max_framerate,
        }),
        simulcast_layers: Some(vec![VideoPreset::new(
            low.width,
            low.height,
            low.max_bitrate,
            low.max_framerate,
        )]),
        ..TrackPublishOptions::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use livekit::options::compute_video_encodings;

    fn rids(e: &[libwebrtc::rtp_parameters::RtpEncodingParameters]) -> Vec<(String, f64, u64, f64)> {
        let mut v: Vec<_> = e
            .iter()
            .map(|e| {
                (
                    e.rid.clone(),
                    e.scale_resolution_down_by.unwrap_or(1.0),
                    e.max_bitrate.unwrap_or(0),
                    e.max_framerate.unwrap_or(0.0),
                )
            })
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    fn expected(e: &[options::Encoding]) -> Vec<(String, f64, u64, f64)> {
        let mut v: Vec<_> = e
            .iter()
            .map(|e| (e.rid.to_string(), e.scale_down, e.max_bitrate, e.max_framerate))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// The Rust SDK, given our explicit options, produces the encodings livekit-client does
    /// (the SDK's own presets would not: 15 fps on h180, 1.5 Mbit/s on the screen share).
    #[test]
    fn conference_130_the_sdk_encodes_what_livekit_client_encodes() {
        for (w, h) in [
            (1280, 720),
            (1920, 1080),
            (640, 360),
            (640, 480),
            (960, 720),
            (320, 180),
            (1920, 1200),
        ] {
            let o = camera_publish_options(w, h);
            assert_eq!(
                rids(&compute_video_encodings(w, h, &o)),
                expected(&options::camera_encodings(w, h)),
                "camera {w}x{h}"
            );
        }
        for (w, h) in [(1920, 1080), (1280, 720), (2560, 1440), (3840, 2160), (800, 600)] {
            let o = screen_publish_options(w, h);
            // The share is scaled to fit 1080p before it is published.
            assert_eq!(
                rids(&compute_video_encodings(w, h, &o)),
                expected(&options::screen_encodings(w, h)),
                "screen {w}x{h}"
            );
        }
    }
}
