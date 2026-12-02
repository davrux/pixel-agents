//! Thin safe Opus wrapper over `opusic-sys` (A6: the system libopus on Linux, the bundled cmake
//! build on macOS and Windows).
//!
//! Everything here is mono at 48 kHz, which is what Mumble's legacy voice packets carry. The
//! only `unsafe` in the crate's codec path lives in this file; each block states why it is sound.
#![allow(unsafe_code)]

use crate::AudioError;
use opusic_sys as sys;
use std::ffi::CStr;
use std::os::raw::c_int;
use std::ptr::NonNull;

/// The sample rate every codec instance here runs at.
pub const RATE: u32 = 48_000;
/// The longest packet a 120 ms Opus frame can be (RFC 6716: 120 ms at 48 kHz).
pub const MAX_FRAME_SAMPLES: usize = 5_760;
/// A packet longer than this is refused on encode: it is what Mumble's client drops too
/// (`MAX_OPUS_BYTES` in `MumbleVoice.ts`).
pub const MAX_PACKET_BYTES: usize = 1_024;

fn strerror(code: c_int) -> String {
    // SAFETY: `opus_strerror` returns a pointer to a static NUL-terminated string for every
    // argument, including unknown codes.
    unsafe {
        let p = sys::opus_strerror(code);
        if p.is_null() {
            return format!("opus error {code}");
        }
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

fn err(code: c_int) -> AudioError {
    AudioError::Opus(strerror(code))
}

/// The version string of the linked libopus, for the diagnostics page.
pub fn version() -> String {
    // SAFETY: returns a static NUL-terminated string.
    unsafe {
        CStr::from_ptr(sys::opus_get_version_string())
            .to_string_lossy()
            .into_owned()
    }
}

/// Encoder (48 kHz mono, VOIP application).
pub struct Encoder {
    raw: NonNull<sys::OpusEncoder>,
}

// SAFETY: an `OpusEncoder` is a plain heap state with no thread affinity; libopus documents that
// a state may be used from any one thread at a time, and `&mut self` guarantees exactly that.
unsafe impl Send for Encoder {}

impl Encoder {
    /// Creates an encoder at `bitrate` bit/s (Mumble's client uses 32 000).
    pub fn new(bitrate: u32) -> Result<Self, AudioError> {
        let mut e: c_int = 0;
        // SAFETY: valid arguments, `e` is a valid out pointer.
        let p =
            unsafe { sys::opus_encoder_create(RATE as i32, 1, sys::OPUS_APPLICATION_VOIP, &mut e) };
        let raw = match NonNull::new(p) {
            Some(raw) if e == sys::OPUS_OK => raw,
            _ => return Err(err(e)),
        };
        let mut enc = Self { raw };
        enc.ctl_set(
            sys::OPUS_SET_BITRATE_REQUEST,
            bitrate.min(i32::MAX as u32) as i32,
        )?;
        enc.ctl_set(sys::OPUS_SET_SIGNAL_REQUEST, sys::OPUS_SIGNAL_VOICE)?;
        Ok(enc)
    }

    fn ctl_set(&mut self, request: c_int, value: i32) -> Result<(), AudioError> {
        // SAFETY: `raw` is a live encoder; every SET request taking one `opus_int32` is called
        // with exactly one i32 vararg.
        let r = unsafe { sys::opus_encoder_ctl(self.raw.as_ptr(), request, value) };
        if r == sys::OPUS_OK {
            Ok(())
        } else {
            Err(err(r))
        }
    }

    /// Changes the target bitrate of a running encoder.
    pub fn set_bitrate(&mut self, bitrate: u32) -> Result<(), AudioError> {
        self.ctl_set(
            sys::OPUS_SET_BITRATE_REQUEST,
            bitrate.min(i32::MAX as u32) as i32,
        )
    }

    /// Sets the expected packet loss in percent (0..=100), which tunes the in-band FEC.
    pub fn set_packet_loss_percent(&mut self, pct: u8) -> Result<(), AudioError> {
        self.ctl_set(
            sys::OPUS_SET_PACKET_LOSS_PERC_REQUEST,
            i32::from(pct.min(100)),
        )
    }

    /// Encodes one frame (2.5, 5, 10, 20, 40, 60, 80, 100 or 120 ms: 120, 240, 480, 960, 1920,
    /// ... samples); returns the packet length written to `out`.
    pub fn encode(&mut self, pcm: &[f32], out: &mut [u8]) -> Result<usize, AudioError> {
        if out.is_empty() {
            return Err(err(sys::OPUS_BUFFER_TOO_SMALL));
        }
        let max = out.len().min(i32::MAX as usize) as i32;
        // SAFETY: `pcm` is `pcm.len()` valid f32 (one channel, so frame_size == len) and `out`
        // is `max` writable bytes; libopus reads and writes within those bounds.
        let n = unsafe {
            sys::opus_encode_float(
                self.raw.as_ptr(),
                pcm.as_ptr(),
                pcm.len().min(i32::MAX as usize) as c_int,
                out.as_mut_ptr(),
                max,
            )
        };
        if n < 0 { Err(err(n)) } else { Ok(n as usize) }
    }

    /// Resets the encoder state (the start of a new talk spurt after a long pause).
    pub fn reset(&mut self) {
        // SAFETY: `OPUS_RESET_STATE` takes no argument.
        unsafe { sys::opus_encoder_ctl(self.raw.as_ptr(), sys::OPUS_RESET_STATE) };
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: `raw` came from `opus_encoder_create` and is destroyed exactly once.
        unsafe { sys::opus_encoder_destroy(self.raw.as_ptr()) };
    }
}

/// Decoder (48 kHz mono).
pub struct Decoder {
    raw: NonNull<sys::OpusDecoder>,
}

// SAFETY: as for `Encoder`.
unsafe impl Send for Decoder {}

impl Decoder {
    /// Creates a decoder.
    pub fn new() -> Result<Self, AudioError> {
        let mut e: c_int = 0;
        // SAFETY: valid arguments, `e` is a valid out pointer.
        let p = unsafe { sys::opus_decoder_create(RATE as i32, 1, &mut e) };
        match NonNull::new(p) {
            Some(raw) if e == sys::OPUS_OK => Ok(Self { raw }),
            _ => Err(err(e)),
        }
    }

    /// Decodes a packet (`None` = packet loss concealment of `out.len()` samples); returns the
    /// samples written. `out` must hold the whole frame: libopus refuses a short buffer.
    pub fn decode(&mut self, packet: Option<&[u8]>, out: &mut [f32]) -> Result<usize, AudioError> {
        let (data, len) = match packet {
            Some(p) if !p.is_empty() => (p.as_ptr(), p.len().min(i32::MAX as usize) as i32),
            _ => (std::ptr::null(), 0),
        };
        let frame = out.len().min(MAX_FRAME_SAMPLES) as c_int;
        // SAFETY: `data` is null with len 0 (PLC) or `len` valid bytes; `out` has at least
        // `frame` writable f32 (one channel).
        let n = unsafe {
            sys::opus_decode_float(self.raw.as_ptr(), data, len, out.as_mut_ptr(), frame, 0)
        };
        if n < 0 { Err(err(n)) } else { Ok(n as usize) }
    }

    /// Resets the decoder state.
    pub fn reset(&mut self) {
        // SAFETY: `OPUS_RESET_STATE` takes no argument.
        unsafe { sys::opus_decoder_ctl(self.raw.as_ptr(), sys::OPUS_RESET_STATE) };
    }

    /// The range coder's final state after the last packet (`OPUS_GET_FINAL_RANGE`): the
    /// bit-exactness check of RFC 6716's test vectors compares it with the encoder's.
    pub fn final_range(&mut self) -> u32 {
        let mut v: u32 = 0;
        // SAFETY: `OPUS_GET_FINAL_RANGE` writes one `opus_uint32` through its pointer argument.
        unsafe {
            sys::opus_decoder_ctl(
                self.raw.as_ptr(),
                sys::OPUS_GET_FINAL_RANGE_REQUEST,
                &mut v as *mut u32,
            );
        }
        v
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: `raw` came from `opus_decoder_create` and is destroyed exactly once.
        unsafe { sys::opus_decoder_destroy(self.raw.as_ptr()) };
    }
}

/// Duration of a packet in samples at 48 kHz from its TOC byte(s), as RFC 6716 §3.1 defines
/// them. `None` for an empty or malformed packet (a code-3 packet with no count byte, a
/// frame count of zero, or more than 120 ms in total).
///
/// This is `MumbleVoice.ts`'s `opusDurationUs`, in samples: a packet's length is read from its
/// header and never assumed, because the frame size varies by client and bitrate.
pub fn packet_duration(packet: &[u8]) -> Option<usize> {
    let toc = *packet.first()?;
    let per_frame = frame_samples(toc);
    let frames = match toc & 0x03 {
        0 => 1,
        1 | 2 => 2,
        _ => {
            let count = *packet.get(1)? & 0x3F;
            if count == 0 {
                return None;
            }
            usize::from(count)
        }
    };
    let total = per_frame * frames;
    (total <= MAX_FRAME_SAMPLES).then_some(total)
}

/// [`packet_duration`], falling back to Mumble's own 20 ms frame on anything malformed, which is
/// what `MumbleVoice.ts` does ("the decoder will reject such a packet anyway").
pub fn packet_duration_or_default(packet: &[u8]) -> usize {
    packet_duration(packet).unwrap_or(crate::MUMBLE_FRAME)
}

/// Samples per frame (48 kHz) from the configuration number in a TOC byte.
fn frame_samples(toc: u8) -> usize {
    let config = usize::from(toc >> 3);
    // 100 samples = 2.5 ms at 48 kHz units; the table is in tenths of a millisecond:
    // SILK NB/MB/WB: 10, 20, 40, 60 ms; hybrid SWB/FB: 10, 20 ms; CELT: 2.5, 5, 10, 20 ms.
    match config {
        0..=11 => [480, 960, 1920, 2880][config & 3],
        12..=15 => [480, 960][config & 1],
        _ => [120, 240, 480, 960][config & 3],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every one of the 256 TOC bytes with every frame-count code, against libopus itself.
    #[test]
    fn mumble_34_packet_duration_matches_libopus_for_every_toc() {
        for toc in 0u16..=255 {
            for code3_count in [0u8, 1, 2, 3, 6, 12, 48, 63] {
                let pkt = [toc as u8, code3_count, 0, 0];
                let ours = packet_duration(&pkt);
                // SAFETY: `pkt` is 4 valid bytes.
                let theirs = unsafe {
                    sys::opus_packet_get_nb_samples(pkt.as_ptr(), pkt.len() as i32, RATE as i32)
                };
                match ours {
                    Some(n) => assert_eq!(
                        theirs as isize, n as isize,
                        "toc {toc:#x} count {code3_count}"
                    ),
                    None => assert!(
                        theirs <= 0 || theirs as usize > MAX_FRAME_SAMPLES,
                        "toc {toc:#x} count {code3_count}: libopus says {theirs}"
                    ),
                }
            }
        }
    }

    #[test]
    fn mumble_34_packet_duration_edge_cases() {
        assert_eq!(packet_duration(&[]), None);
        // Code 3 needs a count byte.
        assert_eq!(packet_duration(&[0x03]), None);
        // CELT 20 ms single frame: config 31 (0b11111 << 3), code 0.
        assert_eq!(packet_duration(&[31 << 3]), Some(960));
        // Two frames.
        assert_eq!(packet_duration(&[(31 << 3) | 1]), Some(1920));
        // 60 ms SILK, code 3 with 2 frames = 120 ms, the maximum.
        assert_eq!(packet_duration(&[(3 << 3) | 3, 2]), Some(5760));
        // Three 60 ms frames would be 180 ms.
        assert_eq!(packet_duration(&[(3 << 3) | 3, 3]), None);
    }

    #[test]
    fn mumble_29_960_sample_frames_round_trip() {
        let mut enc = Encoder::new(32_000).unwrap();
        let mut dec = Decoder::new().unwrap();
        // A tone, 20 frames: the decoder's output must follow it (after the codec delay).
        let mut sent = Vec::new();
        let mut got = Vec::new();
        let mut out = [0u8; MAX_PACKET_BYTES];
        let mut pcm = [0f32; 960];
        for f in 0..20 {
            for (i, s) in pcm.iter_mut().enumerate() {
                let t = (f * 960 + i) as f32 / 48_000.0;
                *s = 0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
            }
            sent.extend_from_slice(&pcm);
            let n = enc.encode(&pcm, &mut out).unwrap();
            assert!(n > 0 && n < MAX_PACKET_BYTES);
            assert_eq!(packet_duration(&out[..n]), Some(960), "the TOC says 20 ms");
            let mut back = [0f32; 960];
            let m = dec.decode(Some(&out[..n]), &mut back).unwrap();
            assert_eq!(m, 960, "960-sample framing is exact");
            got.extend_from_slice(&back);
        }
        // Compare the last 10 frames' energy and best-lag correlation: the signal survived.
        let tail = 10 * 960;
        let a = &sent[sent.len() - tail..];
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let b = &got[got.len() - tail..];
        assert!(
            (rms(a) - rms(b)).abs() / rms(a) < 0.2,
            "{} vs {}",
            rms(a),
            rms(b)
        );
        let mut best = 0f32;
        for lag in 0..480 {
            let c: f32 = a
                .iter()
                .zip(&got[got.len() - tail + lag..])
                .take(tail - 480)
                .map(|(x, y)| x * y)
                .sum();
            best = best.max(c);
        }
        let norm = rms(a) * rms(b) * (tail - 480) as f32;
        assert!(best / norm > 0.9, "correlation {}", best / norm);
    }

    #[test]
    fn mumble_33_plc_returns_the_requested_frame() {
        let mut enc = Encoder::new(32_000).unwrap();
        let mut dec = Decoder::new().unwrap();
        let mut out = [0u8; MAX_PACKET_BYTES];
        let pcm = [0.1f32; 960];
        let n = enc.encode(&pcm, &mut out).unwrap();
        let mut back = [0f32; 960];
        dec.decode(Some(&out[..n]), &mut back).unwrap();
        assert_eq!(dec.decode(None, &mut back).unwrap(), 960);
    }

    #[test]
    fn invalid_input_is_an_error_not_a_crash() {
        let mut dec = Decoder::new().unwrap();
        let mut back = [0f32; 960];
        assert!(dec.decode(Some(&[0xFF, 0xFF, 0xFF]), &mut back).is_err());
        let mut enc = Encoder::new(32_000).unwrap();
        let mut out = [0u8; 100];
        // 7 samples is not a legal frame size.
        assert!(enc.encode(&[0.0; 7], &mut out).is_err());
        assert!(enc.encode(&[0.0; 960], &mut []).is_err());
    }

    #[test]
    fn version_is_reported() {
        assert!(version().to_lowercase().contains("opus"));
    }

    /// Splits a vector file into `(encoder final range, packet)`.
    fn vector_packets(bytes: &[u8]) -> Vec<(u32, &[u8])> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos + 8 <= bytes.len() {
            let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let range = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
            out.push((range, &bytes[pos + 8..pos + 8 + len]));
            pos += 8 + len;
        }
        out
    }

    fn vector_dir() -> std::path::PathBuf {
        std::path::PathBuf::from(format!("{}/fixtures/opus", env!("CARGO_MANIFEST_DIR")))
    }

    /// The IETF conformance vectors (RFC 6716 / RFC 8251, twelve streams, ~20 000 packets covering
    /// every mode, bandwidth and frame size) through libopus as this crate links it. The RFC's own
    /// bit-exactness check is the range coder's final state, which every packet carries: decoding
    /// must end each packet in the state the encoder did. With the reference decodes fetched
    /// (`native/scripts/fetch-opus-vectors.sh`) the samples are compared too (a stereo decoder, as
    /// the vectors were made; within one LSB of float rounding, the RFC's bound being far looser).
    /// And `packet_duration` is checked against what libopus actually decoded from every packet.
    #[test]
    fn mumble_29_the_ietf_opus_test_vectors_decode_conformantly() {
        let refs = std::path::PathBuf::from(format!(
            "{}/../../target/tools/opus-testvectors/x/opus_newvectors",
            env!("CARGO_MANIFEST_DIR")
        ));
        let mut packets_total = 0usize;
        let mut compared = 0usize;
        for n in 1..=12 {
            let bytes = std::fs::read(vector_dir().join(format!("testvector{n:02}.bit"))).unwrap();
            let packets = vector_packets(&bytes);
            assert!(!packets.is_empty(), "vector {n}");
            let reference: Option<Vec<i16>> =
                std::fs::read(refs.join(format!("testvector{n:02}.dec")))
                    .ok()
                    .map(|b| {
                        b.as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| i16::from_le_bytes(*c))
                            .collect()
                    });
            let mut e: c_int = 0;
            // SAFETY: valid arguments, `e` is a valid out pointer.
            let stereo = unsafe { sys::opus_decoder_create(48_000, 2, &mut e) };
            assert!(!stereo.is_null() && e == sys::OPUS_OK);
            let mut mono = Decoder::new().unwrap();
            let mut pcm: Vec<i16> = Vec::new();
            let mut stereo_out = vec![0i16; MAX_FRAME_SAMPLES * 2];
            let mut mono_out = vec![0f32; MAX_FRAME_SAMPLES];
            for (i, (range, packet)) in packets.iter().enumerate() {
                // SAFETY: `packet` is that many valid bytes; the output holds a whole 120 ms frame.
                let got = unsafe {
                    sys::opus_decode(
                        stereo,
                        packet.as_ptr(),
                        packet.len() as i32,
                        stereo_out.as_mut_ptr(),
                        MAX_FRAME_SAMPLES as i32,
                        0,
                    )
                };
                assert!(got > 0, "vector {n} packet {i}: libopus says {got}");
                let mut r: u32 = 0;
                // SAFETY: `OPUS_GET_FINAL_RANGE` writes one u32 through the pointer.
                unsafe {
                    sys::opus_decoder_ctl(
                        stereo,
                        sys::OPUS_GET_FINAL_RANGE_REQUEST,
                        &mut r as *mut u32,
                    );
                }
                assert_eq!(r, *range, "vector {n} packet {i}: final range");
                pcm.extend_from_slice(&stereo_out[..got as usize * 2]);
                // The duration read from the header is what the decoder produced; the mono
                // decoder Mumble uses produces the same number of samples.
                assert_eq!(
                    packet_duration(packet),
                    Some(got as usize),
                    "vector {n} packet {i}: TOC duration"
                );
                assert_eq!(
                    mono.decode(Some(packet), &mut mono_out).unwrap(),
                    got as usize
                );
            }
            // SAFETY: created above, destroyed once.
            unsafe { sys::opus_decoder_destroy(stereo) };
            if let Some(reference) = reference {
                assert_eq!(pcm.len(), reference.len(), "vector {n}: sample count");
                let worst = pcm
                    .iter()
                    .zip(&reference)
                    .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
                    .max()
                    .unwrap();
                assert!(
                    worst <= 1,
                    "vector {n}: {worst} LSB from the reference decode"
                );
                compared += 1;
            }
            packets_total += packets.len();
        }
        assert!(packets_total > 20_000, "{packets_total} packets");
        println!(
            "opus vectors: {packets_total} packets, final range exact for all; samples compared \
             against the reference decode for {compared} of 12 vectors"
        );
    }
}
