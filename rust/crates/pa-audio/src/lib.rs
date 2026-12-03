//! The single audio engine shared by Mumble, LiveKit, chimes and race sound.
//!
//! Ported from `native/crates/pa-audio` with no behavioural change; every module keeps the path it
//! had there. **Native only**: it opens devices through cpal and links libopus, neither of which
//! exists in a browser, so the Bevy client's WASM build leaves it out. The engine runs its own
//! threads (no async runtime); a Bevy plugin keeps the [`EngineHandle`] in a resource and drains the
//! `std::sync::mpsc::Receiver<EngineEvent>` from [`AudioEngine::start`] with `try_recv` each frame.
//!
//! One capture stream and one playback stream, both 48 kHz mono as far as everything above the
//! device is concerned. Capture: APM (behind [`Apm`]) -> optional DeepFilterNet3 -> gain ->
//! limiter -> meter, tapped as 960-sample frames for Mumble and 10 ms frames for LiveKit
//! ([`MicTap`]). One [`Mixer`] for Mumble speakers, call participants, chimes and race sound,
//! whose output is the APM's reverse stream. Callbacks never lock or allocate (`rtrb` rings).
//!
//! Devices are opened lazily (UI-91): nothing opens at start-up, the playback stream opens when
//! something is to be heard and closes after it has been idle, the capture stream opens with the
//! first [`MicTap`] and closes with the last. A hidden window with nobody on a call therefore
//! costs nothing here.
//!
//! The pieces, bottom up: [`opus`] (codec), [`synth`] (chimes and race sound as buffers and a
//! streaming voice), [`mixer`], [`apm`] and [`chain`] (capture processing), [`resample`], the
//! DeepFilterNet3 port in `dfn3`, and [`engine`] with its [`device`] handling on top.

pub mod apm;
pub mod chain;
pub mod device;
#[cfg(feature = "dfn3")]
pub mod dfn3;
pub mod engine;
pub mod mixer;
pub mod opus;
pub mod resample;
pub mod synth;

pub use chain::{CaptureChain, ChainProcessor, level_from_rms};
pub use engine::{AudioEngine, EngineHandle, MicTap, RaceHandle, Sound};
#[doc(hidden)]
pub use mixer::OfflineMixer;
pub use mixer::{Mixer, SourceConfig, SourceGroup, SourceHandle, SourceId};

/// The engine's fixed sample rate.
pub const SAMPLE_RATE: u32 = 48_000;
/// Mumble frame: 20 ms at 48 kHz.
pub const MUMBLE_FRAME: usize = 960;
/// LiveKit frame: 10 ms at 48 kHz.
pub const LIVEKIT_FRAME: usize = 480;

/// Audio errors.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// No device of that kind / id.
    #[error("no such device: {0}")]
    NoDevice(String),
    /// Backend failure.
    #[error("audio backend: {0}")]
    Backend(String),
    /// Opus failure.
    #[error("opus: {0}")]
    Opus(String),
}

/// A device as offered to the pickers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Stable id (backend name).
    pub id: String,
    /// Display label.
    pub label: String,
    /// The system default.
    pub is_default: bool,
}

/// Device lists (refreshed on hot-plug: 750 ms settle + 2 s poll).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    /// Inputs.
    pub inputs: Vec<DeviceInfo>,
    /// Outputs.
    pub outputs: Vec<DeviceInfo>,
}

/// Engine start configuration.
#[derive(Debug, Clone, Default)]
pub struct EngineConfig {
    /// Input device id, `None` = default.
    pub input: Option<String>,
    /// Output device id, `None` = default.
    pub output: Option<String>,
    /// Start without opening devices: a virtual 10 ms clock pumps the mixer and an injectable
    /// capture feed stands in for the microphone (tests, `--smoke`).
    pub null_devices: bool,
    /// Talk to the sound cards directly (ALSA on Linux) even where a sound server runs. The tests
    /// that open devices set it together with a private ALSA configuration whose every PCM is a
    /// null device: through a sound server they would play into, and record from, the hardware
    /// of whoever runs them.
    pub direct_devices: bool,
    /// List every device the host reports, including the raw and virtual ones (ALSA's `hw:`,
    /// `plughw:`, `null`...) that the pickers hide.
    pub list_all_devices: bool,
    /// Which APM backend; `None` = the build's default.
    pub apm: Option<ApmBackend>,
    /// The DeepFilterNet3 model archive (the bundle's `deepfilter/DeepFilterNet3_onnx.tar.gz`).
    pub deepfilter_model: Option<std::path::PathBuf>,
}

/// Events the engine reports.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    /// Device list changed.
    DevicesChanged(Devices),
    /// The active input/output changed (incl. fallback after unplug).
    ActiveDevices {
        /// Input id.
        input: Option<String>,
        /// Output id.
        output: Option<String>,
    },
    /// The neural noise filter was asked for and could not run; the chain fell back to the
    /// standard suppression. The text completes "Noise filter unavailable: ".
    NoiseFilterUnavailable(String),
    /// A recoverable backend error.
    Error(String),
}

/// Which APM backend runs (D20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApmBackend {
    /// libwebrtc's AudioProcessingModule (feature `apm-webrtc`).
    Webrtc,
    /// sonora.
    Sonora,
}

/// Echo cancellation / noise suppression, behind one trait so both backends pass gate S8.
/// Frames are exactly 480 samples (10 ms at 48 kHz); anything else is ignored.
pub trait Apm: Send {
    /// Feeds 10 ms of the far-end (mixer output).
    fn process_reverse(&mut self, far: &[f32]);
    /// Processes 10 ms of microphone audio in place.
    fn process_capture(&mut self, near: &mut [f32]);
    /// NS on/off (off while DeepFilterNet3 runs).
    fn set_noise_suppression(&mut self, on: bool);
    /// Which backend this is.
    fn backend(&self) -> ApmBackend;
}

/// Noise filter choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoiseFilter {
    /// APM's NS.
    #[default]
    Standard = 0,
    /// DeepFilterNet3 (feature `dfn3`).
    DeepFilter = 1,
    /// None.
    Off = 2,
}
