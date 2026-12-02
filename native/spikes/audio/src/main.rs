use cpal::traits::{DeviceTrait, HostTrait};
use opusic_sys as op;

fn opus_roundtrip() {
    unsafe {
        let mut err = 0;
        let enc = op::opus_encoder_create(48000, 1, op::OPUS_APPLICATION_VOIP, &mut err);
        assert_eq!(err, 0);
        let dec = op::opus_decoder_create(48000, 1, &mut err);
        assert_eq!(err, 0);
        let pcm = vec![0i16; 960];
        let mut out = vec![0u8; 400];
        let n = op::opus_encode(enc, pcm.as_ptr(), 960, out.as_mut_ptr(), 400);
        assert!(n > 0);
        let mut back = vec![0i16; 960];
        let m = op::opus_decode(dec, out.as_ptr(), n, back.as_mut_ptr(), 960, 0);
        assert_eq!(m, 960);
        println!("opus version {}", std::ffi::CStr::from_ptr(op::opus_get_version_string()).to_string_lossy());
        op::opus_encoder_destroy(enc);
        op::opus_decoder_destroy(dec);
    }
}

fn aec() {
    use sonora::{AudioProcessing, Config, StreamConfig};
    let mut cfg = Config::default();
    cfg.echo_canceller = Some(Default::default());
    cfg.noise_suppression = Some(Default::default());
    let mut apm = AudioProcessing::builder().config(cfg)
        .capture_config(StreamConfig::new(48000, 1)).render_config(StreamConfig::new(48000, 1)).build();
    let src = vec![0i16; 480];
    let mut dst = vec![0i16; 480];
    apm.process_render_i16(&src, &mut dst).unwrap();
    apm.process_capture_i16(&src, &mut dst).unwrap();
    println!("sonora ok");
}

fn main() {
    opus_roundtrip();
    aec();
    let _ = rtrb::RingBuffer::<f32>::new(4800);
    let host = cpal::default_host();
    println!("cpal host {:?}", host.id());
    if let Ok(devs) = host.input_devices() { for d in devs { println!("in: {:?}", d.description().map(|x| x.to_string())); } }
    models();
    let _o = tract_onnx::onnx();
    let _t = tract_tflite::tflite();
}
#[allow(dead_code)]
pub fn models() {
    use tract_onnx::prelude::*;
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../client/public");
    match tract_tflite::tflite().model_for_path(format!("{root}/mediapipe/selfie_segmenter.tflite")) {
        Ok(m) => match m.into_optimized() { Ok(o) => println!("tflite optimized ok, inputs {:?}", o.input_fact(0).map(|f| f.shape.clone())), Err(e) => println!("tflite optimize FAIL {e:#}") },
        Err(e) => println!("tflite load FAIL {e:#}"),
    }
    // The exported DeepFilterNet ONNX files: a directory named by PA_DFN_EXPORT (nothing is
    // checked when it is not set).
    let Some(export) = std::env::var_os("PA_DFN_EXPORT") else {
        println!("PA_DFN_EXPORT not set: the ONNX models are not checked");
        return;
    };
    for f in std::fs::read_dir(export).unwrap().flatten() {
        let p = f.path();
        if p.extension().map(|e| e == "onnx").unwrap_or(false) {
            match tract_onnx::onnx().model_for_path(&p) {
                Ok(m) => match m.into_optimized() { Ok(_) => println!("{:?} optimized ok", p.file_name().unwrap()), Err(e) => println!("{:?} optimize FAIL {e:#}", p.file_name().unwrap()) },
                Err(e) => println!("{:?} load FAIL {e:#}", p.file_name().unwrap()),
            }
        }
    }
}
