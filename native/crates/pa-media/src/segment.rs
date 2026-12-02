//! The person segmenter for camera background filters (D22, A1, gate S7; CONFERENCE-90..96).
//!
//! The bundled `selfie_segmenter.tflite` (MediaPipe) has 246 operators. Exactly one is not a
//! TFLite builtin: operator 244, the MediaPipe custom op `Convolution2DTransposeBias`
//! (input `1x128x128x16`, weights `1x2x2x16` stored as f16 behind a DEQUANTIZE, bias `[1]`,
//! stride 2, output `1x256x256x1`), followed only by `LOGISTIC` into the model output. tract-tflite
//! has no custom-operator hook and no transposed convolution, so:
//!
//! 1. [`SelfieSegmenter::load`] parses the model with the flatbuffer schema tract-tflite ships,
//!    finds that operator by name, and on a COPY of the buffer shortens the subgraph's operator
//!    vector to the operators before it and points the subgraph output at the operator's input
//!    tensor (two integer writes). The copy goes through tract-tflite's own flatbuffer verifier,
//!    and what is left is builtin operators only, all in its registry.
//! 2. The weights and bias are read from the model's own buffers.
//! 3. [`SelfieSegmenter::mask`] runs tract on the cut graph and computes the last two operators in
//!    Rust: a 2x2 stride-2 transposed convolution of 16 channels to 1 plus bias (no overlap, so
//!    each input pixel writes one 2x2 block), then the sigmoid.
//!
//! Nothing here touches the network or a converted model; the weights are the TS client's.

use std::io::Cursor;

use tract_tflite::internal::tract_core::{args_2, as_op, op_as_typed_op, op_out_of_plan};
use tract_tflite::internal::*;
use tract_tflite::tflite::{self, BuiltinOperator, TensorType};

use crate::{MediaError, RgbaImage};

/// Side of the model input and of the mask.
pub const SIDE: usize = 256;
/// Side of the cut graph's output (the tail doubles it).
const HALF: usize = SIDE / 2;
/// Channels of the cut graph's output.
const CHANNELS: usize = 16;
const CUSTOM_NAME: &str = "Convolution2DTransposeBias";

/// A 256x256 person mask, values 0..1, row-major, 1 = person.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask256(pub Vec<f32>);

/// The operator the loader cut off, as found in the file.
#[derive(Debug, Clone, PartialEq)]
struct Tail {
    /// `[ki][kj][c]`, from the `[1, 2, 2, 16]` weights.
    weights: [f32; 2 * 2 * CHANNELS],
    bias: f32,
}

type Plan = tract_tflite::internal::tract_core::model::TypedSimplePlan;

/// `selfie_segmenter.tflite` on tract-tflite after the in-memory surgery.
pub struct SelfieSegmenter {
    plan: std::sync::Arc<Plan>,
    /// One state for the life of the segmenter: the plan's buffers are reused frame to frame.
    state: tract_tflite::internal::tract_core::model::TypedSimpleState,
    tail: Tail,
}

fn err(msg: impl Into<String>) -> MediaError {
    MediaError::Decode(format!("segmenter: {}", msg.into()))
}

/// IEEE half to single.
fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = match (exp, frac) {
        (0, 0) => sign << 31,
        (0, f) => {
            // subnormal: f * 2^-24, exact in single precision
            let v = (f as f32 * (1.0 / 16_777_216.0)).to_bits();
            (sign << 31) | v
        }
        (0x1f, 0) => (sign << 31) | 0x7f80_0000,
        (0x1f, f) => (sign << 31) | 0x7f80_0000 | (f << 13),
        (e, f) => (sign << 31) | ((e + 112) << 23) | (f << 13),
    };
    f32::from_bits(bits)
}

/// Reads a constant tensor of `n` values as f32 from its buffer, directly or through the
/// DEQUANTIZE that produces it.
fn const_values(
    model: &tflite::Model<'_>,
    sg: &tflite::SubGraph<'_>,
    tensor: usize,
    n: usize,
) -> Result<Vec<f32>, MediaError> {
    let tensors = sg.tensors().ok_or_else(|| err("no tensors"))?;
    let ops = sg.operators().ok_or_else(|| err("no operators"))?;
    let codes = model
        .operator_codes()
        .ok_or_else(|| err("no operator codes"))?;
    let mut t = tensor;
    // Follow at most one DEQUANTIZE back to the stored constant.
    for _ in 0..2 {
        let tens = tensors.get(t);
        let buf_idx = tens.buffer() as usize;
        let data = model
            .buffers()
            .and_then(|b| (buf_idx < b.len()).then(|| b.get(buf_idx)))
            .and_then(|b| b.data());
        if let Some(d) = data.filter(|d| !d.is_empty()) {
            let d = d.bytes();
            return match tens.type_() {
                TensorType::FLOAT16 if d.len() == n * 2 => Ok(d
                    .chunks_exact(2)
                    .map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]])))
                    .collect()),
                TensorType::FLOAT32 if d.len() == n * 4 => Ok(d
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect()),
                other => Err(err(format!(
                    "constant tensor {t} is {other:?} with {} bytes, expected {n} values",
                    d.len()
                ))),
            };
        }
        let producer = ops.iter().find(|op| {
            op.outputs()
                .is_some_and(|o| o.iter().any(|x| x as usize == t))
        });
        let producer =
            producer.ok_or_else(|| err(format!("tensor {t} has no data and no producer")))?;
        let code = codes.get(producer.opcode_index() as usize);
        if code.builtin_code() != BuiltinOperator::DEQUANTIZE {
            return Err(err(format!(
                "tensor {t} is produced by {:?}, not a constant",
                code.builtin_code()
            )));
        }
        t = producer
            .inputs()
            .and_then(|i| (i.len() == 1).then(|| i.get(0)))
            .ok_or_else(|| err("bad DEQUANTIZE"))? as usize;
    }
    Err(err("constant chain too deep"))
}

/// `x * s` where `x` is `[1, H, W, C]` and `s` is `[1, 1, 1, C]` (the squeeze-and-excite scaling and
/// the MobileNet gates in this model), both f32. tract evaluates that broadcast with its generic
/// strided loop at ~5 ns per element, 2.4 ms of a 10.7 ms frame here; the channel-last layout makes
/// it a plain repeating row multiply, which this does in a fraction of the time. The result is
/// bit-identical (one f32 multiply per element).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ChannelScale;

impl Op for ChannelScale {
    fn name(&self) -> StaticName {
        "ChannelScale".into()
    }
    op_as_typed_op!();
}

impl EvalOp for ChannelScale {
    op_out_of_plan!();

    fn eval(&self, _ctx: &EvalContext, inputs: TVec<TValue>) -> TractResult<TVec<TValue>> {
        let (x, s) = args_2!(inputs);
        let xs = x.try_as_plain_ram()?.as_slice::<f32>()?;
        let ss = s.try_as_plain_ram()?.as_slice::<f32>()?;
        let c = ss.len();
        ensure!(
            c > 0 && xs.len() % c == 0,
            "ChannelScale: {} values do not split into rows of {c}",
            xs.len()
        );
        let mut out = Tensor::zero::<f32>(x.shape())?;
        {
            let mut plain = out.try_as_plain_ram_mut()?;
            let o = plain.as_slice_mut::<f32>()?;
            for (orow, xrow) in o.chunks_exact_mut(c).zip(xs.chunks_exact(c)) {
                for k in 0..c {
                    orow[k] = xrow[k] * ss[k];
                }
            }
        }
        Ok(tvec!(out.into_tvalue()))
    }
}

impl TypedOp for ChannelScale {
    as_op!();

    fn output_facts(&self, inputs: &[&TypedFact]) -> TractResult<TVec<TypedFact>> {
        Ok(tvec!(inputs[0].without_value()))
    }
}

/// Replaces every `Mul` of `[1,H,W,C] x [1,1,1,C]` f32 in the optimised graph by [`ChannelScale`].
fn swap_channel_scales(model: &mut TypedModel) {
    use tract_tflite::internal::tract_core::ops::binary::TypedBinOp;
    let ids: Vec<usize> = (0..model.nodes().len())
        .filter(|&id| {
            let n = &model.nodes()[id];
            let Some(b) = n.op_as::<TypedBinOp>() else { return false };
            if b.0.name() != "Mul" || n.inputs.len() != 2 {
                return false;
            }
            let (Ok(a), Ok(s)) = (model.outlet_fact(n.inputs[0]), model.outlet_fact(n.inputs[1])) else { return false };
            let (da, ds) = (a.shape.as_concrete(), s.shape.as_concrete());
            a.datum_type == f32::datum_type()
                && s.datum_type == f32::datum_type()
                && matches!((da, ds), (Some(da), Some(ds)) if da.len() == 4 && ds.len() == 4 && ds[0] == 1 && ds[1] == 1 && ds[2] == 1 && da[3] == ds[3] && da[0] == 1)
        })
        .collect();
    for id in ids {
        model.node_mut(id).op = Box::new(ChannelScale);
    }
}

/// Byte offset of `inner` inside `outer` (both views of the same allocation).
fn offset_in(outer: &[u8], inner: &[u8]) -> Option<usize> {
    let (o, i) = (outer.as_ptr() as usize, inner.as_ptr() as usize);
    (i >= o && i + inner.len() <= o + outer.len()).then(|| i - o)
}

impl SelfieSegmenter {
    /// Loads and patches the bundled model.
    pub fn load(model: &[u8]) -> Result<Self, MediaError> {
        let m =
            tflite::root_as_model(model).map_err(|e| err(format!("not a TFLite model: {e}")))?;
        let subgraphs = m.subgraphs().ok_or_else(|| err("no subgraphs"))?;
        if subgraphs.len() != 1 {
            return Err(err("expected one subgraph"));
        }
        let sg = subgraphs.get(0);
        let ops = sg.operators().ok_or_else(|| err("no operators"))?;
        let codes = m.operator_codes().ok_or_else(|| err("no operator codes"))?;

        // The one custom operator, by name.
        let mut custom = None;
        for (i, op) in ops.iter().enumerate() {
            let c = codes.get(op.opcode_index() as usize);
            if c.builtin_code() == BuiltinOperator::CUSTOM {
                if c.custom_code() != Some(CUSTOM_NAME) || custom.is_some() {
                    return Err(err(format!(
                        "unexpected custom operator {:?}",
                        c.custom_code()
                    )));
                }
                custom = Some((i, op));
            }
        }
        let (custom_idx, custom_op) =
            custom.ok_or_else(|| err("the custom operator is not in the model"))?;
        let ins = custom_op
            .inputs()
            .ok_or_else(|| err("custom operator has no inputs"))?;
        let outs = custom_op
            .outputs()
            .ok_or_else(|| err("custom operator has no outputs"))?;
        if ins.len() != 3 || outs.len() != 1 {
            return Err(err("custom operator is not (x, weights, bias) -> y"));
        }
        // What follows must be only the sigmoid into the model output.
        let tail_ok = custom_idx + 2 == ops.len() && {
            let next = ops.get(custom_idx + 1);
            codes.get(next.opcode_index() as usize).builtin_code() == BuiltinOperator::LOGISTIC
                && next
                    .inputs()
                    .is_some_and(|i| i.len() == 1 && i.get(0) == outs.get(0))
                && sg.outputs().is_some_and(|o| {
                    o.len() == 1 && next.outputs().is_some_and(|n| n.get(0) == o.get(0))
                })
        };
        if !tail_ok {
            return Err(err(
                "the custom operator is not followed only by the sigmoid into the output",
            ));
        }
        let tensors = sg.tensors().ok_or_else(|| err("no tensors"))?;
        let shape = |t: i32| -> Vec<i32> {
            tensors
                .get(t as usize)
                .shape()
                .map(|s| s.iter().collect())
                .unwrap_or_default()
        };
        if shape(ins.get(0)) != [1, HALF as i32, HALF as i32, CHANNELS as i32]
            || shape(ins.get(1)) != [1, 2, 2, CHANNELS as i32]
            || shape(ins.get(2)) != [1]
            || shape(outs.get(0)) != [1, SIDE as i32, SIDE as i32, 1]
        {
            return Err(err(
                "the custom operator has other shapes than the 2x2 stride-2 transposed convolution this loader computes",
            ));
        }

        let w = const_values(&m, &sg, ins.get(1) as usize, 2 * 2 * CHANNELS)?;
        let b = const_values(&m, &sg, ins.get(2) as usize, 1)?;
        let mut weights = [0f32; 2 * 2 * CHANNELS];
        weights.copy_from_slice(&w);
        let tail = Tail {
            weights,
            bias: b[0],
        };

        // The surgery, on a copy: operator count and the graph output.
        let len_pos = offset_in(model, ops.bytes())
            .ok_or_else(|| err("operator vector outside the buffer"))?
            - 4;
        let out_pos = offset_in(
            model,
            sg.outputs().ok_or_else(|| err("no outputs"))?.bytes(),
        )
        .ok_or_else(|| err("output vector outside the buffer"))?;
        let mut patched = model.to_vec();
        patched[len_pos..len_pos + 4].copy_from_slice(&(custom_idx as u32).to_le_bytes());
        patched[out_pos..out_pos + 4].copy_from_slice(&ins.get(0).to_le_bytes());

        let cut = tract_tflite::tflite()
            .model_for_read(&mut Cursor::new(patched))
            .map_err(|e| err(format!("tract could not load the cut model: {e:#}")))?;
        let mut optimised = cut
            .into_optimized()
            .map_err(|e| err(format!("tract could not optimise the cut model: {e:#}")))?;
        swap_channel_scales(&mut optimised);
        let plan = optimised
            .into_runnable()
            .map_err(|e| err(format!("tract could not plan the cut model: {e:#}")))?;
        let state = plan
            .spawn()
            .map_err(|e| err(format!("tract could not create a state: {e:#}")))?;
        Ok(Self { plan, state, tail })
    }

    /// Runs one frame. Any size is accepted; it is stretched to 256x256 (bilinear, as MediaPipe's
    /// image-to-tensor step does for this model) and scaled to 0..1. Alpha is ignored.
    pub fn mask(&mut self, frame: &RgbaImage) -> Result<Mask256, MediaError> {
        let features = self.cut_features(frame)?;
        Ok(Mask256(self.tail.apply(&features)))
    }

    /// The cut graph's output for one frame, `[128][128][16]` row-major: what the Rust tail turns
    /// into the mask. Exposed for the gate's tail test.
    #[doc(hidden)]
    pub fn cut_features(&mut self, frame: &RgbaImage) -> Result<Vec<f32>, MediaError> {
        let input = preprocess(frame)?;
        let out = self
            .state
            .run(tvec!(input.into()))
            .map_err(|e| err(format!("inference: {e:#}")))?;
        let y = out[0]
            .to_plain_array_view::<f32>()
            .map_err(|e| err(format!("output: {e:#}")))?;
        let y = y
            .as_slice()
            .ok_or_else(|| err("output is not contiguous"))?;
        if y.len() != HALF * HALF * CHANNELS {
            return Err(err(format!("cut model produced {} values", y.len())));
        }
        Ok(y.to_vec())
    }

    /// The tail's weights `[ki][kj][c]` and bias, as read from the model.
    #[doc(hidden)]
    pub fn tail_weights(&self) -> (&[f32], f32) {
        (&self.tail.weights, self.tail.bias)
    }

    /// The hand-written tail (transposed convolution, bias, sigmoid) on a `[128][128][16]` tensor.
    #[doc(hidden)]
    pub fn tail(&self, features: &[f32]) -> Vec<f32> {
        self.tail.apply(features)
    }
}

impl SelfieSegmenter {
    /// Per-node wall time of one run of the cut graph, for profiling (`examples/segment_profile`).
    #[doc(hidden)]
    pub fn profile_nodes(
        &mut self,
        frame: &RgbaImage,
    ) -> Result<Vec<(String, String, std::time::Duration)>, MediaError> {
        let input = preprocess(frame)?;
        let plan = self.plan.clone();
        let graph = plan.model();
        let mut state = self.plan.spawn().map_err(|e| err(format!("{e:#}")))?;
        let mut rows = Vec::new();
        state
            .run_plan_with_eval(tvec!(input.into()), |ctx, st, node, inputs| {
                let t = std::time::Instant::now();
                let r = tract_tflite::internal::tract_core::plan::eval(ctx, st, node, inputs);
                let desc = format!(
                    "{} in {:?}",
                    node.name,
                    node.inputs
                        .iter()
                        .map(|i| graph
                            .outlet_fact(*i)
                            .map(|f| format!("{:?}", f.shape))
                            .unwrap_or_default())
                        .collect::<Vec<_>>()
                );
                rows.push((desc, node.op().name().to_string(), t.elapsed()));
                r
            })
            .map_err(|e| err(format!("{e:#}")))?;
        Ok(rows)
    }
}

impl Tail {
    /// The transposed convolution and the sigmoid. `x` is `[128][128][16]`; the result is
    /// `[256][256]`. A 2x2 kernel at stride 2 never overlaps, so each input pixel owns one block.
    fn apply(&self, x: &[f32]) -> Vec<f32> {
        let mut out = vec![0f32; SIDE * SIDE];
        for i in 0..HALF {
            for j in 0..HALF {
                let px = &x[(i * HALF + j) * CHANNELS..(i * HALF + j + 1) * CHANNELS];
                for ki in 0..2 {
                    for kj in 0..2 {
                        let w =
                            &self.weights[(ki * 2 + kj) * CHANNELS..(ki * 2 + kj + 1) * CHANNELS];
                        out[(2 * i + ki) * SIDE + 2 * j + kj] = self.bias + dot16(px, w);
                    }
                }
            }
        }
        // A loop of its own so it vectorises: 65 536 exponentials are most of the tail's cost.
        for v in &mut out {
            *v = sigmoid(*v);
        }
        out
    }
}

/// Dot product of two 16-lane slices with four independent partial sums (vectorisable, unlike a
/// sequential f32 reduction).
fn dot16(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 4];
    for (ca, cb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        for k in 0..4 {
            acc[k] += ca[k] * cb[k];
        }
    }
    (acc[0] + acc[1]) + (acc[2] + acc[3])
}

/// `1 / (1 + e^-v)` with `e^x` from a degree-8 polynomial of `2^f` (relative error about 1e-7,
/// far under the gate's 1e-5), branch-free so the loop above vectorises. The input is clamped to
/// +-30, where the sigmoid is 1 or 0 to f32 precision anyway.
fn sigmoid(v: f32) -> f32 {
    let x = (-v).clamp(-30.0, 30.0);
    let t = x * std::f32::consts::LOG2_E;
    let k = t.floor();
    let f = t - k;
    // Taylor series of 2^f = e^(f ln 2) to degree 8, Horner form.
    const L: f32 = std::f32::consts::LN_2;
    let p = 1.0
        + f * L
            * (1.0
                + f * L
                    * (0.5
                        + f * L
                            * (1.0 / 6.0
                                + f * L
                                    * (1.0 / 24.0
                                        + f * L
                                            * (1.0 / 120.0
                                                + f * L
                                                    * (1.0 / 720.0
                                                        + f * L
                                                            * (1.0 / 5040.0
                                                                + f * L * (1.0 / 40320.0))))))));
    let e = p * f32::from_bits(((k as i32 + 127) as u32) << 23);
    1.0 / (1.0 + e)
}

/// RGBA frame to `[1, 256, 256, 3]` f32 in 0..1.
fn preprocess(frame: &RgbaImage) -> Result<Tensor, MediaError> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h == 0 || frame.pixels.len() != w * h * 4 {
        return Err(err(format!(
            "bad frame {w}x{h} with {} bytes",
            frame.pixels.len()
        )));
    }
    let mut data = vec![0f32; SIDE * SIDE * 3];
    let px = |x: usize, y: usize, c: usize| frame.pixels[(y * w + x) * 4 + c] as f32 / 255.0;
    if w == SIDE && h == SIDE {
        for (i, d) in data.chunks_exact_mut(3).enumerate() {
            let (x, y) = (i % SIDE, i / SIDE);
            d.copy_from_slice(&[px(x, y, 0), px(x, y, 1), px(x, y, 2)]);
        }
    } else {
        // Pixel-centre bilinear stretch.
        let (sx, sy) = (w as f32 / SIDE as f32, h as f32 / SIDE as f32);
        for (i, d) in data.chunks_exact_mut(3).enumerate() {
            let (ox, oy) = (i % SIDE, i / SIDE);
            let fx = ((ox as f32 + 0.5) * sx - 0.5).clamp(0.0, (w - 1) as f32);
            let fy = ((oy as f32 + 0.5) * sy - 0.5).clamp(0.0, (h - 1) as f32);
            let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
            for (c, out) in d.iter_mut().enumerate() {
                let top = px(x0, y0, c) * (1.0 - ax) + px(x1, y0, c) * ax;
                let bot = px(x0, y1, c) * (1.0 - ax) + px(x1, y1, c) * ax;
                *out = top * (1.0 - ay) + bot * ay;
            }
        }
    }
    Tensor::from_shape(&[1, SIDE, SIDE, 3], &data).map_err(|e| err(format!("input tensor: {e:#}")))
}

#[cfg(test)]
mod tests {
    use super::{f16_to_f32, sigmoid};

    #[test]
    fn the_fast_sigmoid_is_the_sigmoid() {
        let mut worst = 0f64;
        let mut v = -40.0f32;
        while v < 40.0 {
            let exact = 1.0 / (1.0 + (-(v as f64)).exp());
            worst = worst.max((sigmoid(v) as f64 - exact).abs());
            v += 0.0137;
        }
        assert!(worst < 2e-7, "worst error {worst:e}");
        assert_eq!(sigmoid(0.0), 0.5);
        assert!(sigmoid(f32::MAX) == 1.0 && sigmoid(f32::MIN) < 1e-12);
        assert!(sigmoid(f32::NAN).is_nan() || (0.0..=1.0).contains(&sigmoid(f32::NAN)));
    }

    #[test]
    fn half_floats() {
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x3555), 0.333_251_95);
        assert_eq!(f16_to_f32(0x7bff), 65504.0);
        assert_eq!(f16_to_f32(0x0001), 5.960_464_5e-8);
        assert_eq!(f16_to_f32(0x0400), 6.103_515_6e-5);
        assert!(f16_to_f32(0x7c00).is_infinite());
        assert!(f16_to_f32(0x7e00).is_nan());
        assert_eq!(f16_to_f32(0x8000).to_bits(), (-0.0f32).to_bits());
    }
}
