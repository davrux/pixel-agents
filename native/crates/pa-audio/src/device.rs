//! Device enumeration and stream configuration over cpal.
//!
//! On Linux the host is the sound server (PulseAudio, or PipeWire through pipewire-pulse) wherever
//! one runs, and ALSA only where none does. ALSA lists sound CARDS: a headset shows up as
//! `sysdefault:CARD=Wireless`, a Bluetooth or virtual device not at all, and a card the sound
//! server holds refuses to open. The server lists the devices a person has, under the names every
//! other program shows them by.
//!
//! Listing never opens a device: ALSA's `supports_input()` probes by opening every PCM, which
//! wakes sleeping USB hardware and can block on a busy one, so the lists come from the direction
//! each device's description declares. Raw hardware nodes (`hw:`, `plughw:`, the surround and
//! IEC-958 variants) are hidden from the pickers unless asked for: they are what ALSA enumerates
//! and what a person choosing a headset does not want to see forty times. A sound server's
//! monitor sources are hidden for the same reason: "Monitor of <speakers>" records what the
//! speakers play, which is never the microphone somebody is looking for.

use crate::{AudioError, DeviceInfo, Devices, SAMPLE_RATE};
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{Device, DeviceDirection, Host, SampleFormat, StreamConfig, SupportedStreamConfigRange};

/// How ids of the sound server's devices start (cpal's `HostId::PulseAudio`, which exists on
/// Linux only, so it is matched by name).
const PULSE_PREFIX: &str = "pulseaudio:";

/// Playback period asked of a sound server, in milliseconds: with the double buffer cpal sets up
/// that is a 40 ms latency target.
const SERVER_PLAYBACK_MS: u32 = 20;
/// Capture fragment asked of a sound server, in milliseconds (one DSP frame).
const SERVER_CAPTURE_MS: u32 = 10;

/// The buffer size to ask for. A sound server MUST be told: its defaults are sized for a music
/// player (seconds of playback queued, capture handed over in fragments as long). Measured with
/// `scripts/audio-server-check.sh` on PipeWire: a tone played and recorded back arrives after
/// 60 ms with these sizes, and after more than five seconds or not at all without them. A device
/// opened directly keeps its own default.
fn buffer_size(dev: &Device, dir: Dir, rate: u32) -> cpal::BufferSize {
    let server = dev
        .id()
        .is_ok_and(|i| i.to_string().starts_with(PULSE_PREFIX));
    if !server {
        return cpal::BufferSize::Default;
    }
    let ms = match dir {
        Dir::Input => SERVER_CAPTURE_MS,
        Dir::Output => SERVER_PLAYBACK_MS,
    };
    cpal::BufferSize::Fixed(server_frames(rate, ms))
}

/// Frames in `ms` milliseconds at `rate`, never zero.
fn server_frames(rate: u32, ms: u32) -> u32 {
    (rate / 1000 * ms).max(1)
}

/// Direction of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    /// Microphone side.
    Input,
    /// Speaker side.
    Output,
}

/// Whether the pickers show this device id (host-prefixed, e.g. `alsa:sysdefault:CARD=PCH`).
pub fn is_listable(id: &str) -> bool {
    if let Some(name) = id.strip_prefix(PULSE_PREFIX) {
        return !name.ends_with(".monitor");
    }
    let Some(rest) = id.strip_prefix("alsa:") else {
        return true;
    };
    let name = rest.split([':', ',']).next().unwrap_or(rest);
    matches!(
        name,
        "default" | "sysdefault" | "hdmi" | "pipewire" | "pulse"
    )
}

/// Display label of a device: the description's name, plus the card line for ALSA hints.
fn label_of(dev: &Device, id: &str) -> String {
    dev.description()
        .map(|d| d.to_string())
        .unwrap_or_else(|_| id.to_string())
}

/// Lists the devices of a host.
pub fn enumerate(host: &Host, list_all: bool) -> Devices {
    let default_in = host
        .default_input_device()
        .and_then(|d| d.id().ok())
        .map(|i| i.to_string());
    let default_out = host
        .default_output_device()
        .and_then(|d| d.id().ok())
        .map(|i| i.to_string());
    let mut out = Devices::default();
    let Ok(devices) = host.devices() else {
        return out;
    };
    for dev in devices {
        let Ok(id) = dev.id().map(|i| i.to_string()) else {
            continue;
        };
        if !list_all && !is_listable(&id) {
            continue;
        }
        let direction = dev
            .description()
            .map(|d| d.direction())
            .unwrap_or(DeviceDirection::Duplex);
        let label = label_of(&dev, &id);
        if matches!(direction, DeviceDirection::Input | DeviceDirection::Duplex) {
            out.inputs.push(DeviceInfo {
                is_default: default_in.as_deref() == Some(id.as_str()),
                id: id.clone(),
                label: label.clone(),
            });
        }
        if matches!(direction, DeviceDirection::Output | DeviceDirection::Duplex) {
            out.outputs.push(DeviceInfo {
                is_default: default_out.as_deref() == Some(id.as_str()),
                id,
                label,
            });
        }
    }
    out
}

/// The host to list and open devices on: the platform's preferred one (on Linux a sound server
/// before ALSA), or with `direct` the sound cards themselves.
pub fn host(direct: bool) -> Host {
    #[cfg(target_os = "linux")]
    if direct && let Ok(alsa) = cpal::host_from_id(cpal::HostId::Alsa) {
        return alsa;
    }
    let _ = direct;
    cpal::default_host()
}

/// Whether `host` should be replaced by a fresh [`host`]`(false)`: it lost its sound server
/// (a restarted server does not bring the old connection back, and every list from it is an
/// error from then on), or it is the ALSA fallback and a sound server has appeared since.
pub fn is_stale(host: &Host) -> bool {
    host.devices().is_err() || cpal::available_hosts().first() != Some(&host.id())
}

/// Every device id the host reports, unfiltered (for "is the device I chose still there").
pub fn all_ids(host: &Host) -> Vec<String> {
    let mut ids: Vec<String> = host
        .devices()
        .map(|d| {
            d.filter_map(|d| d.id().ok().map(|i| i.to_string()))
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids
}

/// Finds a device by id.
pub fn find(host: &Host, id: &str) -> Option<Device> {
    let did = id.parse::<cpal::DeviceId>().ok()?;
    host.device_by_id(&did)
}

/// The default device of a direction.
pub fn default_device(host: &Host, dir: Dir) -> Option<Device> {
    match dir {
        Dir::Input => host.default_input_device(),
        Dir::Output => host.default_output_device(),
    }
}

/// A stream configuration chosen for a device.
#[derive(Debug, Clone)]
pub struct Chosen {
    /// The cpal config.
    pub config: StreamConfig,
    /// The sample format to open it with.
    pub format: SampleFormat,
}

fn score(r: &SupportedStreamConfigRange) -> (u8, u8, u8) {
    // Prefer 48 kHz inside the range, then f32, then fewer channels (mono best, stereo next).
    let rate = u8::from(r.min_sample_rate() <= SAMPLE_RATE && SAMPLE_RATE <= r.max_sample_rate());
    let fmt = match r.sample_format() {
        SampleFormat::F32 => 3,
        SampleFormat::I16 => 2,
        SampleFormat::I32 | SampleFormat::U16 => 1,
        _ => 0,
    };
    let ch = match r.channels() {
        1 => 3,
        2 => 2,
        _ => 1,
    };
    (rate, fmt, ch)
}

/// Picks the stream configuration for a device: 48 kHz where it offers it, else the nearest
/// supported rate (the engine resamples), f32 where it offers it, the fewest channels.
pub fn choose_config(dev: &Device, dir: Dir) -> Result<Chosen, AudioError> {
    let ranges: Vec<SupportedStreamConfigRange> = match dir {
        Dir::Input => dev.supported_input_configs().map(Iterator::collect),
        Dir::Output => dev.supported_output_configs().map(Iterator::collect),
    }
    .map_err(|e| AudioError::Backend(e.to_string()))?;
    let best = ranges
        .iter()
        .filter(|r| SupportedFormat::supported(r.sample_format()))
        .max_by_key(|r| score(r))
        .ok_or_else(|| AudioError::NoDevice("no usable stream configuration".into()))?;
    let rate = if best.min_sample_rate() <= SAMPLE_RATE && SAMPLE_RATE <= best.max_sample_rate() {
        SAMPLE_RATE
    } else if SAMPLE_RATE < best.min_sample_rate() {
        best.min_sample_rate()
    } else {
        best.max_sample_rate()
    };
    Ok(Chosen {
        config: StreamConfig {
            channels: best.channels(),
            sample_rate: rate,
            buffer_size: buffer_size(dev, dir, rate),
        },
        format: best.sample_format(),
    })
}

/// The sample formats the stream builders convert from and to.
pub struct SupportedFormat;

impl SupportedFormat {
    /// Whether the engine can open a stream of this format.
    pub fn supported(f: SampleFormat) -> bool {
        matches!(
            f,
            SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16 | SampleFormat::I32
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickers_hide_raw_alsa_nodes_and_keep_the_useful_ones() {
        for shown in [
            "alsa:default",
            "alsa:sysdefault:CARD=Wireless",
            "alsa:hdmi:CARD=Generic,DEV=0",
            "wasapi:{0.0.1}",
            "coreaudio:abc",
        ] {
            assert!(is_listable(shown), "{shown}");
        }
        for hidden in [
            "alsa:hw:CARD=0,DEV=0",
            "alsa:plughw:CARD=0,DEV=0",
            "alsa:front:CARD=Generic_1,DEV=0",
            "alsa:surround51:CARD=Generic_1,DEV=0",
            "alsa:iec958:CARD=Wireless,DEV=0",
            "alsa:null",
        ] {
            assert!(!is_listable(hidden), "{hidden}");
        }
    }

    #[test]
    fn a_sound_servers_devices_are_listed_and_its_monitors_are_not() {
        for shown in [
            "pulseaudio:alsa_output.usb-Headset-00.analog-stereo",
            "pulseaudio:alsa_input.usb-Headset-00.mono-fallback",
            "pulseaudio:bluez_output.AA_BB_CC.1",
        ] {
            assert!(is_listable(shown), "{shown}");
        }
        assert!(!is_listable(
            "pulseaudio:alsa_output.usb-Headset-00.analog-stereo.monitor"
        ));
    }

    #[test]
    fn a_sound_server_is_asked_for_conversation_sized_buffers() {
        assert_eq!(server_frames(48_000, SERVER_CAPTURE_MS), 480);
        assert_eq!(server_frames(48_000, SERVER_PLAYBACK_MS), 960);
        assert_eq!(server_frames(500, SERVER_CAPTURE_MS), 1);
    }
}
