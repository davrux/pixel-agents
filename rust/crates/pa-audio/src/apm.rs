//! Echo cancellation and noise suppression behind one trait, so both backends have to pass the
//! same echo test (gate S8, `tests/apm_echo.rs`) before either is the default (D20).
//!
//! * [`SonoraApm`]: sonora 0.3.0, a Rust port of WebRTC's audio processing (AEC3, NS, high-pass).
//!   Always built.
//! * `WebrtcApm` (feature `apm-webrtc`): libwebrtc's `AudioProcessingModule` through the LiveKit
//!   binding, which exposes four switches (aec, agc, hpf, ns) and nothing else. Nothing is tuned.
//!
//! Both work on exactly 10 ms of 48 kHz mono per call: 480 samples.
//!
//! Ported from `native/crates/pa-audio/src/apm.rs`.

use crate::{Apm, ApmBackend, AudioError};
use sonora::config::{EchoCanceller, HighPassFilter, NoiseSuppression, NoiseSuppressionLevel};
use sonora::{AudioProcessing, Config, StreamConfig};

/// Samples in the 10 ms frame both backends take.
pub const FRAME: usize = 480;

/// Builds the backend that is the default on this build, or a named one.
///
/// The default is sonora until libwebrtc's gate S8 numbers have been read ([`WEBRTC_S8_PASSED`]);
/// see `docs/OPEN.md` for the measured echo-return-loss-enhancement of each.
pub fn new_apm(backend: ApmBackend) -> Result<Box<dyn Apm>, AudioError> {
    match backend {
        ApmBackend::Sonora => Ok(Box::new(SonoraApm::new(true))),
        #[cfg(feature = "apm-webrtc")]
        ApmBackend::Webrtc => Ok(Box::new(webrtc::WebrtcApm::new(true))),
        #[cfg(not(feature = "apm-webrtc"))]
        ApmBackend::Webrtc => Err(AudioError::Backend(
            "this build does not link libwebrtc (feature `apm-webrtc`)".into(),
        )),
    }
}

/// Whether gate S8 has been read for the libwebrtc backend and passed (ERLE >= 20 dB, NS >= 10 dB,
/// `tests/apm_echo.rs`, numbers recorded in `native/docs/OPEN.md`). A backend that has not been
/// measured, or that missed, is not the default, whatever features the build links: the app build
/// links libwebrtc for LiveKit anyway, and must not silently pick an echo canceller nobody has
/// measured. Read 2026-11-27 against libwebrtc 0.4.2's archive (ERLE 57.6 dB, NS 15.2 dB, a
/// near-end talker passing at -0.8 dB), so a build that links it uses it (D20). Flip this back,
/// not the feature, if a new archive or binding ever misses.
pub const WEBRTC_S8_PASSED: bool = true;

/// The backend a build uses when nobody chose: libwebrtc when the build links it and
/// [`WEBRTC_S8_PASSED`], sonora otherwise.
pub fn default_backend() -> ApmBackend {
    if cfg!(feature = "apm-webrtc") && WEBRTC_S8_PASSED {
        ApmBackend::Webrtc
    } else {
        ApmBackend::Sonora
    }
}

/// sonora as the echo canceller.
pub struct SonoraApm {
    apm: AudioProcessing,
    ns: bool,
    tmp: [f32; FRAME],
    junk: [f32; FRAME],
}

impl SonoraApm {
    fn config(ns: bool) -> Config {
        Config {
            // The browser's echoCancellation:true also runs the high-pass filter.
            high_pass_filter: Some(HighPassFilter::default()),
            echo_canceller: Some(EchoCanceller::default()),
            noise_suppression: ns.then(|| NoiseSuppression {
                level: NoiseSuppressionLevel::High,
                ..Default::default()
            }),
            // AGC off: the sensitivity slider is the manual replacement (micGraph.ts).
            gain_controller2: None,
            ..Default::default()
        }
    }

    /// A new processor at 48 kHz mono, with noise suppression on or off.
    pub fn new(ns: bool) -> Self {
        let apm = AudioProcessing::builder()
            .config(Self::config(ns))
            .capture_config(StreamConfig::new(48_000, 1))
            .render_config(StreamConfig::new(48_000, 1))
            .build();
        Self {
            apm,
            ns,
            tmp: [0.0; FRAME],
            junk: [0.0; FRAME],
        }
    }
}

impl Apm for SonoraApm {
    fn process_reverse(&mut self, far: &[f32]) {
        if far.len() != FRAME {
            return;
        }
        self.tmp.copy_from_slice(far);
        let _ = self.apm.process_render_f32(&[&self.tmp[..]], &mut [&mut self.junk[..]]);
    }

    fn process_capture(&mut self, near: &mut [f32]) {
        if near.len() != FRAME {
            return;
        }
        self.tmp.copy_from_slice(near);
        let _ = self.apm.process_capture_f32(&[&self.tmp[..]], &mut [near]);
    }

    fn set_noise_suppression(&mut self, on: bool) {
        if on != self.ns {
            self.ns = on;
            self.apm.apply_config(Self::config(on));
        }
    }

    fn backend(&self) -> ApmBackend {
        ApmBackend::Sonora
    }
}

#[cfg(feature = "apm-webrtc")]
mod webrtc {
    use super::FRAME;
    use crate::{Apm, ApmBackend};
    use libwebrtc::native::apm::AudioProcessingModule;

    /// libwebrtc's AudioProcessingModule: echo cancellation, high-pass, optional noise suppression.
    /// The binding takes `i16`, so frames are converted in and out.
    pub struct WebrtcApm {
        apm: AudioProcessingModule,
        ns: bool,
        pcm: [i16; FRAME],
    }

    impl WebrtcApm {
        /// A new module (aec on, agc off, hpf on, ns as given).
        pub fn new(ns: bool) -> Self {
            Self {
                apm: AudioProcessingModule::new(true, false, true, ns),
                ns,
                pcm: [0; FRAME],
            }
        }
    }

    fn to_i16(x: f32) -> i16 {
        (x * 32768.0).round().clamp(-32768.0, 32767.0) as i16
    }

    impl Apm for WebrtcApm {
        fn process_reverse(&mut self, far: &[f32]) {
            if far.len() != FRAME {
                return;
            }
            for (d, s) in self.pcm.iter_mut().zip(far) {
                *d = to_i16(*s);
            }
            let _ = self.apm.process_reverse_stream(&mut self.pcm, 48_000, 1);
        }

        fn process_capture(&mut self, near: &mut [f32]) {
            if near.len() != FRAME {
                return;
            }
            for (d, s) in self.pcm.iter_mut().zip(near.iter()) {
                *d = to_i16(*s);
            }
            if self.apm.process_stream(&mut self.pcm, 48_000, 1).is_ok() {
                for (d, s) in near.iter_mut().zip(&self.pcm) {
                    *d = f32::from(*s) / 32768.0;
                }
            }
        }

        fn set_noise_suppression(&mut self, on: bool) {
            // The binding fixes ns at construction: rebuild (drops the echo model, which is the
            // price of the four-switch interface).
            if on != self.ns {
                *self = Self::new(on);
            }
        }

        fn backend(&self) -> ApmBackend {
            ApmBackend::Webrtc
        }
    }
}
