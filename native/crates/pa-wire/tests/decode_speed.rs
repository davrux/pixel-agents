//! How long decoding takes (`cargo test --release -p pa-wire --test decode_speed -- --ignored
//! --nocapture`). Not an assertion about the machine: it asserts only that a patch of the
//! recorded 8-agent world decodes far inside one 60 Hz frame, and prints the numbers.
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use common::*;
use pa_wire::SchemaDecoder;
use std::time::Instant;

#[test]
#[ignore = "timing; run with --release --ignored --nocapture"]
fn decode_speed_of_the_recorded_world() {
    let path = fixtures_dir().join("wire/join-uponu/frames.jsonl");
    let text = std::fs::read_to_string(path).unwrap();
    let mut hs = Vec::new();
    let mut full = Vec::new();
    let mut patches = Vec::new();
    for l in text.lines() {
        let f: serde_json::Value = serde_json::from_str(l).unwrap();
        if f["dir"] != "s2c" {
            continue;
        }
        let b = b64(f["b64"].as_str().unwrap());
        match b[0] & 0x1F {
            10 => {
                if let pa_wire::Frame::JoinRoom { handshake, .. } =
                    pa_wire::Frame::parse(&b).unwrap()
                {
                    hs = handshake.to_vec();
                }
            }
            14 => full = b[1..].to_vec(),
            15 => patches.push(b[1..].to_vec()),
            _ => {}
        }
    }
    let bytes: usize = patches.iter().map(Vec::len).sum();
    let mut best_patch = f64::MAX;
    let mut best_handshake = f64::MAX;
    let mut best_full = f64::MAX;
    for _ in 0..7 {
        let t = Instant::now();
        let mut d = SchemaDecoder::from_handshake(&hs).unwrap();
        best_handshake = best_handshake.min(t.elapsed().as_secs_f64() * 1e6);
        let t = Instant::now();
        d.apply_full(&full).unwrap();
        best_full = best_full.min(t.elapsed().as_secs_f64() * 1e6);
        let t = Instant::now();
        for p in &patches {
            d.apply_patch(p).unwrap();
        }
        best_patch = best_patch.min(t.elapsed().as_secs_f64() * 1e6 / patches.len() as f64);
    }
    eprintln!(
        "handshake {best_handshake:.0} us, full state {best_full:.0} us, patch {best_patch:.1} us on average ({} patches, {:.0} bytes each)",
        patches.len(),
        bytes as f64 / patches.len() as f64
    );
    assert!(best_patch < 2000.0, "a patch took {best_patch} us");
}
