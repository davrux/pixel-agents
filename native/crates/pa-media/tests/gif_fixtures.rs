//! Acceptance item 1: GIF fixtures decode byte-identical to `gifDecode.ts` run under Node.
//! The fixtures are `fixtures/gif.json` (see `tools/gen-gif-fixtures.mts`): valid files from a
//! fixture encoder (interlace, disposal 0-3, transparency, local palettes, 12-bit LZW, 4096 px
//! edges, 5000 frames), structural failures (truncated inside a block, missing trailer, bad block,
//! bad LZW size, ...) and 900 seeded mutations of valid files.
#![allow(clippy::print_stderr)] // the evidence of a run is printed, `--nocapture` shows it

use base64::Engine;
use pa_media::gif::{decode_gif, parse_gif, render_gif};
use sha2::{Digest, Sha256};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn load() -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/gif.json"
    ))
    .expect("tests/fixtures/gif.json (run tools/fixtures.sh gif)");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["cases"].as_array().unwrap().clone()
}

/// Streams the frames through `render_gif` so a 4096x4096 case never holds more than one canvas.
fn rust_result(bytes: &[u8]) -> Result<(u32, u32, Vec<(u32, String)>), String> {
    let gif = parse_gif(bytes).map_err(|e| e.to_string())?;
    let mut frames = Vec::new();
    render_gif(
        &gif,
        bytes,
        |_| true,
        |i, rgba| frames.push((gif.frames[i].delay, hex(&Sha256::digest(rgba)))),
    );
    Ok((gif.width, gif.height, frames))
}

#[test]
fn every_fixture_matches_the_typescript_decoder() {
    let cases = load();
    assert!(cases.len() > 900, "fixture corpus is missing");
    let (mut ok, mut err) = (0, 0);
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(case["b64"].as_str().unwrap())
            .unwrap();
        let expect = &case["expect"];
        let got = rust_result(&bytes);
        if let Some(msg) = expect.get("error") {
            let msg = msg.as_str().unwrap();
            match got {
                Err(e) => assert_eq!(e, msg, "{name}: error text"),
                Ok(_) => panic!("{name}: expected error {msg:?}, decoded"),
            }
            err += 1;
            continue;
        }
        let (w, h, frames) = got.unwrap_or_else(|e| panic!("{name}: unexpected error {e}"));
        assert_eq!(w as u64, expect["width"].as_u64().unwrap(), "{name}: width");
        assert_eq!(
            h as u64,
            expect["height"].as_u64().unwrap(),
            "{name}: height"
        );
        if let Some(list) = expect.get("frames") {
            let list = list.as_array().unwrap();
            assert_eq!(frames.len(), list.len(), "{name}: frame count");
            for (i, (f, e)) in frames.iter().zip(list).enumerate() {
                assert_eq!(
                    f.0 as u64,
                    e[0].as_u64().unwrap(),
                    "{name}: frame {i} delay"
                );
                assert_eq!(f.1, e[1].as_str().unwrap(), "{name}: frame {i} pixels");
            }
        } else {
            assert_eq!(
                frames.len() as u64,
                expect["count"].as_u64().unwrap(),
                "{name}: count"
            );
            let mut d = Sha256::new();
            for (delay, h) in &frames {
                d.update(format!("{delay}:{h};"));
            }
            assert_eq!(
                hex(&d.finalize()),
                expect["framesDigest"].as_str().unwrap(),
                "{name}: digest"
            );
        }
        ok += 1;
    }
    eprintln!("gif fixtures: {ok} decoded, {err} errors, all identical to the original");
    assert!(ok > 300 && err > 600);
}

#[test]
fn decode_gif_keeps_all_frames_in_order() {
    let cases = load();
    let case = cases
        .iter()
        .find(|c| c["name"] == "animation_20_frames")
        .unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(case["b64"].as_str().unwrap())
        .unwrap();
    let frames = decode_gif(&bytes).unwrap();
    assert_eq!(frames.len(), 20);
    let list = case["expect"]["frames"].as_array().unwrap();
    for (f, e) in frames.iter().zip(list) {
        assert_eq!(f.delay_ms as u64, e[0].as_u64().unwrap());
        assert_eq!(
            hex(&Sha256::digest(&f.image.pixels)),
            e[1].as_str().unwrap()
        );
        assert_eq!((f.image.width, f.image.height), (24, 18));
    }
}

#[test]
fn truncated_stream_fails_whole_file_like_the_original() {
    // The old scaffold doc said a truncated stream keeps the frames completed so far. The
    // original does not: only a missing TRAILER at a block boundary is tolerated.
    let cases = load();
    let cut = cases
        .iter()
        .find(|c| c["name"] == "truncated_inside_image_data_block")
        .unwrap();
    assert!(cut["expect"].get("error").is_some());
    let ok = cases
        .iter()
        .find(|c| c["name"] == "missing_trailer")
        .unwrap();
    assert!(ok["expect"].get("frames").is_some());
}

/// A seeded random-mutation pass: whatever the bytes, the decoder returns and never panics. (The
/// 10-minute cargo-fuzz run of the acceptance is `fuzz/run.sh`, which needs nightly and runs in
/// `native/ci/pa-media-fuzz.yml`; `PA_MEDIA_MUTATIONS` scales this test up on stable.)
#[test]
fn random_mutations_never_panic() {
    let cases = load();
    let bases: Vec<Vec<u8>> = cases
        .iter()
        .filter(|c| c["expect"].get("frames").is_some() && c["b64"].as_str().unwrap().len() < 3000)
        .map(|c| {
            base64::engine::general_purpose::STANDARD
                .decode(c["b64"].as_str().unwrap())
                .unwrap()
        })
        .collect();
    assert!(bases.len() > 20);
    let mut s: u64 = 0x9e3779b97f4a7c15;
    let mut rnd = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    // `PA_MEDIA_MUTATIONS=1000000` is the stable-toolchain stand-in for a long fuzz run.
    let rounds: usize = std::env::var("PA_MEDIA_MUTATIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4000);
    for _ in 0..rounds {
        let mut b = bases[(rnd() % bases.len() as u64) as usize].clone();
        for _ in 0..(1 + rnd() % 4) {
            if b.is_empty() {
                break;
            }
            let p = (rnd() % b.len() as u64) as usize;
            match rnd() % 4 {
                0 => b[p] = rnd() as u8,
                1 => b[p] ^= 1 << (rnd() % 8),
                2 => b.truncate(p + 1),
                _ => {
                    b.remove(p);
                }
            }
        }
        // A huge image DESCRIPTOR costs nothing (only the screen is decoded, and `parse_gif` refuses
        // a file whose descriptors would need more than the work budget), so none are skipped. A
        // huge SCREEN is legal and slow in a debug build; the 4096 px fixtures cover those.
        if parse_gif(&b).is_ok_and(|g| g.width as u64 * g.height as u64 > 1_000_000) {
            continue;
        }
        let _ = rust_result(&b);
    }
}
