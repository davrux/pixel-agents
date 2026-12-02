//! The signal-processing half of libDF (`libDF/src/lib.rs`, commit d375b2d8), single channel.
//!
//! STFT with the Vorbis window at fft 960 / hop 480, the ERB filter bank, the band normalisations
//! that make the network's input features, and the band-gain application.

use realfft::num_complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// The complex sample type of the spectra.
pub type Complex32 = num_complex::Complex32;

const MEAN_NORM_INIT: [f32; 2] = [-60., -90.];
const UNIT_NORM_INIT: [f32; 2] = [0.001, 0.0001];

fn freq2erb(freq_hz: f32) -> f32 {
    9.265 * (freq_hz / (24.7 * 9.265)).ln_1p()
}

fn erb2freq(n_erb: f32) -> f32 {
    24.7 * 9.265 * ((n_erb / 9.265).exp() - 1.)
}

/// ERB band widths in FFT bins.
pub fn erb_fb(sr: usize, fft_size: usize, nb_bands: usize, min_nb_freqs: usize) -> Vec<usize> {
    let nyq_freq = sr / 2;
    let freq_width = sr as f32 / fft_size as f32;
    let erb_low: f32 = freq2erb(0.);
    let erb_high: f32 = freq2erb(nyq_freq as f32);
    let mut erb = vec![0; nb_bands];
    let step = (erb_high - erb_low) / nb_bands as f32;
    let min_nb_freqs = min_nb_freqs as i32;
    let mut prev_freq = 0;
    let mut freq_over = 0;
    for i in 1..nb_bands + 1 {
        let f = erb2freq(erb_low + i as f32 * step);
        let fb = (f / freq_width).round() as usize;
        let mut nb_freqs = fb as i32 - prev_freq as i32 - freq_over;
        if nb_freqs < min_nb_freqs {
            freq_over = min_nb_freqs - nb_freqs;
            nb_freqs = min_nb_freqs;
        } else {
            freq_over = 0
        }
        erb[i - 1] = nb_freqs as usize;
        prev_freq = fb;
    }
    erb[nb_bands - 1] += 1;
    let total = erb.iter().sum::<usize>();
    let want = fft_size / 2 + 1;
    if total > want {
        erb[nb_bands - 1] -= total - want;
    }
    erb
}

/// `calc_norm_alpha`: the exponential-smoothing coefficient for a time constant, rounded down to
/// the shortest decimal that is below 1.
pub fn calc_norm_alpha(sr: usize, hop_size: usize, tau: f32) -> f32 {
    let dt = hop_size as f32 / sr as f32;
    let alpha = f32::exp(-dt / tau);
    let mut a = 1.0;
    let mut precision = 3;
    while a >= 1.0 {
        a = (alpha * 10i32.pow(precision) as f32).round() / 10i32.pow(precision) as f32;
        precision += 1;
    }
    a
}

/// STFT / feature state of one channel.
pub struct DfDsp {
    frame_size: usize,
    window_size: usize,
    fft_forward: Arc<dyn RealToComplex<f32>>,
    fft_inverse: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    wnorm: f32,
    erb: Vec<usize>,
    analysis_mem: Vec<f32>,
    analysis_scratch: Vec<Complex32>,
    synthesis_mem: Vec<f32>,
    synthesis_scratch: Vec<Complex32>,
    mean_norm_state: Vec<f32>,
    unit_norm_state: Vec<f32>,
}

impl DfDsp {
    /// Builds the transforms and the ERB bank.
    pub fn new(
        sr: usize,
        fft_size: usize,
        hop_size: usize,
        nb_bands: usize,
        min_nb_freqs: usize,
    ) -> Self {
        assert!(hop_size * 2 <= fft_size);
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(fft_size);
        let backward = planner.plan_fft_inverse(fft_size);
        let window_size_h = fft_size / 2;
        let pi = std::f64::consts::PI;
        // The Vorbis window: sin(pi/2 * sin^2(pi * n / N)).
        let mut window = vec![0.0; fft_size];
        for (i, w) in window.iter_mut().enumerate() {
            let sin = (0.5 * pi * (i as f64 + 0.5) / window_size_h as f64).sin();
            *w = (0.5 * pi * sin * sin).sin() as f32;
        }
        Self {
            frame_size: hop_size,
            window_size: fft_size,
            analysis_scratch: forward.make_scratch_vec(),
            synthesis_scratch: backward.make_scratch_vec(),
            fft_forward: forward,
            fft_inverse: backward,
            window,
            wnorm: 1. / (fft_size.pow(2) as f32 / (2 * hop_size) as f32),
            erb: erb_fb(sr, fft_size, nb_bands, min_nb_freqs),
            analysis_mem: vec![0.; fft_size - hop_size],
            synthesis_mem: vec![0.; fft_size - hop_size],
            mean_norm_state: Vec::new(),
            unit_norm_state: Vec::new(),
        }
    }

    /// Initial values of the running normalisations.
    pub fn init_norm_states(&mut self, nb_df_freqs: usize) {
        let nb_erb = self.erb.len();
        let step = (MEAN_NORM_INIT[1] - MEAN_NORM_INIT[0]) / (nb_erb - 1) as f32;
        self.mean_norm_state = (0..nb_erb)
            .map(|i| MEAN_NORM_INIT[0] + i as f32 * step)
            .collect();
        let step = (UNIT_NORM_INIT[1] - UNIT_NORM_INIT[0]) / (nb_df_freqs - 1) as f32;
        self.unit_norm_state = (0..nb_df_freqs)
            .map(|i| UNIT_NORM_INIT[0] + i as f32 * step)
            .collect();
    }

    /// One hop of time signal to one spectrum.
    pub fn analysis(&mut self, input: &[f32], output: &mut [Complex32]) {
        let mut buf = self.fft_forward.make_input_vec();
        let split = self.window_size - self.frame_size;
        let (buf_first, buf_second) = buf.split_at_mut(split);
        let (window_first, window_second) = self.window.split_at(split);
        // The first part of the window lies on the previous frame...
        for ((&y, &w), x) in self
            .analysis_mem
            .iter()
            .zip(window_first)
            .zip(buf_first.iter_mut())
        {
            *x = y * w;
        }
        // ...the second on the new one.
        for ((&y, &w), x) in input.iter().zip(window_second).zip(buf_second.iter_mut()) {
            *x = y * w;
        }
        let analysis_split = self.analysis_mem.len() - self.frame_size;
        if analysis_split > 0 {
            self.analysis_mem.rotate_left(self.frame_size);
        }
        for (x, &y) in self.analysis_mem[analysis_split..].iter_mut().zip(input) {
            *x = y
        }
        self.fft_forward
            .process_with_scratch(&mut buf, output, &mut self.analysis_scratch)
            .expect("FFT forward failed");
        // Normalisation is applied in analysis only.
        for x in output.iter_mut() {
            *x *= self.wnorm;
        }
    }

    /// One spectrum to one hop of time signal (overlap-add).
    pub fn synthesis(&mut self, input: &mut [Complex32], output: &mut [f32]) {
        let mut x = self.fft_inverse.make_output_vec();
        match self
            .fft_inverse
            .process_with_scratch(input, &mut x, &mut self.synthesis_scratch)
        {
            // The imaginary parts of DC and Nyquist are ignored by the transform.
            Err(realfft::FftError::InputValues(_, _)) => (),
            Err(e) => panic!("Error during fft_inverse: {e:?}"),
            Ok(_) => (),
        }
        for (v, &w) in x.iter_mut().zip(&self.window) {
            *v *= w;
        }
        let (x_first, x_second) = x.split_at(self.frame_size);
        for ((&xi, &mem), out) in x_first
            .iter()
            .zip(&self.synthesis_mem)
            .zip(output.iter_mut())
        {
            *out = xi + mem;
        }
        let split = self.synthesis_mem.len() - self.frame_size;
        if split > 0 {
            self.synthesis_mem.rotate_left(self.frame_size);
        }
        let (s_first, s_second) = self.synthesis_mem.split_at_mut(split);
        let (xs_first, xs_second) = x_second.split_at(split);
        for (&xi, mem) in xs_first.iter().zip(s_first.iter_mut()) {
            *mem += xi;
        }
        for (&xi, mem) in xs_second.iter().zip(s_second.iter_mut()) {
            *mem = xi;
        }
    }

    /// ERB-band log energies with the running mean removed (the network's first input).
    pub fn feat_erb(&mut self, input: &[Complex32], alpha: f32, output: &mut [f32]) {
        compute_band_corr(output, input, &self.erb);
        for o in output.iter_mut() {
            *o = (*o + 1e-10).log10() * 10.;
        }
        band_mean_norm_erb(output, &mut self.mean_norm_state, alpha);
    }

    /// The lowest bins, each divided by the square root of its running magnitude (the second input).
    pub fn feat_cplx(&mut self, input: &[Complex32], alpha: f32, output: &mut [Complex32]) {
        output.clone_from_slice(input);
        band_unit_norm(output, &mut self.unit_norm_state, alpha)
    }

    /// Multiplies each ERB band of a spectrum by its gain.
    pub fn apply_mask(&self, spec: &mut [Complex32], gains: &[f32]) {
        let mut bcsum = 0;
        for (&band_size, &g) in self.erb.iter().zip(gains) {
            for s in &mut spec[bcsum..bcsum + band_size] {
                *s *= g;
            }
            bcsum += band_size;
        }
    }
}

fn band_mean_norm_erb(xs: &mut [f32], state: &mut [f32], alpha: f32) {
    for (x, s) in xs.iter_mut().zip(state.iter_mut()) {
        *s = *x * (1. - alpha) + *s * alpha;
        *x -= *s;
        *x /= 40.;
    }
}

fn band_unit_norm(xs: &mut [Complex32], state: &mut [f32], alpha: f32) {
    for (x, s) in xs.iter_mut().zip(state.iter_mut()) {
        *s = x.norm() * (1. - alpha) + *s * alpha;
        *x /= s.sqrt();
    }
}

fn compute_band_corr(out: &mut [f32], x: &[Complex32], erb_fb: &[usize]) {
    out.fill(0.0);
    let mut bcsum = 0;
    for (&band_size, out_b) in erb_fb.iter().zip(out.iter_mut()) {
        let k = 1. / band_size as f32;
        for j in 0..band_size {
            let idx = bcsum + j;
            *out_b += (x[idx].re * x[idx].re + x[idx].im * x[idx].im) * k;
        }
        bcsum += band_size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_erb_bands_tile_the_spectrum() {
        let erb = erb_fb(48_000, 960, 32, 2);
        assert_eq!(erb.len(), 32);
        assert_eq!(erb.iter().sum::<usize>(), 481);
        assert!(erb.iter().all(|&b| b >= 2));
        // Narrow at the bottom, wide at the top, as an ERB scale is.
        assert!(erb[0] < erb[31]);
    }

    #[test]
    fn norm_alpha_for_one_second_at_a_10_ms_hop_is_0_99() {
        assert_eq!(calc_norm_alpha(48_000, 480, 1.0), 0.99);
    }

    /// With no processing between analysis and synthesis the pair reconstructs the signal, one
    /// hop late: the property the whole filter's output rests on.
    #[test]
    fn analysis_then_synthesis_reconstructs_the_input() {
        let mut d = DfDsp::new(48_000, 960, 480, 32, 2);
        let n = 480 * 30;
        let x: Vec<f32> = (0..n)
            .map(|i| 0.3 * (i as f32 * 0.05).sin() + 0.2 * (i as f32 * 0.31).cos())
            .collect();
        let mut y = vec![0f32; n];
        for k in 0..n / 480 {
            let mut spec = vec![Complex32::default(); 481];
            d.analysis(&x[k * 480..(k + 1) * 480], &mut spec);
            d.synthesis(&mut spec, &mut y[k * 480..(k + 1) * 480]);
        }
        // Output hop k is input hop k-1 (the overlap-add delay).
        let err: f32 = (480 * 2..n).map(|i| (y[i] - x[i - 480]).powi(2)).sum();
        let sig: f32 = (480 * 2..n).map(|i| x[i - 480].powi(2)).sum();
        assert!(
            10.0 * (err / sig).log10() < -60.0,
            "{}",
            10.0 * (err / sig).log10()
        );
    }
}
