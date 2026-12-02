//! Acceptance item 2: the packer against the REAL `packTvPicture` run in headless Chromium
//! (`tools/oracle-tv.mts`). For every input: the frame size, the delays and the upload header are
//! equal; the error text of every refusal is equal; the decoded grid is byte-identical whenever
//! the browser did no resampling and no premultiplied rounding (frames drawn 1:1, alpha 0 or
//! 255), and within a measured tolerance otherwise (the server accepts any resampling filter).
#![allow(clippy::print_stderr)] // the evidence of a run is printed, `--nocapture` shows it

use base64::Engine;
use pa_media::gif;
use pa_media::png::{DecodeOpts, decode_png};
use pa_media::tv::{MAX_INPUT_BYTES, fit_frame, pack_picture, tv_grid};
use serde_json::Value;

fn b64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

fn fixture(name: &str) -> Value {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(
        &std::fs::read_to_string(&p).unwrap_or_else(|_| panic!("{p}: run tools/fixtures.sh")),
    )
    .unwrap()
}

fn input_bytes(case: &Value, gifs: &Value) -> Vec<u8> {
    let input = &case["input"];
    if let Some(n) = input.get("gif") {
        let g = gifs["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == *n)
            .unwrap();
        b64(g["b64"].as_str().unwrap())
    } else if let Some(z) = input.get("zeros") {
        vec![0u8; z.as_u64().unwrap() as usize]
    } else {
        b64(input["b64"].as_str().unwrap())
    }
}

/// Mean and max absolute difference in PREMULTIPLIED space (what is blended), over all channels.
fn premul_diff(a: &[u8], b: &[u8]) -> (f64, f64) {
    assert_eq!(a.len(), b.len());
    let (mut sum, mut max, mut n) = (0.0f64, 0.0f64, 0usize);
    for (p, q) in a.chunks(4).zip(b.chunks(4)) {
        let da = (p[3] as f64 - q[3] as f64).abs();
        sum += da;
        max = max.max(da);
        n += 1;
        for i in 0..3 {
            let d = (p[i] as f64 * p[3] as f64 / 255.0 - q[i] as f64 * q[3] as f64 / 255.0).abs();
            sum += d;
            max = max.max(d);
            n += 1;
        }
    }
    (sum / n as f64, max)
}

/// Whether the browser drew every frame 1:1: source size equals the fitted frame size.
fn unscaled(name: &str, bytes: &[u8]) -> bool {
    if gif::is_gif(bytes) {
        let g = gif::parse_gif(bytes).unwrap();
        return fit_frame(g.width, g.height) == (g.width, g.height);
    }
    name.contains("_exact")
        || name.contains("png/scuffle")
        || name.contains("dog_1")
        || name.contains("opaque_1x1")
}

#[test]
fn every_input_matches_the_browsers_packer() {
    let oracle = fixture("tv_pack.json");
    let gifs = fixture("gif.json");
    let mut rows = Vec::new();
    let (mut exact_n, mut tolerant_n, mut err_n) = (0, 0, 0);
    let mut failures = Vec::new();
    for case in oracle["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let bytes = input_bytes(case, &gifs);
        let mime = case["mime"].as_str().unwrap();
        let got = pack_picture(&bytes, mime);
        if let Some(e) = case.get("error") {
            err_n += 1;
            match got {
                Err(g) if g.to_string() == e.as_str().unwrap() => {}
                other => failures.push(format!(
                    "{name}: expected error {e}, got {:?}",
                    other.map(|p| p.delays).map_err(|e| e.to_string())
                )),
            }
            continue;
        }
        let packed = match got {
            Ok(p) => p,
            Err(e) => {
                failures.push(format!("{name}: unexpected error {e}"));
                continue;
            }
        };
        let (fw, fh) = (
            case["frameW"].as_u64().unwrap() as u32,
            case["frameH"].as_u64().unwrap() as u32,
        );
        let delays: Vec<u32> = case["delays"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d.as_u64().unwrap() as u32)
            .collect();
        if (packed.frame_w, packed.frame_h) != (fw, fh) {
            failures.push(format!(
                "{name}: frame {}x{} vs {fw}x{fh}",
                packed.frame_w, packed.frame_h
            ));
            continue;
        }
        if packed.delays != delays {
            failures.push(format!(
                "{name}: delays {:?} vs {:?}",
                &packed.delays[..packed.delays.len().min(6)],
                &delays[..delays.len().min(6)]
            ));
            continue;
        }
        if packed.upload_header("T") != case["header"].as_str().unwrap() {
            failures.push(format!(
                "{name}: header {} vs {}",
                packed.upload_header("T"),
                case["header"]
            ));
            continue;
        }
        let ours = decode_png(&packed.png, DecodeOpts::default()).unwrap();
        let theirs =
            decode_png(&b64(case["png"].as_str().unwrap()), DecodeOpts::default()).unwrap();
        let grid = tv_grid(fw, fh, delays.len());
        assert_eq!(
            (ours.width, ours.height),
            (grid.width, grid.height),
            "{name}: sheet size is tvGrid"
        );
        assert_eq!(
            (theirs.width, theirs.height),
            (grid.width, grid.height),
            "{name}: oracle sheet size is tvGrid"
        );
        assert!(
            packed.png.len() <= 3 * 1024 * 1024,
            "{name}: over the server's byte cap"
        );
        let (mean, max) = premul_diff(&ours.pixels, &theirs.pixels);
        // gAMA is a colour transform (one level either way), not an exact path
        let exact = unscaled(name, &bytes)
            && !name.contains("gama")
            && !name.contains("jpeg")
            && !name.contains("webp");
        rows.push(format!(
            "{name}: {fw}x{fh} x{} frames, mean {mean:.3} max {max:.1}{}",
            delays.len(),
            if exact { " (exact class)" } else { "" }
        ));
        if exact {
            exact_n += 1;
            if ours.pixels != theirs.pixels {
                failures.push(format!("{name}: sheets differ (mean {mean:.3}, max {max})"));
            }
        } else {
            tolerant_n += 1;
            // Per class bounds, measured and then fixed: smooth scaled pictures, resampled detail,
            // lossy codecs. The point is "the same picture", not "the same filter".
            let (mean_cap, max_cap) = if name.contains("uponu_office") {
                (2.5, 80.0)
            } else if name.contains("jpeg") || name.contains("webp") {
                (4.0, 80.0)
            } else if name.contains("smoke") || name.contains("car_blue") || name.contains("gama") {
                (0.5, 1.5)
            } else if name.contains("1000") {
                (5.0, 64.0)
            } else {
                (3.0, 64.0)
            };
            if mean > mean_cap || max > max_cap {
                failures.push(format!(
                    "{name}: mean {mean:.3} (cap {mean_cap}) max {max:.1} (cap {max_cap})"
                ));
            }
        }
    }
    eprintln!("{}", rows.join("\n"));
    eprintln!(
        "tv packer: {exact_n} exact, {tolerant_n} within tolerance, {err_n} identical refusals"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(exact_n > 25 && err_n >= 13);
}

#[test]
fn the_size_gate_refuses_before_decoding() {
    let big = vec![0u8; MAX_INPUT_BYTES + 1];
    let e = pack_picture(&big, "image/gif").unwrap_err();
    assert_eq!(e.to_string(), "That file is too big (50 MB at most).");
    let at_limit = vec![0u8; MAX_INPUT_BYTES];
    assert_eq!(
        pack_picture(&at_limit, "").unwrap_err().to_string(),
        "That file is not a picture this browser can open."
    );
}

#[test]
fn a_thinned_gif_keeps_its_total_duration_up_to_the_server_clamp() {
    let gifs = fixture("gif.json");
    let c = gifs["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "animation_200_frames")
        .unwrap();
    let p = pack_picture(&b64(c["b64"].as_str().unwrap()), "image/gif").unwrap();
    assert_eq!(p.delays.len(), 48);
    let total_in: u32 = (0..200u32)
        .map(|i| pa_media::tv::tv_frame_delay((i * 10) as f64))
        .sum();
    // every kept frame stands in for 4 or 5 source frames; sums above 10000 are clamped by the
    // server again, which `delays` (the TS contract) does not apply: they stay as summed
    assert!(p.delays.iter().all(|&d| d <= 65_535));
    assert_eq!(p.delays.iter().sum::<u32>(), total_in);
}

/// Seeded corruption of every input the oracle recorded (PNG, GIF, JPEG, WebP, BMP): the packer
/// returns, whatever the bytes, and never panics. (The long run is `fuzz/`.)
#[test]
fn corrupted_pictures_never_panic() {
    let oracle = fixture("tv_pack.json");
    let gifs = fixture("gif.json");
    let mut s: u64 = 0x2545_f491_4f6c_dd1d;
    let mut rnd = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let mut ran = 0;
    for case in oracle["cases"].as_array().unwrap() {
        if case["input"].get("zeros").is_some() {
            continue;
        }
        let base = input_bytes(case, &gifs);
        // the huge GIF canvases are legal and slow in a debug build; their structure is covered by gif_fixtures
        if base.is_empty()
            || (gif::is_gif(&base)
                && gif::parse_gif(&base)
                    .is_ok_and(|g| g.width as u64 * g.height as u64 > 1_000_000))
        {
            continue;
        }
        for _ in 0..25 {
            let mut b = base.clone();
            for _ in 0..(1 + rnd() % 4) {
                let p = (rnd() % b.len() as u64) as usize;
                match rnd() % 4 {
                    0 => b[p] = rnd() as u8,
                    1 => b[p] ^= 1 << (rnd() % 8),
                    2 => b.truncate(p + 1),
                    _ => {
                        b.remove(p);
                    }
                }
                if b.is_empty() {
                    break;
                }
            }
            if gif::parse_gif(&b).is_ok_and(|g| g.width as u64 * g.height as u64 > 1_000_000) {
                continue;
            }
            let _ = pack_picture(&b, "");
            ran += 1;
        }
    }
    assert!(ran > 1000, "{ran}");
}

/// CONFERENCE-120: the path entry refuses on the file's LENGTH, before reading a byte.
#[test]
fn conference_120_a_file_over_the_limit_is_refused_without_being_read() {
    use std::io::Write;
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    // A sparse file: 50 MiB + 1 of length costs no disk and no read.
    let big = dir.join("pa-media-too-big.bin");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(MAX_INPUT_BYTES as u64 + 1).unwrap();
    let e = pa_media::tv::pack_picture_file(&big, "image/png").unwrap_err();
    assert_eq!(e.to_string(), "That file is too big (50 MB at most).");
    std::fs::remove_file(&big).unwrap();
    // A small picture goes through the same path as the slice entry.
    let gifs = fixture("gif.json");
    let c = gifs["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "animation_20_frames")
        .unwrap();
    let bytes = b64(c["b64"].as_str().unwrap());
    let small = dir.join("pa-media-small.gif");
    std::fs::File::create(&small)
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let via_file = pa_media::tv::pack_picture_file(&small, "image/gif").unwrap();
    std::fs::remove_file(&small).unwrap();
    assert_eq!(via_file, pack_picture(&bytes, "image/gif").unwrap());
    assert!(pa_media::tv::pack_picture_file(&dir.join("pa-media-missing"), "").is_err());
}
