//! Per-operator time of the cut model: `cargo run --release -p pa-media --features segment --example segment_profile -- model.tflite`
use pa_media::{RgbaImage, segment::SelfieSegmenter};
fn main() {
    let bytes = std::fs::read(std::env::args().nth(1).expect("model path")).unwrap();
    let mut s = SelfieSegmenter::load(&bytes).expect("load");
    let mut img = RgbaImage::new(256, 256);
    for y in 0..256u32 {
        for x in 0..256u32 {
            let i = (y * 256 + x) as usize * 4;
            img.pixels[i..i + 4].copy_from_slice(&[x as u8, y as u8, 128, 255]);
        }
    }
    for _ in 0..3 {
        s.profile_nodes(&img).unwrap();
    }
    let rows = s.profile_nodes(&img).unwrap();
    let total: f64 = rows.iter().map(|r| r.2.as_secs_f64() * 1000.0).sum();
    println!("{} nodes, {total:.2} ms", rows.len());
    let mut by_op: std::collections::BTreeMap<String, (usize, f64)> = Default::default();
    for (_, op, d) in &rows {
        let e = by_op.entry(op.clone()).or_default();
        e.0 += 1;
        e.1 += d.as_secs_f64() * 1000.0;
    }
    let mut v: Vec<_> = by_op.into_iter().collect();
    v.sort_by(|a, b| b.1.1.partial_cmp(&a.1.1).unwrap());
    for (op, (n, ms)) in v.iter().take(12) {
        println!("{op:30} x{n:3} {ms:7.3} ms");
    }
    let mut top: Vec<_> = rows.iter().collect();
    top.sort_by_key(|r| std::cmp::Reverse(r.2));
    for (name, op, d) in top.iter().take(10) {
        println!("  {name:40} {op:20} {:.3} ms", d.as_secs_f64() * 1000.0);
    }
}
