//! DeepFilterNet3 (MUMBLE-31): the neural noise filter, a Rust port of the part of upstream libDF
//! that the Electron client runs as `df_bg.wasm`.
//!
//! Two halves, as upstream:
//!
//! * the **DSP** (`dsp`): a 960-point STFT at a 480-sample hop with the Vorbis window, the ERB
//!   filter bank, the running mean/unit normalisation that makes the network's input features,
//!   band gains and the deep-filtering FIR over the last five frames. Ported line for line from
//!   `libDF/src/lib.rs` at the commit the wasm was built from (`d375b2d8`).
//! * the **network**: the three ONNX models of the model archive (`enc`, `erb_dec`, `df_dec`), run on
//!   tract as *pulsed* (streaming) graphs with a pulse of one frame, exactly as `libDF/src/tract.rs`
//!   builds them. The frame logic around them (rolling spectrum buffers, the stage thresholds, the
//!   lookahead) is `DfTract::process` for one channel.
//!
//! Frames are 480 samples (10 ms); the filter adds 30 ms of algorithmic delay, as in the browser.
//! It is not real-time safe (tract allocates): it runs on the DSP thread, never in a callback.
//! `tests/dfn3_oracle.rs` runs it against what `df_bg.wasm` produces under Node for the same input.

mod dsp;

use crate::AudioError;
use dsp::{Complex32, DfDsp};
use std::collections::{HashMap, VecDeque};
use std::io::{Cursor, Read};
use std::path::Path;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::shapefactoid;
use tract_pulse::internal::{PulsedModel, PulsedModelExt};

fn err(what: &str, e: impl std::fmt::Display) -> AudioError {
    AudioError::Backend(format!("DeepFilterNet3: {what}: {e}"))
}

/// The model archive: three ONNX graphs and the training configuration.
struct Archive {
    enc: Vec<u8>,
    erb_dec: Vec<u8>,
    df_dec: Vec<u8>,
    config: Ini,
}

/// A minimal INI reader: `[section]`, `key = value`, `#`/`;` comments.
struct Ini(HashMap<(String, String), String>);

impl Ini {
    fn parse(text: &str) -> Self {
        let mut map = HashMap::new();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = s.trim().to_string();
            } else if let Some((k, v)) = line.split_once('=') {
                map.insert(
                    (section.clone(), k.trim().to_string()),
                    v.trim().to_string(),
                );
            }
        }
        Self(map)
    }

    fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.0
            .get(&(section.to_string(), key.to_string()))
            .map(String::as_str)
    }

    fn num<T: std::str::FromStr>(&self, section: &str, key: &str) -> Result<T, AudioError> {
        self.get(section, key)
            .ok_or_else(|| err("config", format!("[{section}] {key} is missing")))?
            .parse()
            .map_err(|_| err("config", format!("[{section}] {key} is not a number")))
    }
}

impl Archive {
    fn read(bytes: &[u8]) -> Result<Self, AudioError> {
        let gz = flate2::read::GzDecoder::new(bytes);
        let mut tar = tar::Archive::new(gz);
        let (mut enc, mut erb_dec, mut df_dec, mut config) =
            (Vec::new(), Vec::new(), Vec::new(), String::new());
        for entry in tar.entries().map_err(|e| err("archive", e))? {
            let mut entry = entry.map_err(|e| err("archive entry", e))?;
            let path = entry
                .path()
                .map_err(|e| err("archive path", e))?
                .into_owned();
            if path.ends_with("enc.onnx") {
                entry
                    .read_to_end(&mut enc)
                    .map_err(|e| err("enc.onnx", e))?;
            } else if path.ends_with("erb_dec.onnx") {
                entry
                    .read_to_end(&mut erb_dec)
                    .map_err(|e| err("erb_dec.onnx", e))?;
            } else if path.ends_with("df_dec.onnx") {
                entry
                    .read_to_end(&mut df_dec)
                    .map_err(|e| err("df_dec.onnx", e))?;
            } else if path.ends_with("config.ini") {
                entry
                    .read_to_string(&mut config)
                    .map_err(|e| err("config.ini", e))?;
            }
        }
        if enc.is_empty() || erb_dec.is_empty() || df_dec.is_empty() || config.is_empty() {
            return Err(err(
                "archive",
                "enc.onnx, erb_dec.onnx, df_dec.onnx and config.ini are all needed",
            ));
        }
        Ok(Self {
            enc,
            erb_dec,
            df_dec,
            config: Ini::parse(&config),
        })
    }
}

type Runnable = TypedSimpleState;

fn onnx_model(bytes: &[u8]) -> Result<InferenceModel, AudioError> {
    tract_onnx::onnx()
        .with_ignore_output_shapes(true)
        .model_for_read(&mut Cursor::new(bytes))
        .map_err(|e| err("reading a model", e))
}

/// Pulses a typed model along the symbol `S` with a pulse of one frame.
fn pulse(m: TypedModel, s: Symbol) -> Result<TypedModel, AudioError> {
    let pulsed = PulsedModel::new(&m, s, &1.to_dim()).map_err(|e| err("pulsing a model", e))?;
    pulsed
        .into_typed()
        .map_err(|e| err("typing a pulsed model", e))
}

fn runnable(m: TypedModel) -> Result<Runnable, AudioError> {
    let plan = m
        .into_optimized()
        .map_err(|e| err("optimizing a model", e))?
        .into_runnable()
        .map_err(|e| err("planning a model", e))?;
    plan.spawn().map_err(|e| err("creating model state", e))
}

fn init_encoder(bytes: &[u8], nb_erb: usize, nb_df: usize) -> Result<Runnable, AudioError> {
    let mut m = onnx_model(bytes)?;
    let s = m.symbols.sym("S");
    let feat_erb = InferenceFact::dt_shape(f32::datum_type(), shapefactoid!(1, 1, s, nb_erb));
    let feat_spec = InferenceFact::dt_shape(f32::datum_type(), shapefactoid!(1, 2, s, nb_df));
    m = m
        .with_input_fact(0, feat_erb)
        .and_then(|m| m.with_input_fact(1, feat_spec))
        .and_then(|m| m.with_input_names(["feat_erb", "feat_spec"]))
        .map_err(|e| err("encoder inputs", e))?;
    m.analyse(true)
        .map_err(|e| err("analysing the encoder", e))?;
    let mut m = m.into_typed().map_err(|e| err("typing the encoder", e))?;
    m.declutter()
        .map_err(|e| err("decluttering the encoder", e))?;
    runnable(pulse(m, s)?)
}

fn init_erb_decoder(bytes: &[u8], conv_ch: usize, nb_erb: usize) -> Result<Runnable, AudioError> {
    let mut m = onnx_model(bytes)?;
    let s = m.symbols.sym("S");
    let n_hidden = conv_ch * nb_erb / 4;
    let e3f = nb_erb / 4;
    let e1f = nb_erb / 2;
    let f = |shape| InferenceFact::dt_shape(f32::datum_type(), shape);
    m = m
        .with_input_fact(0, f(shapefactoid!(1, s, n_hidden)))
        .and_then(|m| m.with_input_fact(1, f(shapefactoid!(1, conv_ch, s, e3f))))
        .and_then(|m| m.with_input_fact(2, f(shapefactoid!(1, conv_ch, s, e3f))))
        .and_then(|m| m.with_input_fact(3, f(shapefactoid!(1, conv_ch, s, e1f))))
        .and_then(|m| m.with_input_fact(4, f(shapefactoid!(1, conv_ch, s, nb_erb))))
        .and_then(|m| m.with_input_names(["emb", "e3", "e2", "e1", "e0"]))
        .map_err(|e| err("ERB decoder inputs", e))?;
    m.analyse(true)
        .map_err(|e| err("analysing the ERB decoder", e))?;
    let mut m = m
        .into_typed()
        .map_err(|e| err("typing the ERB decoder", e))?;
    m.declutter()
        .map_err(|e| err("decluttering the ERB decoder", e))?;
    // One channel: upstream's mean-over-channels mask reduction is the identity, so it is not wired.
    runnable(pulse(m, s)?)
}

fn init_df_decoder(
    bytes: &[u8],
    conv_ch: usize,
    nb_erb: usize,
    nb_df: usize,
) -> Result<Runnable, AudioError> {
    let mut m = onnx_model(bytes)?;
    let s = m.symbols.sym("S");
    let n_hidden = conv_ch * nb_erb / 4;
    let f = |shape| InferenceFact::dt_shape(f32::datum_type(), shape);
    m = m
        .with_input_fact(0, f(shapefactoid!(1, s, n_hidden)))
        .and_then(|m| m.with_input_fact(1, f(shapefactoid!(1, conv_ch, s, nb_df))))
        .and_then(|m| m.with_input_names(["emb", "c0"]))
        .map_err(|e| err("DF decoder inputs", e))?;
    m.analyse(true)
        .map_err(|e| err("analysing the DF decoder", e))?;
    let mut m = m
        .into_typed()
        .map_err(|e| err("typing the DF decoder", e))?;
    m.declutter()
        .map_err(|e| err("decluttering the DF decoder", e))?;
    runnable(pulse(m, s)?)
}

/// LSNR thresholds (dB) deciding which stages run on a frame (upstream's `RuntimeParams` defaults).
const MIN_DB_THRESH: f32 = -10.0;
const MAX_DB_ERB_THRESH: f32 = 30.0;
const MAX_DB_DF_THRESH: f32 = 20.0;

/// The neural noise filter for one mono 48 kHz stream.
pub struct DeepFilter {
    enc: Runnable,
    erb_dec: Runnable,
    df_dec: Runnable,
    dsp: DfDsp,
    hop: usize,
    nb_erb: usize,
    nb_df: usize,
    n_freqs: usize,
    df_order: usize,
    lookahead: usize,
    alpha: f32,
    /// Fraction of the noisy signal mixed back (`None` = no limit).
    atten_lim: Option<f32>,
    /// Enhanced stage-1 spectra, `df_order + conv_lookahead` of them.
    rolling_y: VecDeque<Vec<Complex32>>,
    /// Noisy spectra, `max(df_order, lookahead)` of them.
    rolling_x: VecDeque<Vec<Complex32>>,
    skip_counter: usize,
    erb_feat: Vec<f32>,
    cplx_feat: Vec<Complex32>,
}

impl DeepFilter {
    /// Loads the model archive (`DeepFilterNet3_onnx.tar.gz`) and builds the runtime.
    /// `atten_lim_db` of 100 or more removes all the noise the model finds (MUMBLE-31 uses 100).
    pub fn from_archive(path: &Path, atten_lim_db: f32) -> Result<Self, AudioError> {
        let bytes = std::fs::read(path)
            .map_err(|e| err("reading the model", format!("{}: {e}", path.display())))?;
        Self::from_bytes(&bytes, atten_lim_db)
    }

    /// As [`Self::from_archive`], from the archive's bytes.
    pub fn from_bytes(bytes: &[u8], atten_lim_db: f32) -> Result<Self, AudioError> {
        let a = Archive::read(bytes)?;
        let cfg = &a.config;
        match cfg.get("train", "model") {
            Some("deepfilternet3") => {}
            Some(other) => return Err(err("model", format!("unsupported model type {other}"))),
            None => return Err(err("model", "config.ini names no model type")),
        }
        let sr: usize = cfg.num("df", "sr")?;
        let hop: usize = cfg.num("df", "hop_size")?;
        let fft_size: usize = cfg.num("df", "fft_size")?;
        let nb_erb: usize = cfg.num("df", "nb_erb")?;
        let nb_df: usize = cfg.num("df", "nb_df")?;
        let min_nb_erb_freqs: usize = cfg.num("df", "min_nb_erb_freqs")?;
        let df_order: usize = cfg
            .num("df", "df_order")
            .or_else(|_| cfg.num("deepfilternet", "df_order"))?;
        let df_lookahead: usize = cfg
            .num("df", "df_lookahead")
            .or_else(|_| cfg.num("deepfilternet", "df_lookahead"))?;
        let conv_lookahead: usize = cfg.num("deepfilternet", "conv_lookahead")?;
        let conv_ch: usize = cfg.num("deepfilternet", "conv_ch")?;
        if sr != 48_000 || hop != 480 || fft_size != 960 {
            return Err(err(
                "config",
                format!("expected 48 kHz, hop 480, fft 960; got {sr}, {hop}, {fft_size}"),
            ));
        }
        let alpha = match cfg.get("df", "norm_alpha") {
            Some(a) => a.parse::<f32>().map_err(|_| err("config", "norm_alpha"))?,
            None => dsp::calc_norm_alpha(sr, hop, cfg.num::<f32>("df", "norm_tau")?),
        };
        let enc = init_encoder(&a.enc, nb_erb, nb_df)?;
        let erb_dec = init_erb_decoder(&a.erb_dec, conv_ch, nb_erb)?;
        let df_dec = init_df_decoder(&a.df_dec, conv_ch, nb_erb, nb_df)?;
        let n_freqs = fft_size / 2 + 1;
        let lookahead = conv_lookahead.max(df_lookahead);
        let zero = || vec![Complex32::default(); n_freqs];
        let rolling_y = (0..df_order + conv_lookahead).map(|_| zero()).collect();
        let rolling_x = (0..df_order.max(lookahead)).map(|_| zero()).collect();
        let lim = atten_lim_db.abs();
        let atten_lim = if lim >= 100.0 {
            None
        } else if lim < 0.01 {
            Some(1.0)
        } else {
            Some(10f32.powf(-lim / 20.0))
        };
        let mut dsp = DfDsp::new(sr, fft_size, hop, nb_erb, min_nb_erb_freqs);
        dsp.init_norm_states(nb_df);
        Ok(Self {
            enc,
            erb_dec,
            df_dec,
            dsp,
            hop,
            nb_erb,
            nb_df,
            n_freqs,
            df_order,
            lookahead,
            alpha,
            atten_lim,
            rolling_y,
            rolling_x,
            skip_counter: 0,
            erb_feat: vec![0.0; nb_erb],
            cplx_feat: vec![Complex32::default(); nb_df],
        })
    }

    /// Samples per frame (480).
    pub fn frame_len(&self) -> usize {
        self.hop
    }

    /// Which stages the local SNR allows: (apply gains, apply zero gains, apply deep filtering).
    fn apply_stages(lsnr: f32) -> (bool, bool, bool) {
        if lsnr < MIN_DB_THRESH {
            (false, true, false)
        } else if lsnr > MAX_DB_ERB_THRESH {
            (false, false, false)
        } else if lsnr > MAX_DB_DF_THRESH {
            (true, false, false)
        } else {
            (true, false, true)
        }
    }

    /// Filters 480 samples in place and returns the frame's local SNR estimate in dB.
    pub fn process_frame(&mut self, frame: &mut [f32]) -> Result<f32, AudioError> {
        if frame.len() != self.hop {
            return Err(err(
                "frame",
                format!("expected {} samples, got {}", self.hop, frame.len()),
            ));
        }
        let rms = frame.iter().map(|x| x * x).sum::<f32>() / frame.len() as f32;
        if rms < 1e-7 {
            self.skip_counter += 1;
        } else {
            self.skip_counter = 0;
        }
        if self.skip_counter > 5 {
            frame.fill(0.0);
            return Ok(-15.0);
        }

        // Signal model: y = f(s + n) = f(x).
        self.rolling_y.pop_front();
        self.rolling_x.pop_front();
        let mut spec = vec![Complex32::default(); self.n_freqs];
        self.dsp.analysis(frame, &mut spec);
        self.rolling_y.push_back(spec.clone());
        self.rolling_x.push_back(spec.clone());
        if self.atten_lim == Some(1.0) {
            return Ok(35.0);
        }

        // Features, then the encoder.
        self.dsp.feat_erb(&spec, self.alpha, &mut self.erb_feat);
        self.dsp
            .feat_cplx(&spec[..self.nb_df], self.alpha, &mut self.cplx_feat);
        let mut cplx = Vec::with_capacity(2 * self.nb_df);
        cplx.extend(self.cplx_feat.iter().map(|c| c.re));
        cplx.extend(self.cplx_feat.iter().map(|c| c.im));
        let erb_in = Tensor::from_shape(&[1, 1, 1, self.nb_erb], &self.erb_feat)
            .map_err(|e| err("tensor", e))?;
        let cplx_in =
            Tensor::from_shape(&[1, 2, 1, self.nb_df], &cplx).map_err(|e| err("tensor", e))?;
        let mut enc_out = self
            .enc
            .run(tvec!(erb_in.into(), cplx_in.into()))
            .map_err(|e| err("the encoder", e))?;
        let pop =
            |v: &mut TVec<TValue>| v.pop().ok_or_else(|| err("the encoder", "too few outputs"));
        let lsnr = *pop(&mut enc_out)?
            .try_as_plain_ram()
            .and_then(|v| v.to_scalar::<f32>())
            .map_err(|e| err("lsnr", e))?;
        let c0 = pop(&mut enc_out)?;
        let emb = pop(&mut enc_out)?;
        let (apply_gains, apply_zeros, apply_df) = Self::apply_stages(lsnr);

        let gains: Option<Vec<f32>> = if apply_gains {
            let e3 = pop(&mut enc_out)?;
            let e2 = pop(&mut enc_out)?;
            let e1 = pop(&mut enc_out)?;
            let e0 = pop(&mut enc_out)?;
            let out = self
                .erb_dec
                .run(tvec!(emb.clone(), e3, e2, e1, e0))
                .map_err(|e| err("the ERB decoder", e))?;
            let m = out
                .first()
                .ok_or_else(|| err("the ERB decoder", "no output"))?;
            let m = m.try_as_plain_ram().map_err(|e| err("gains", e))?;
            let m = m.as_slice::<f32>().map_err(|e| err("gains", e))?;
            if m.len() != self.nb_erb {
                return Err(err(
                    "the ERB decoder",
                    format!("{} gains, expected {}", m.len(), self.nb_erb),
                ));
            }
            Some(m.to_vec())
        } else if apply_zeros {
            Some(vec![0.0; self.nb_erb])
        } else {
            None
        };
        let coefs: Option<Vec<f32>> = if apply_df {
            let out = self
                .df_dec
                .run(tvec!(emb, c0))
                .map_err(|e| err("the DF decoder", e))?;
            let c = out
                .first()
                .ok_or_else(|| err("the DF decoder", "no output"))?;
            let c = c.try_as_plain_ram().map_err(|e| err("coefficients", e))?;
            let c = c.as_slice::<f32>().map_err(|e| err("coefficients", e))?;
            if c.len() != self.nb_df * self.df_order * 2 {
                return Err(err(
                    "the DF decoder",
                    format!(
                        "{} values, expected {}",
                        c.len(),
                        self.nb_df * self.df_order * 2
                    ),
                ));
            }
            Some(c.to_vec())
        } else {
            None
        };

        // Stage 1: gains on the spectrum that has `lookahead` frames of future behind it.
        let y_idx = self.df_order - 1;
        match gains {
            Some(g) => {
                self.dsp.apply_mask(&mut self.rolling_y[y_idx], &g);
                self.skip_counter = 0;
            }
            None => self.skip_counter += 1,
        }
        // Stage 2: deep filtering of the lowest `nb_df` bins from the noisy history.
        let mut spec_enh = self.rolling_y[y_idx].clone();
        if let Some(c) = coefs {
            self.deep_filter(&c, &mut spec_enh);
        }
        // Limit the attenuation by mixing back some of the noisy signal.
        if let Some(lim) = self.atten_lim {
            let noisy = &self.rolling_x[self.lookahead.max(self.df_order) - self.lookahead - 1];
            for (e, n) in spec_enh.iter_mut().zip(noisy) {
                *e = *e * (1.0 - lim) + *n * lim;
            }
        }
        self.dsp.synthesis(&mut spec_enh, frame);
        Ok(lsnr)
    }

    /// The deep-filtering FIR: `out[f] = sum over the last df_order noisy frames of x_t[f] * c[f][t]`
    /// for the lowest `nb_df` bins.
    fn deep_filter(&self, coefs: &[f32], out: &mut [Complex32]) {
        for o in out.iter_mut().take(self.nb_df) {
            *o = Complex32::default();
        }
        for (t, x) in self.rolling_x.iter().take(self.df_order).enumerate() {
            for f in 0..self.nb_df {
                let i = (f * self.df_order + t) * 2;
                out[f] += x[f] * Complex32::new(coefs[i], coefs[i + 1]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_31_the_ini_reader_reads_sections_and_comments() {
        let ini = Ini::parse(
            "# c\n[train]\nmodel = deepfilternet3\n\n[df]\nsr=48000\n; x\nnorm_tau = 1\n",
        );
        assert_eq!(ini.get("train", "model"), Some("deepfilternet3"));
        assert_eq!(ini.num::<usize>("df", "sr").unwrap(), 48_000);
        assert_eq!(ini.num::<f32>("df", "norm_tau").unwrap(), 1.0);
        assert!(ini.num::<usize>("df", "nope").is_err());
    }

    #[test]
    fn mumble_31_a_corrupt_archive_is_a_reason_not_a_crash() {
        assert!(DeepFilter::from_bytes(b"not a tar.gz", 100.0).is_err());
        assert!(DeepFilter::from_bytes(&[], 100.0).is_err());
    }

    #[test]
    fn mumble_31_stages_follow_the_local_snr() {
        assert_eq!(
            DeepFilter::apply_stages(-20.0),
            (false, true, false),
            "noise only: a zero mask"
        );
        assert_eq!(
            DeepFilter::apply_stages(5.0),
            (true, false, true),
            "noisy speech: both stages"
        );
        assert_eq!(
            DeepFilter::apply_stages(25.0),
            (true, false, false),
            "little noise: gains only"
        );
        assert_eq!(
            DeepFilter::apply_stages(40.0),
            (false, false, false),
            "clean: untouched"
        );
    }
}
