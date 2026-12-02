//! Acceptance item 4 and the colour-handling rules of `png.rs`, against headless Chromium 156
//! (`tools/oracle-png.mts`): every PNG was decoded by `createImageBitmap` and read back through a
//! 2D canvas, which is the path every sheet, ref image and TV picture takes in the web client.
#![allow(clippy::print_stderr)] // the evidence of a run is printed, `--nocapture` shows it

use base64::Engine;
use pa_media::png::{DecodeOpts, decode_png, quantise_premultiplied};

fn b64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

fn load() -> serde_json::Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/png_oracle.json"
    ))
    .expect("tests/fixtures/png_oracle.json (run tools/fixtures.sh png)");
    serde_json::from_str(&text).unwrap()
}

fn max_diff(a: &[u8], b: &[u8]) -> (u8, usize) {
    assert_eq!(a.len(), b.len());
    let mut m = 0u8;
    let mut n = 0;
    for (x, y) in a.iter().zip(b) {
        let d = x.abs_diff(*y);
        if d > 0 {
            n += 1;
        }
        m = m.max(d);
    }
    (m, n)
}

/// Allowed deviation from Chromium per case: the rules without a colour transform are exact,
/// the transforms are the same maths as skcms in f64 vs f32/table form.
fn tolerance(name: &str) -> u8 {
    if name.starts_with("icc_") && !name.contains("with_srgb") {
        2
    } else if name.starts_with("gama_")
        || (name.contains("chrm_") && !name.starts_with("chrm_only"))
    {
        1
    } else {
        0
    }
}

#[test]
fn every_case_matches_chromium_through_the_canvas_path() {
    let v = load();
    let mut report = Vec::new();
    let mut failed = Vec::new();
    for c in v["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let img = decode_png(
            &b64(c["png"].as_str().unwrap()),
            DecodeOpts {
                premultiply_quantise: true,
            },
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            (img.width as u64, img.height as u64),
            (c["w"].as_u64().unwrap(), c["h"].as_u64().unwrap()),
            "{name}: size"
        );
        let want = b64(c["canvas"].as_str().unwrap());
        let (m, n) = max_diff(&img.pixels, &want);
        report.push(format!("{name}: max {m}, {n} bytes differ"));
        if name.contains("semi_alpha") {
            // A one-level difference of the colour transform (moxcms vs skcms) is multiplied by
            // 255/alpha when the canvas un-premultiplies, so compare in premultiplied space,
            // which is what is blended: within two levels (the transforms differ by up to two in clipped wide-gamut colours).
            for (g, w) in img.pixels.chunks(4).zip(want.chunks(4)) {
                assert_eq!(g[3], w[3], "{name}: alpha");
                for i in 0..3 {
                    let (pg, pw) = (
                        g[i] as f32 * g[3] as f32 / 255.0,
                        w[i] as f32 * w[3] as f32 / 255.0,
                    );
                    assert!(
                        (pg - pw).abs() <= 2.0,
                        "{name}: premultiplied channel {i}: {pg} vs {pw}"
                    );
                }
            }
        } else if m > tolerance(name) {
            failed.push(format!(
                "{name}: max difference {m} over {} (differing bytes {n})",
                tolerance(name)
            ));
        }
    }
    eprintln!("{}", report.join("\n"));
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn premultiply_round_trip_is_exact_for_all_65536_pairs() {
    let v = load();
    let table = b64(v["premulTable"].as_str().unwrap());
    assert_eq!(table.len(), 65536);
    for a in 0..256usize {
        let mut row: Vec<u8> = (0..256usize)
            .flat_map(|c| [c as u8, c as u8, c as u8, a as u8])
            .collect();
        quantise_premultiplied(&mut row);
        for c in 0..256usize {
            // alpha 0 reads back as transparent black in the canvas, whatever the colour
            assert_eq!(row[c * 4], table[a * 256 + c], "gray {c} alpha {a}");
        }
    }
}

#[test]
fn semi_transparent_effect_sheets_match_the_oracle_under_the_chosen_setting() {
    // smoke.png and scuffle.png carry semi-transparent pixels. The chosen setting (render.md 8.4
    // item 1) is: decode straight, quantise only on request. With the flag the decode equals what
    // the web client's canvas-fed atlas holds; without it the difference is only ever the
    // premultiply round trip, i.e. quantise(decode) == oracle exactly.
    let v = load();
    for name in ["art_smoke", "art_scuffle"] {
        let c = v["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap();
        let bytes = b64(c["png"].as_str().unwrap());
        let want = b64(c["canvas"].as_str().unwrap());
        let on = decode_png(
            &bytes,
            DecodeOpts {
                premultiply_quantise: true,
            },
        )
        .unwrap();
        assert_eq!(on.pixels, want, "{name}: quantised decode vs oracle");
        let straight = decode_png(&bytes, DecodeOpts::default()).unwrap();
        let semi = straight
            .pixels
            .chunks(4)
            .filter(|p| p[3] > 0 && p[3] < 255)
            .count();
        // smoke.png has 481 semi-transparent pixels; scuffle.png has none (hard edges), so for it
        // the two settings must be identical.
        if name == "art_smoke" {
            assert!(
                semi > 0,
                "{name} must have semi-transparent pixels for this test to mean anything"
            );
        } else {
            assert_eq!(
                semi, 0,
                "{name} is expected to have no semi-transparent pixels"
            );
            assert_eq!(
                straight.pixels, want,
                "{name}: with no semi-transparent pixel both settings are the oracle"
            );
        }
        let (m, n) = max_diff(&straight.pixels, &want);
        eprintln!(
            "{name}: {semi} semi-transparent pixels; straight vs oracle: {n} differing bytes, max {m}"
        );
        // premultiplied alpha is what the GPU blends with: the visible difference of the two
        // settings, per channel, is at most one level of premultiplied colour (half from each rounding).
        for (s, o) in straight.pixels.chunks(4).zip(want.chunks(4)) {
            assert_eq!(s[3], o[3]);
            let pa = |p: &[u8], i: usize| p[i] as f32 * p[3] as f32 / 255.0;
            for i in 0..3 {
                assert!((pa(s, i) - pa(o, i)).abs() <= 1.0 + 1e-3);
            }
        }
    }
}

#[test]
fn rejects_what_is_not_a_png_and_never_panics_on_junk() {
    assert!(decode_png(b"", DecodeOpts::default()).is_err());
    assert!(decode_png(b"GIF89a....", DecodeOpts::default()).is_err());
    let v = load();
    let good = b64(v["cases"][0]["png"].as_str().unwrap());
    for cut in 0..good.len() {
        let _ = decode_png(&good[..cut], DecodeOpts::default());
    }
    let mut s: u32 = 7;
    for _ in 0..3000 {
        let mut b = good.clone();
        for _ in 0..3 {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let p = (s >> 8) as usize % b.len();
            b[p] ^= (s >> 3) as u8 | 1;
        }
        let _ = decode_png(&b, DecodeOpts::default());
    }
}

#[test]
fn oversized_header_is_refused_before_any_allocation() {
    // 73-byte-style bomb: a valid signature and IHDR claiming 30000x30000.
    let mut b = vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
    ];
    b.extend_from_slice(&30000u32.to_be_bytes());
    b.extend_from_slice(&30000u32.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0]);
    b.extend_from_slice(&[0, 0, 0, 0]); // wrong CRC is fine, it must fail either way
    assert!(decode_png(&b, DecodeOpts::default()).is_err());
}
