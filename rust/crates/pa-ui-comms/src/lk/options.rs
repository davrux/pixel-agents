//! What goes on the wire (CONFERENCE-40, 130; conference.md 8.2): the defaults of livekit-client
//! 2.22.0 that the TypeScript client never overrides, written down as data so that Electron peers
//! receive from this client what they receive from each other.
//!
//! [`camera_encodings`] and [`screen_encodings`] are `computeVideoEncodings` of
//! `LK/room/participant/publishUtils.ts` for the two sources the client publishes; the recorded
//! output of the original for a range of sizes is part of `tests/fixtures/oracle.json`
//! (`tools/oracle.mts`) and `conference_130_encodings_equal_livekit_clients` in `tests/oracle.rs`
//! compares against it. The engine hands the same numbers to the Rust SDK as explicit options (its
//! own presets differ from livekit-client's: 15 fps on h180, 1.5 Mbit/s on the screen share); what
//! the SFU then reports is asserted live by `tests/s3_join.rs` (`tools/s3.sh`).

/// One simulcast layer as livekit-client encodes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Encoding {
    /// `q`, `h` or `f`.
    pub rid: char,
    /// `scaleResolutionDownBy`.
    pub scale_down: f64,
    /// `maxBitrate` in bit/s.
    pub max_bitrate: u64,
    /// `maxFramerate`.
    pub max_framerate: f64,
}

/// A resolution with its encoding limits (`VideoPreset`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    /// Width px.
    pub width: u32,
    /// Height px.
    pub height: u32,
    /// Bit/s.
    pub max_bitrate: u64,
    /// Frames per second.
    pub max_framerate: f64,
}

const fn p(width: u32, height: u32, max_bitrate: u64, max_framerate: f64) -> Preset {
    Preset {
        width,
        height,
        max_bitrate,
        max_framerate,
    }
}

/// `VideoPresets` (16:9), in table order.
pub const PRESETS_169: [Preset; 9] = [
    p(160, 90, 90_000, 20.0),
    p(320, 180, 160_000, 20.0),
    p(384, 216, 180_000, 20.0),
    p(640, 360, 450_000, 20.0),
    p(960, 540, 800_000, 25.0),
    p(1280, 720, 1_700_000, 30.0),
    p(1920, 1080, 3_000_000, 30.0),
    p(2560, 1440, 5_000_000, 30.0),
    p(3840, 2160, 8_000_000, 30.0),
];

/// `VideoPresets43`, in table order.
pub const PRESETS_43: [Preset; 9] = [
    p(160, 120, 70_000, 20.0),
    p(240, 180, 125_000, 20.0),
    p(320, 240, 140_000, 20.0),
    p(480, 360, 330_000, 20.0),
    p(640, 480, 500_000, 20.0),
    p(720, 540, 600_000, 25.0),
    p(960, 720, 1_300_000, 30.0),
    p(1440, 1080, 2_300_000, 30.0),
    p(1920, 1440, 3_800_000, 30.0),
];

/// `defaultSimulcastPresets169`: h180 and h360.
pub const SIMULCAST_169: [Preset; 2] = [PRESETS_169[1], PRESETS_169[3]];
/// `defaultSimulcastPresets43`.
pub const SIMULCAST_43: [Preset; 2] = [PRESETS_43[1], PRESETS_43[3]];

/// The camera capture request: `VideoPresets.h720.resolution`, 1280x720 at 30 (CONFERENCE-130).
pub const CAMERA_CAPTURE: Preset = PRESETS_169[5];
/// The screen-share capture request: ideal 1920x1080 at 30 (`ScreenSharePresets.h1080fps30`).
pub const SCREEN_CAPTURE: (u32, u32, u32) = (1920, 1080, 30);
/// `ScreenSharePresets.h1080fps15.encoding`: what a screen share is encoded at.
pub const SCREEN_ENCODING: Preset = p(1920, 1080, 2_500_000, 15.0);
/// `AudioPresets.music`: the microphone's Opus bitrate (CONFERENCE-130).
pub const MIC_BITRATE: u64 = 48_000;

fn aspect(w: u32, h: u32) -> f64 {
    if w > h {
        f64::from(w) / f64::from(h)
    } else {
        f64::from(h) / f64::from(w)
    }
}

fn is_169(w: u32, h: u32) -> bool {
    let ar = aspect(w, h);
    (ar - 16.0 / 9.0).abs() < (ar - 4.0 / 3.0).abs()
}

/// `determineAppropriateEncoding` for a camera with codec VP8: the first preset whose width
/// reaches the longer side, the last one if none does.
pub fn camera_top_preset(w: u32, h: u32) -> Preset {
    let table = if is_169(w, h) { &PRESETS_169 } else { &PRESETS_43 };
    let size = w.max(h);
    let mut chosen = table[0];
    for preset in table {
        chosen = *preset;
        if preset.width >= size {
            break;
        }
    }
    chosen
}

/// The simulcast layers below the top one, lowest first, that livekit-client would use for a
/// camera of this size (`defaultSimulcastLayers`).
pub fn camera_simulcast_presets(w: u32, h: u32) -> [Preset; 2] {
    if is_169(w, h) { SIMULCAST_169 } else { SIMULCAST_43 }
}

/// `encodingsFromPresets`: layers lowest first, rids by INDEX (`q`, `h`, `f`), so a two-layer
/// publish is `q` and `h`, as in livekit-client.
fn from_presets(w: u32, h: u32, presets: &[Preset], source_fps: Option<f64>) -> Vec<Encoding> {
    const RIDS: [char; 3] = ['q', 'h', 'f'];
    let size = w.min(h);
    presets
        .iter()
        .zip(RIDS)
        .map(|(preset, rid)| {
            let preset_side = preset.width.min(preset.height);
            let fps = match source_fps {
                Some(s) if preset.max_framerate > 0.0 => s.min(preset.max_framerate),
                _ => preset.max_framerate,
            };
            Encoding {
                rid,
                scale_down: (f64::from(size) / f64::from(preset_side)).max(1.0),
                max_bitrate: preset.max_bitrate,
                max_framerate: fps,
            }
        })
        .collect()
}

/// Simulcast layers for a source of `w` x `h` whose top layer is `top` and whose lower layers are
/// `lower` (lowest first): the three-layer form from a longer side of 960, two from 480, one below.
fn layers(w: u32, h: u32, top: Preset, lower: &[Preset]) -> Vec<Encoding> {
    let size = w.max(h);
    let original = Preset {
        width: w,
        height: h,
        ..top
    };
    let source_fps = Some(top.max_framerate);
    let low = lower.first().copied();
    let mid = lower.get(1).copied();
    if let (true, Some(low), Some(mid)) = (size >= 960, low, mid) {
        return from_presets(w, h, &[low, mid, original], source_fps);
    }
    if let (true, Some(low)) = (size >= 480, low) {
        return from_presets(w, h, &[low, original], source_fps);
    }
    from_presets(w, h, &[original], None)
}

/// The camera's encodings (simulcast on, codec VP8): what `computeVideoEncodings(false, w, h,
/// {simulcast: true, videoCodec: 'vp8'})` returns.
pub fn camera_encodings(w: u32, h: u32) -> Vec<Encoding> {
    layers(w, h, camera_top_preset(w, h), &camera_simulcast_presets(w, h))
}

/// `computeDefaultScreenShareSimulcastPresets` for the share's top preset: one layer at half the
/// size and the same frame rate.
pub fn screen_simulcast_preset(w: u32, h: u32, top: Preset) -> Preset {
    let fps = top.max_framerate;
    p(
        w / 2,
        h / 2,
        (top.max_bitrate / (4 * (top.max_framerate / fps) as u64).max(1)).max(150_000),
        fps,
    )
}

/// The screen share's encodings: `screenShareEncoding` (h1080fps15) whatever the real size, one
/// extra layer at half size.
pub fn screen_encodings(w: u32, h: u32) -> Vec<Encoding> {
    let lower = screen_simulcast_preset(w, h, SCREEN_ENCODING);
    layers(w, h, SCREEN_ENCODING, &[lower])
}

/// Explicit publish options matching livekit-client 2.22.0's defaults.
#[derive(Clone)]
pub struct CallOptions {
    /// Adaptive stream (true): receivers report what they show, the SFU sends only that.
    pub adaptive_stream: bool,
    /// Dynacast (true): layers nobody subscribes to are not encoded.
    pub dynacast: bool,
    /// Opus bitrate (48 kbit/s), DTX and RED on.
    pub audio_bitrate: u32,
    /// Screen share frame rate (15).
    pub screen_fps: u32,
    /// How long a signalling attempt may take (`websocketTimeout`, 15 s).
    pub connect_timeout: std::time::Duration,
    /// The shared audio settings the call starts with (device, master, gain, threshold).
    pub audio: crate::lk::AudioSettings,
    /// The remembered camera filter (`pa-conf-filter`), applied to every camera track.
    pub filter: crate::lk::BgFilter,
    /// The custom background image, cover-fitted already, if one was stored.
    pub custom_background: Option<crate::lk::media::RgbaImage>,
    /// Persisted per-member volumes by name (`pa-conf-peervol`).
    pub saved_volumes: Vec<(String, f32)>,
    /// The bytes of `selfie_segmenter.tflite` for the background filters (feature `bgfilter`); without
    /// them every filter but `none` fails with a notice.
    pub segmenter_model: Option<std::sync::Arc<[u8]>>,
    /// The camera backend; `None` = this build's platform default, if any.
    pub camera: Option<std::sync::Arc<dyn crate::lk::capture::CameraBackend>>,
    /// The camera picked last, `(id, label)`: the first open of this call uses it when it is still
    /// there (see `crate::devices::remembered_camera`); `None` = the system's first camera.
    pub camera_pref: Option<(String, String)>,
    /// The screen backend; `None` = this build's platform default, if any.
    pub screen: Option<std::sync::Arc<dyn crate::lk::capture::ScreenBackend>>,
    /// The text of the audio engine's latest microphone error, if any (`EngineEvent::Error` of the
    /// form `microphone: ...`, which only the app, owner of the event stream, sees). A refusal in it
    /// turns the microphone's "device unavailable" into the permission wording (CONFERENCE-42).
    pub mic_last_error: Option<std::sync::Arc<dyn Fn() -> Option<String> + Send + Sync>>,
    /// Whether the video request of the token reply allows a camera on join (`video`,
    /// CONFERENCE-11); set from the reply by [`crate::lk::Call::connect`], not by the caller.
    pub video: bool,
}

impl std::fmt::Debug for CallOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallOptions")
            .field("adaptive_stream", &self.adaptive_stream)
            .field("dynacast", &self.dynacast)
            .field("audio_bitrate", &self.audio_bitrate)
            .field("screen_fps", &self.screen_fps)
            .field("filter", &self.filter)
            .finish_non_exhaustive()
    }
}

impl Default for CallOptions {
    fn default() -> Self {
        Self {
            adaptive_stream: true,
            dynacast: true,
            audio_bitrate: MIC_BITRATE as u32,
            screen_fps: 15,
            connect_timeout: std::time::Duration::from_secs(15),
            audio: crate::lk::AudioSettings::default(),
            filter: crate::lk::BgFilter::None,
            custom_background: None,
            saved_volumes: Vec::new(),
            segmenter_model: None,
            camera: None,
            camera_pref: None,
            screen: None,
            mic_last_error: None,
            video: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(rid: char, scale: f64, bitrate: u64, fps: f64) -> Encoding {
        Encoding {
            rid,
            scale_down: scale,
            max_bitrate: bitrate,
            max_framerate: fps,
        }
    }

    #[test]
    fn conference_130_camera_720p_has_three_layers() {
        assert_eq!(
            camera_encodings(1280, 720),
            vec![
                enc('q', 4.0, 160_000, 20.0),
                enc('h', 2.0, 450_000, 20.0),
                enc('f', 1.0, 1_700_000, 30.0),
            ]
        );
    }

    #[test]
    fn conference_130_screen_1080p_has_two_layers_at_15_fps() {
        assert_eq!(
            screen_encodings(1920, 1080),
            vec![enc('q', 2.0, 625_000, 15.0), enc('h', 1.0, 2_500_000, 15.0)]
        );
    }

    #[test]
    fn a_small_camera_gets_fewer_layers() {
        assert_eq!(camera_encodings(640, 360).len(), 2);
        assert_eq!(camera_encodings(320, 180).len(), 1);
    }
}
