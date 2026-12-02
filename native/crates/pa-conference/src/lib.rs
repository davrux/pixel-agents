//! The LiveKit engine (wave 4): everything a viewer does with a call that is not drawing it
//! (conference.md 2.C-2.H, 2.J, 3.4, 4, 7).
//!
//! # Layout
//!
//! Always built and tested without a network: the data-channel codec ([`packet`]), the reaction
//! rate limit ([`throttle`]), per-listener volumes ([`volume`]), the voice gate and level meter
//! ([`gate`]), the decisions of `LiveKitConference.ts` ([`decide`]), the wire parameters of
//! livekit-client 2.22 ([`options`]), the video sources and the screen-source policy
//! ([`capture`]), and the camera filters ([`filter`]: ids, generated backgrounds, the compositor).
//!
//! Behind feature `livekit` (livekit 0.12.1 without its own transports, pa-net's registered
//! instead, and the prebuilt libwebrtc named by `LK_CUSTOM_WEBRTC`, amendment A5): the engine,
//! [`Call::connect`]. Without it that returns [`CallError::NotBuilt`]. Behind `bgfilter`: the
//! segmenter pipeline on the camera track.
//!
//! # Threads
//!
//! One tokio task per call owns the room, the participants and every command; capture runs on
//! threads of its own (the microphone pump, the camera and the screen backend's), and remote audio
//! and video are drained by one task per track. No UI thread touches libwebrtc: the handle is a
//! channel plus a few shared snapshots, and video is a latest-frame slot ([`VideoSlot`]).
//!
//! # Differences from the TypeScript, recorded in `native/docs/OPEN.md`
//!
//! DEV-CONF-1 (the voice threshold gates the microphone), DEV-CONF-2 (a settings change no longer
//! undoes an in-call device choice), DEV-CONF-3 (a share ended from outside is reported).

// A pixel loop reads as `chunks_exact(4)` more clearly than as `as_chunks::<4>()` plus its remainder
// (the same decision as pa-media's).
#![allow(clippy::chunks_exact_to_as_chunks)]

#[cfg(feature = "camera")]
pub mod camera;
pub mod capture;
pub mod decide;
pub mod dispatch;
pub mod filter;
pub mod gate;
pub mod options;
pub mod packet;
pub mod platform;
pub mod throttle;
pub mod volume;

#[cfg(feature = "livekit")]
mod engine;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub use capture::{
    CameraBackend, Capture, ScreenBackend, ScreenFrame, ScreenPicker, ScreenSourceInfo,
    SyntheticCamera, SyntheticScreen, select_screen_source,
};
pub use decide::{
    AudioSettings, CallState, CaptureError, MicToggle, PublishOutcome, SettingAction, Settle,
    decide_mic_toggle, publish_outcome, settings_actions,
};
pub use filter::{BgFilter, composite_filter, cover_fit, saved_filter, unavailable_reason};
pub use options::CallOptions;
pub use packet::{DataPacket, REACTIONS, sender_label};
pub use throttle::{REACTION_GAP_MS, ReactionThrottle};
pub use volume::{VolumeBook, effective_volume, volume_key};

use pa_media::RgbaImage;

/// Event stream.
pub type EventRx<T> = tokio::sync::mpsc::UnboundedReceiver<T>;

/// The 10 ms frame of the microphone path, in milliseconds.
pub(crate) const LEVEL_FRAME_MS: u64 = 10;

/// Call errors.
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    /// Built without feature `livekit`.
    #[error("calls are not available in this build")]
    NotBuilt,
    /// The server has no LiveKit configured (`error: 'not-configured'`, CONFERENCE-10).
    #[error("Video not configured on the server.")]
    NotConfigured,
    /// Connect/publish failure.
    #[error("call: {0}")]
    Engine(String),
}

/// The server's `meetingRoomToken` reply (success shape).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenReply {
    /// LiveKit URL.
    pub url: String,
    /// JWT.
    pub token: String,
    /// Room name.
    pub room: String,
    /// Video allowed (`video: false` means audio and chat only, CONFERENCE-11).
    pub video: bool,
    /// What the reply answers: `tile` (a meeting area) or `furniture` (a monitor); empty if absent.
    pub source: String,
    /// The tile the reply answers for (CONFERENCE-09), when the reply names one.
    pub key: Option<(i64, i64)>,
}

impl TokenReply {
    /// Reads a `meetingRoomToken` reply: `error: 'not-configured'`, or a reply without a string
    /// `url` and `token`, is [`CallError::NotConfigured`] (CONFERENCE-10); `video` is true unless
    /// it is exactly `false` (CONFERENCE-11).
    pub fn from_json(v: &serde_json::Value) -> Result<TokenReply, CallError> {
        if v.get("error").and_then(|e| e.as_str()) == Some("not-configured") {
            return Err(CallError::NotConfigured);
        }
        let (Some(url), Some(token)) = (
            v.get("url").and_then(|x| x.as_str()),
            v.get("token").and_then(|x| x.as_str()),
        ) else {
            return Err(CallError::NotConfigured);
        };
        Ok(TokenReply {
            url: url.to_owned(),
            token: token.to_owned(),
            room: v
                .get("room")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_owned(),
            video: v.get("video").and_then(|x| x.as_bool()) != Some(false),
            source: v
                .get("source")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_owned(),
            key: match (
                v.get("col").and_then(serde_json::Value::as_i64),
                v.get("row").and_then(serde_json::Value::as_i64),
            ) {
                (Some(c), Some(r)) => Some((c, r)),
                _ => None,
            },
        })
    }

    /// CONFERENCE-09: the client applies a reply only if its `col,row` equals the key of its
    /// current call; a reply that names no tile, or arrives with no call pending, is not applied.
    pub fn applies_to(&self, current_call: Option<(i64, i64)>) -> bool {
        matches!((self.key, current_call), (Some(k), Some(c)) if k == c)
    }
}

/// Screen-share source (one-shot `screen:` rule, SHELL-25).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenSource {
    /// The default rule: the first screen, else the first source (and the portal's own picker
    /// where the OS shows one).
    Picker,
    /// A specific source id, the one-shot pending choice.
    Id(String),
}

/// A participant as the call UI sees it (CONFERENCE-55).
#[derive(Debug, Clone, PartialEq)]
pub struct Participant {
    /// Identity.
    pub identity: String,
    /// Display name (`You` for the local participant, the name else the identity for the rest).
    pub name: String,
    /// Speaking (`ActiveSpeakersChanged`, local included).
    pub speaking: bool,
    /// Mic not enabled (the tile's `🚫` badge).
    pub mic_muted: bool,
    /// Camera enabled.
    pub camera: bool,
    /// Has a screen share.
    pub screen: bool,
    /// The local participant.
    pub is_local: bool,
    /// Playback volume this viewer set (0..1; the local participant is always 1).
    pub volume: f32,
    /// This viewer muted the member locally (never true for the local participant).
    pub muted_locally: bool,
}

/// One input or output device.
pub use pa_audio::DeviceInfo;

/// The device pickers' data (`ConferenceDevices`, CONFERENCE-80..84).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeviceReport {
    /// Cameras.
    pub cameras: Vec<DeviceInfo>,
    /// Microphones.
    pub mics: Vec<DeviceInfo>,
    /// Speakers.
    pub speakers: Vec<DeviceInfo>,
    /// The camera in use.
    pub cam_id: Option<String>,
    /// The microphone the capture is on right now, else the remembered one (CONFERENCE-82).
    pub mic_id: Option<String>,
    /// The speaker in use.
    pub speaker_id: Option<String>,
}

/// A tile of the stage: one per participant's camera, one per screen share (CONFERENCE-50, 51).
#[derive(Debug, Clone)]
pub struct Tile {
    /// `p:<identity>` or `s:<track sid>` (the focus key).
    pub key: String,
    /// Owner.
    pub identity: String,
    /// A screen share.
    pub screen: bool,
    /// Ours (mirrored when it is a camera, CONFERENCE-51).
    pub local: bool,
    /// The frames.
    pub slot: VideoSlot,
}

/// Call events.
#[derive(Debug, Clone)]
pub enum CallEvent {
    /// The signalling connect succeeded.
    Connected,
    /// `{connected, camOn, micOn, screenOn, error?}` (CONFERENCE-48).
    State(CallState),
    /// Roster changed (any participant, track, mute, volume).
    Participants(Vec<Participant>),
    /// Tiles changed (a participant or screen share came or went).
    Tiles(Vec<Tile>),
    /// Number of screen shares changed (`onScreens`).
    Screens(usize),
    /// An accepted chat line or reaction (`local` for our own echo, `from` is the label,
    /// `identity` the sender's identity or `?`). A mute request addressed to us is acted on by the
    /// engine and surfaces as a [`CallEvent::Notice`] and a [`CallEvent::State`].
    Data {
        /// Sender label: `You`, the LiveKit name, else the identity, else `?`.
        from: String,
        /// Sender identity (ours for a local echo).
        identity: String,
        /// The packet; a chat's `at` is always set.
        packet: DataPacket,
        /// Our own echo.
        local: bool,
    },
    /// A transient message for the viewer (`onNotice`).
    Notice(String),
    /// Devices or active devices changed.
    Devices(DeviceReport),
    /// The filter in force changed (`onVideoFilter`); after a failure it is `none`.
    Filter(BgFilter),
    /// The filter failed and fell back to `none`; the text is the notice (persist `none`).
    FilterFellBack(String),
    /// Live microphone level 0..1, every 50 ms while a call is live, 0 when it ends
    /// (CONFERENCE-73).
    MicLevel(f32),
    /// Disconnected (ours, the server's or the network's). CONFERENCE-132: the window stays up.
    Disconnected(String),
}

/// An RGBA video frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaFrame {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Pixels.
    pub pixels: Vec<u8>,
    /// Monotonic sequence (upload only when it changed).
    pub seq: u64,
}

#[derive(Default)]
struct SlotInner {
    frame: Mutex<Option<Arc<RgbaFrame>>>,
    seq: AtomicU64,
    /// Size the UI draws this slot at, `width << 32 | height`; 0 = unknown.
    wanted: AtomicU64,
    /// Whether anything shows this slot. A hidden slot's receiver is paused (adaptive stream).
    hidden: AtomicBool,
    /// The `seq` of the frame the UI last took with [`VideoSlot::latest_arc`]: the engine's cue
    /// that a received frame was used, so converting the next one is worth its CPU.
    consumed: AtomicU64,
    /// When the latest frame was published, in milliseconds on [`slot_clock`].
    published_ms: AtomicU64,
}

/// A process-wide monotonic clock for [`SlotInner::published_ms`].
fn slot_clock() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// How long a published frame may sit untaken before the engine converts the next one anyway: a
/// consumer that only watches [`VideoSlot::seq`] still sees the picture move.
const UNTAKEN_FRAME_MS: u64 = 100;

/// Latest-frame slot of one remote or local track (I420 to RGBA on the track's own task, never
/// on the UI thread). The UI reads [`seq`](Self::seq) and uploads only when it changed, tells the
/// engine how big it draws the slot ([`set_wanted`](Self::set_wanted)) so adaptive stream can pick
/// a layer, and [`hide`](Self::hide)s it while nothing shows it.
#[derive(Clone, Default)]
pub struct VideoSlot {
    inner: Arc<SlotInner>,
}

impl std::fmt::Debug for VideoSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoSlot")
            .field("seq", &self.seq())
            .finish_non_exhaustive()
    }
}

impl VideoSlot {
    /// A copy of the latest frame, if any (see [`latest_arc`](Self::latest_arc) to avoid the copy).
    pub fn latest(&self) -> Option<RgbaFrame> {
        self.latest_arc().map(|f| (*f).clone())
    }

    /// The latest frame without copying its pixels.
    pub fn latest_arc(&self) -> Option<Arc<RgbaFrame>> {
        let frame = self.inner.frame.lock().ok().and_then(|g| g.clone());
        if let Some(f) = &frame {
            self.inner.consumed.fetch_max(f.seq, Ordering::AcqRel);
        }
        frame
    }

    /// Whether converting the next received frame is worth it: the slot is shown and the UI took
    /// the last picture (or has not been given one for [`UNTAKEN_FRAME_MS`]). A remote track
    /// delivers at the sender's frame rate for every participant; converting each of them to RGBA
    /// at that rate when the UI draws less often is CPU nobody sees, on the I/O runtime's workers.
    #[cfg_attr(not(feature = "livekit"), allow(dead_code))]
    pub(crate) fn wants_frame(&self) -> bool {
        if self.is_hidden() {
            return false;
        }
        let seq = self.inner.seq.load(Ordering::Acquire);
        seq == self.inner.consumed.load(Ordering::Acquire)
            || slot_clock().saturating_sub(self.inner.published_ms.load(Ordering::Relaxed))
                >= UNTAKEN_FRAME_MS
    }

    /// The sequence number of the latest frame (0 before the first).
    pub fn seq(&self) -> u64 {
        self.inner.seq.load(Ordering::Acquire)
    }

    /// Tells the engine at what size the slot is drawn, in physical pixels.
    pub fn set_wanted(&self, width: u32, height: u32) {
        self.inner.wanted.store(
            u64::from(width) << 32 | u64::from(height),
            Ordering::Relaxed,
        );
    }

    /// The size the UI asked for, if it did.
    pub fn wanted(&self) -> Option<(u32, u32)> {
        match self.inner.wanted.load(Ordering::Relaxed) {
            0 => None,
            v => Some(((v >> 32) as u32, v as u32)),
        }
    }

    /// Marks the slot shown or hidden (a hidden or occluded window pauses video receivers while
    /// audio keeps playing, conference.md 8.5).
    pub fn hide(&self, hidden: bool) {
        self.inner.hidden.store(hidden, Ordering::Relaxed);
    }

    /// Whether the UI marked it hidden.
    pub fn is_hidden(&self) -> bool {
        self.inner.hidden.load(Ordering::Relaxed)
    }

    /// Publishes a frame (the engine's side).
    pub fn publish(&self, width: u32, height: u32, pixels: Vec<u8>) {
        let seq = self.inner.seq.load(Ordering::Relaxed) + 1;
        let frame = Arc::new(RgbaFrame {
            width,
            height,
            pixels,
            seq,
        });
        if let Ok(mut g) = self.inner.frame.lock() {
            *g = Some(frame);
        }
        self.inner
            .published_ms
            .store(slot_clock(), Ordering::Relaxed);
        self.inner.seq.store(seq, Ordering::Release);
    }

    /// Drops the picture (the camera went off).
    pub fn clear(&self) {
        if let Ok(mut g) = self.inner.frame.lock() {
            *g = None;
        }
        let seq = self.inner.seq.load(Ordering::Relaxed) + 1;
        self.inner.seq.store(seq, Ordering::Release);
    }
}

/// One layer of a published track as the sender really encodes it (from `getStats`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayerInfo {
    /// Simulcast RID (`q`, `h`, `f`), empty for a single layer.
    pub rid: String,
    /// The layer is being encoded (dynacast turns unwatched layers off).
    pub active: bool,
    /// Encoded width.
    pub width: u32,
    /// Encoded height.
    pub height: u32,
    /// Encoded frames per second.
    pub fps: f64,
    /// The rate control's target, bit/s.
    pub target_bitrate: f64,
    /// The encoder in use.
    pub encoder: String,
}

/// What this client really publishes (diagnostics, and the S3 gate's sender-side evidence of
/// conference.md 8.2).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PublishInfo {
    /// `microphone`, `camera` or `screen`.
    pub source: String,
    /// The track's MIME type as published (`video/VP8`, `audio/red`...).
    pub mime_type: String,
    /// The negotiated codec's `a=fmtp` line (`usedtx=1` for DTX, `minptime=10`...).
    pub fmtp: String,
    /// More than one layer is sent.
    pub simulcasted: bool,
    /// The publication is muted.
    pub muted: bool,
    /// The layers.
    pub layers: Vec<LayerInfo>,
}

/// What a handle asks of the call's task.
// Without the engine nothing receives these; the handle still sends them (and `connect` refuses first).
#[cfg_attr(not(feature = "livekit"), allow(dead_code))]
#[derive(Debug)]
pub(crate) enum Cmd {
    Mic(bool),
    Camera(bool),
    Screen(Option<ScreenSource>),
    Chat(String),
    Reaction(String),
    RequestMute(String),
    Volume(String, f32),
    Muted(String, bool),
    Master(f32),
    Threshold(f32),
    SwitchCamera(String),
    SwitchMic(String),
    SwitchSpeaker(String),
    Settings(AudioSettings),
    Filter(BgFilter),
    CustomBackground(Option<RgbaImage>),
    RefreshDevices,
    DevicesChanged,
    Report(tokio::sync::oneshot::Sender<Vec<PublishInfo>>),
    Leave,
}

/// State a handle reads without asking the task.
#[derive(Default)]
pub(crate) struct Shared {
    pub(crate) state: Mutex<CallState>,
    pub(crate) slots: Mutex<HashMap<String, VideoSlot>>,
    pub(crate) saved_volumes: Mutex<HashMap<String, f32>>,
    pub(crate) filter: Mutex<BgFilter>,
}

impl Shared {
    pub(crate) fn slot(&self, key: &str) -> VideoSlot {
        match self.slots.lock() {
            Ok(mut m) => m.entry(key.to_owned()).or_default().clone(),
            Err(_) => VideoSlot::default(),
        }
    }
}

struct HandleInner {
    tx: tokio::sync::mpsc::UnboundedSender<Cmd>,
    shared: Arc<Shared>,
    /// The runtime of a call connected outside any (dropped, with the call, on leave).
    _runtime: Option<tokio::runtime::Runtime>,
}

impl Drop for HandleInner {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Leave);
        if let Some(rt) = self._runtime.take() {
            // Dropping a runtime from inside another one panics; this does not wait.
            rt.shutdown_background();
        }
    }
}

/// The call entry point.
pub struct Call;

impl Call {
    /// Connects with a token reply; audio flows through pa-audio's engine. Returns at once: the
    /// room connects in the background and the stream tells how it went (a connect failure is a
    /// [`CallEvent::State`] with `error`, CONFERENCE-41, and nothing else).
    ///
    /// Runs on the tokio runtime of the caller if there is one; otherwise on a runtime of its own
    /// with two workers, kept alive by the handle.
    pub fn connect(
        token: TokenReply,
        audio: &pa_audio::EngineHandle,
        opts: CallOptions,
    ) -> Result<(CallHandle, EventRx<CallEvent>), CallError> {
        #[cfg(feature = "livekit")]
        {
            engine::connect(token, audio, opts)
        }
        #[cfg(not(feature = "livekit"))]
        {
            let _ = (token, audio, opts);
            Err(CallError::NotBuilt)
        }
    }
}

/// Control handle of a running call. Cheap to clone; every method returns at once.
#[derive(Clone)]
pub struct CallHandle {
    inner: Arc<HandleInner>,
}

impl CallHandle {
    #[cfg(feature = "livekit")]
    pub(crate) fn new(
        tx: tokio::sync::mpsc::UnboundedSender<Cmd>,
        shared: Arc<Shared>,
        runtime: Option<tokio::runtime::Runtime>,
    ) -> Self {
        Self {
            inner: Arc::new(HandleInner {
                tx,
                shared,
                _runtime: runtime,
            }),
        }
    }

    fn send(&self, c: Cmd) {
        let _ = self.inner.tx.send(c);
    }

    /// Mic on/off: mutes or unmutes the publication (CONFERENCE-45); turning it on without one
    /// acquires the microphone again.
    pub fn set_mic(&self, on: bool) {
        self.send(Cmd::Mic(on));
    }
    /// Camera on/off (best effort, CONFERENCE-46).
    pub fn set_camera(&self, on: bool) {
        self.send(Cmd::Camera(on));
    }
    /// Screen share: `Some` starts one (CONFERENCE-47), `None` stops it. A failure or a cancel is
    /// `screen_on = false` with no notice.
    pub fn set_screen(&self, source: Option<ScreenSource>) {
        self.send(Cmd::Screen(source));
    }
    /// Chat (CONFERENCE-60). Empty text is ignored.
    pub fn send_chat(&self, text: &str) {
        if !text.is_empty() {
            self.send(Cmd::Chat(text.to_owned()));
        }
    }
    /// A reaction by id (one of [`REACTIONS`]), subject to the 900 ms gap (CONFERENCE-62).
    pub fn send_reaction(&self, id: &str) {
        self.send(Cmd::Reaction(id.to_owned()));
    }
    /// Ask `identity` to mute (CONFERENCE-64).
    pub fn request_mute(&self, identity: &str) {
        self.send(Cmd::RequestMute(identity.to_owned()));
    }
    /// Per-participant volume 0..1 (CONFERENCE-70); also remembered by display name.
    pub fn set_volume(&self, identity: &str, v: f32) {
        self.send(Cmd::Volume(identity.to_owned(), v));
    }
    /// "Mute for me" (CONFERENCE-70).
    pub fn set_muted(&self, identity: &str, muted: bool) {
        self.send(Cmd::Muted(identity.to_owned(), muted));
    }
    /// The playback master, 0..2 (the audio panel's `Volume`).
    pub fn set_master(&self, master: f32) {
        self.send(Cmd::Master(master));
    }
    /// The voice threshold, 0..1 (DEV-CONF-1).
    pub fn set_threshold(&self, t: f32) {
        self.send(Cmd::Threshold(t));
    }
    /// Camera device switch (CONFERENCE-83).
    pub fn switch_device(&self, camera_id: &str) {
        self.send(Cmd::SwitchCamera(camera_id.to_owned()));
    }
    /// Microphone switch: the published track stays the same, no republish (CONFERENCE-83).
    pub fn switch_mic(&self, id: &str) {
        self.send(Cmd::SwitchMic(id.to_owned()));
    }
    /// Speaker switch (CONFERENCE-83).
    pub fn switch_speaker(&self, id: &str) {
        self.send(Cmd::SwitchSpeaker(id.to_owned()));
    }
    /// The shared audio settings changed (CONFERENCE-72): what that does to the running call.
    pub fn apply_audio_settings(&self, next: AudioSettings) {
        self.send(Cmd::Settings(next));
    }
    /// Background filter (CONFERENCE-90..94).
    pub fn set_filter(&self, f: BgFilter) {
        self.send(Cmd::Filter(f));
    }
    /// The custom background image for [`BgFilter::Custom`] (cover-fitted by the engine).
    pub fn set_custom_background(&self, image: Option<RgbaImage>) {
        self.send(Cmd::CustomBackground(image));
    }
    /// Re-reads the device lists now (never asks for a permission, CONFERENCE-80).
    pub fn refresh_devices(&self) {
        self.send(Cmd::RefreshDevices);
    }
    /// The app saw a device change (pa-audio's `DevicesChanged` or `ActiveDevices`): the lists are
    /// reported at once and again 800 ms later, because the change arrives before the system has
    /// finished re-routing a capture that follows the default (CONFERENCE-80, 4.8).
    pub fn devices_changed(&self) {
        self.send(Cmd::DevicesChanged);
    }
    /// Video slot of a participant's camera (or the local preview with `None`). Created on first
    /// use; the engine fills it while a camera track exists.
    pub fn video(&self, identity: Option<&str>) -> VideoSlot {
        self.inner.shared.slot(&slot_key(identity, false))
    }
    /// Video slot of a screen share by its tile key (`s:<sid>`; the local share with `None`).
    pub fn screen_video(&self, key: Option<&str>) -> VideoSlot {
        self.inner.shared.slot(&match key {
            Some(k) => k.to_owned(),
            None => "local-screen".to_owned(),
        })
    }
    /// The state callback's current value (`currentState`).
    pub fn state(&self) -> CallState {
        self.inner
            .shared
            .state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }
    /// The filter in force.
    pub fn filter(&self) -> BgFilter {
        self.inner
            .shared
            .filter
            .lock()
            .map(|f| *f)
            .unwrap_or_default()
    }
    /// The persisted per-member volumes by name (`pa-conf-peervol`), for the store.
    pub fn saved_volumes(&self) -> HashMap<String, f32> {
        self.inner
            .shared
            .saved_volumes
            .lock()
            .map(|m| m.clone())
            .unwrap_or_default()
    }
    /// What this client really publishes, read from the sender's statistics (an empty list when
    /// the call is not up). Takes a moment: it asks libwebrtc.
    pub async fn publish_report(&self) -> Vec<PublishInfo> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.send(Cmd::Report(tx));
        rx.await.unwrap_or_default()
    }
    /// Leave: tears the call down (CONFERENCE-49) and ends the event stream.
    pub fn leave(&self) {
        self.send(Cmd::Leave);
    }
}

/// The key of a camera slot in the shared table.
pub(crate) fn slot_key(identity: Option<&str>, screen: bool) -> String {
    match (identity, screen) {
        (Some(i), false) => format!("p:{i}"),
        (None, false) => "local-cam".to_owned(),
        (Some(i), true) => format!("s:{i}"),
        (None, true) => "local-screen".to_owned(),
    }
}

/// Registers pa-net's transports with livekit-net (once), so signalling goes through the same
/// trust store as everything else (D17). Feature `transports`.
#[cfg(feature = "transports")]
pub fn install_transports(http: &pa_net::Http) {
    pa_net::livekit_transports(http.tls())
}

/// Whether background filters can run in this build (the segmenter is compiled in); the model
/// bytes are a second condition, see [`unavailable_reason`].
pub fn filters_available() -> bool {
    cfg!(feature = "bgfilter")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_51_a_received_frame_is_converted_only_once_the_ui_took_the_last_one() {
        let slot = VideoSlot::default();
        assert!(slot.wants_frame(), "nothing published yet");
        slot.publish(2, 2, vec![0; 16]);
        assert!(
            !slot.wants_frame(),
            "the picture is still untaken: skip the next conversion"
        );
        let _ = slot.latest_arc();
        assert!(
            slot.wants_frame(),
            "taken: the next one is worth converting"
        );
        slot.publish(2, 2, vec![0; 16]);
        assert!(!slot.wants_frame());
        slot.hide(true);
        let _ = slot.latest_arc();
        assert!(!slot.wants_frame(), "hidden never converts");
    }

    #[test]
    fn conference_51_a_consumer_that_only_watches_seq_still_sees_the_picture_move() {
        let slot = VideoSlot::default();
        slot.publish(2, 2, vec![0; 16]);
        assert!(!slot.wants_frame());
        std::thread::sleep(std::time::Duration::from_millis(UNTAKEN_FRAME_MS + 20));
        assert!(
            slot.wants_frame(),
            "an untaken frame goes stale and is replaced"
        );
    }

    #[test]
    fn conference_10_a_reply_without_url_or_token_is_not_configured() {
        let ok = serde_json::json!({"source":"tile","col":1,"row":2,"url":"wss://x","token":"t","room":"r","video":false});
        let r = TokenReply::from_json(&ok).unwrap();
        assert!(
            !r.video,
            "conference-11: video:false is audio and chat only"
        );
        assert!(matches!(
            TokenReply::from_json(&serde_json::json!({"error":"not-configured"})),
            Err(CallError::NotConfigured)
        ));
        assert!(matches!(
            TokenReply::from_json(&serde_json::json!({"url":"wss://x"})),
            Err(CallError::NotConfigured)
        ));
        assert!(matches!(
            TokenReply::from_json(&serde_json::json!({"url":1,"token":"t"})),
            Err(CallError::NotConfigured)
        ));
        let v = TokenReply::from_json(&serde_json::json!({"url":"u","token":"t"})).unwrap();
        assert!(v.video, "video is on unless it is exactly false");
    }

    #[test]
    fn conference_09_a_reply_applies_only_to_the_call_it_answers() {
        let r = TokenReply::from_json(&serde_json::json!({
            "source":"tile","col":13,"row":2,"url":"wss://x","token":"t","room":"r","video":true
        }))
        .unwrap();
        assert_eq!((r.source.as_str(), r.key), ("tile", Some((13, 2))));
        assert!(r.applies_to(Some((13, 2))));
        assert!(!r.applies_to(Some((13, 3))), "another tile's call");
        assert!(
            !r.applies_to(None),
            "no call pending: a late reply is dropped"
        );
        let nameless = TokenReply::from_json(&serde_json::json!({"url":"u","token":"t"})).unwrap();
        assert!(!nameless.applies_to(Some((0, 0))));
    }

    #[test]
    fn a_video_slot_is_latest_frame_wins() {
        let s = VideoSlot::default();
        assert!(s.latest().is_none());
        s.publish(2, 1, vec![1; 8]);
        s.publish(2, 1, vec![2; 8]);
        let f = s.latest().unwrap();
        assert_eq!((f.seq, f.pixels[0]), (2, 2));
        s.set_wanted(640, 360);
        assert_eq!(s.wanted(), Some((640, 360)));
        s.clear();
        assert!(s.latest().is_none());
        assert_eq!(s.seq(), 3);
    }

    #[cfg(not(feature = "livekit"))]
    #[test]
    fn without_the_engine_connect_says_so() {
        let (audio, _ev) = pa_audio::AudioEngine::start(pa_audio::EngineConfig {
            null_devices: true,
            ..Default::default()
        })
        .unwrap();
        let t = TokenReply {
            url: "ws://127.0.0.1:1".into(),
            token: "x".into(),
            room: "r".into(),
            video: true,
            source: String::new(),
            key: None,
        };
        assert!(matches!(
            Call::connect(t, &audio, CallOptions::default()),
            Err(CallError::NotBuilt)
        ));
    }
}
