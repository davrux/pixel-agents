//! Rate conversion for the rare device that will not run at 48 kHz (rubato's FFT resampler, fixed
//! ratio, one channel). Everything else in the crate is 48 kHz: Opus, the mixer and the APM.
//!
//! The converter is fed in arbitrary slices and delivers whole output chunks to a sink; nothing
//! here allocates after construction.
//!
//! Ported from `native/crates/pa-audio/src/resample.rs`.

use crate::AudioError;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

/// A streaming mono resampler between two fixed rates.
pub struct MonoResampler {
    rs: Fft<f32>,
    inbuf: Vec<f32>,
    in_fill: usize,
    outbuf: Vec<f32>,
}

impl MonoResampler {
    /// Converts `from` Hz to `to` Hz. `chunk_hint` is the input chunk the converter aims for.
    pub fn new(from: u32, to: u32, chunk_hint: usize) -> Result<Self, AudioError> {
        let rs = Fft::<f32>::new(from as usize, to as usize, chunk_hint, 1, FixedSync::Both)
            .map_err(|e| AudioError::Backend(format!("resampler {from}->{to}: {e}")))?;
        let in_chunk = rs.input_frames_max();
        let out_chunk = rs.output_frames_max();
        Ok(Self {
            rs,
            inbuf: vec![0.0; in_chunk],
            in_fill: 0,
            outbuf: vec![0.0; out_chunk],
        })
    }

    /// Input samples the converter takes per chunk.
    pub fn input_chunk(&self) -> usize {
        self.inbuf.len()
    }

    /// Pushes samples; every completed chunk's output goes to `sink`.
    pub fn process(&mut self, mut input: &[f32], sink: &mut dyn FnMut(&[f32])) {
        while !input.is_empty() {
            let take = (self.inbuf.len() - self.in_fill).min(input.len());
            self.inbuf[self.in_fill..self.in_fill + take].copy_from_slice(&input[..take]);
            self.in_fill += take;
            input = &input[take..];
            if self.in_fill < self.inbuf.len() {
                break;
            }
            self.in_fill = 0;
            let n_in = self.inbuf.len();
            let n_out = self.outbuf.len();
            let (Ok(src), Ok(mut dst)) = (
                InterleavedSlice::new(&self.inbuf[..], 1, n_in),
                InterleavedSlice::new_mut(&mut self.outbuf[..], 1, n_out),
            ) else {
                continue;
            };
            if let Ok((_, written)) = self.rs.process_into_buffer(&src, &mut dst, None) {
                sink(&self.outbuf[..written]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_keeps_its_pitch_across_44100_to_48000() {
        let mut r = MonoResampler::new(44_100, 48_000, 441).unwrap();
        let tone: Vec<f32> = (0..44_100)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44_100.0).sin())
            .collect();
        let mut out = Vec::new();
        r.process(&tone, &mut |c| out.extend_from_slice(c));
        // ~one second of output at the new rate.
        assert!((out.len() as i64 - 48_000).abs() < 1_500, "{}", out.len());
        // Zero crossings per second give the frequency back.
        let seg = &out[4_800..out.len() - 4_800];
        let crossings = seg.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        let hz = crossings as f32 * 48_000.0 / seg.len() as f32;
        assert!((hz - 1000.0).abs() < 10.0, "{hz}");
    }
}
