//! The pixel pipelines against the TypeScript and headless Chromium (acceptance 2): the avatar
//! generator for every part combination, the sheet encoder and the import-cell scaling.
#![allow(missing_docs)]

use std::path::PathBuf;

use pa_editor::generator::{PartSelection, PartSheets, compose_avatar, generated_spec};
use pa_editor::import::{ImportGrid, scaled_cell};
use pa_editor::model::{Work, encode_sheet};
use pa_editor::sprite::Frame;
use serde_json::Value;
use sha2::{Digest, Sha256};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn load(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(fixtures().join(name)).unwrap()).unwrap()
}

fn sha(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn rows_json(frames: &[Frame]) -> Value {
    Value::Array(
        frames
            .iter()
            .map(|f| {
                Value::Array(
                    f.to_rows()
                        .into_iter()
                        .map(|r| Value::Array(r.into_iter().map(Value::String).collect()))
                        .collect(),
                )
            })
            .collect(),
    )
}

fn frames_from(v: &Value) -> Vec<Frame> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let rows: Vec<Vec<String>> = f
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    r.as_array()
                        .unwrap()
                        .iter()
                        .map(|c| c.as_str().unwrap().to_owned())
                        .collect()
                })
                .collect();
            Frame::from_rows(&rows)
        })
        .collect()
}

#[test]
fn editors_48_every_part_combination_composites_like_the_typescript() {
    let fx = load("avatar_compose.json");
    let sheets = PartSheets::bundled().unwrap();
    assert_eq!(generated_spec().to_json(), fx["spec"]);
    let mut n = 0;
    for h in fx["hashes"].as_array().unwrap() {
        let sel = PartSelection {
            skin: h["skin"].as_i64().unwrap() as i32,
            hair: h["hair"].as_i64().unwrap() as i32,
            outfit: h["outfit"].as_i64().unwrap() as i32,
        };
        let a = compose_avatar(sheets, sel);
        // JSON.stringify({down, right, up}): the keys sort the same way here.
        let mut m = serde_json::Map::new();
        m.insert("down".into(), rows_json(&a.work.down));
        m.insert("right".into(), rows_json(&a.work.right));
        m.insert("up".into(), rows_json(&a.work.up));
        let json = serde_json::to_string(&Value::Object(m)).unwrap();
        assert_eq!(
            sha(&json),
            h["hash"].as_str().unwrap(),
            "skin {} hair {} outfit {}",
            sel.skin,
            sel.hair,
            sel.outfit
        );
        assert_eq!(h["name"], "Avatar");
        n += 1;
    }
    assert_eq!(n, 6 * 9 * 7);
    // two combinations in full, so a hash mismatch can be told from a transcription error
    for f in fx["full"].as_array().unwrap() {
        let sel = PartSelection {
            skin: f["skin"].as_i64().unwrap() as i32,
            hair: f["hair"].as_i64().unwrap() as i32,
            outfit: f["outfit"].as_i64().unwrap() as i32,
        };
        let a = compose_avatar(sheets, sel);
        assert_eq!(a.work.down, frames_from(&f["down"]));
        assert_eq!(a.work.right, frames_from(&f["right"]));
        assert_eq!(a.work.up, frames_from(&f["up"]));
    }
}

#[test]
fn editors_43_the_sheet_encoder_matches_chromium() {
    let fx = load("sheet_encode.json");
    for c in fx["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let (w, h) = (
            c["w"].as_u64().unwrap() as usize,
            c["h"].as_u64().unwrap() as usize,
        );
        let rows = &c["rows"];
        let work = Work {
            down: frames_from(&rows["down"]),
            up: frames_from(&rows["up"]),
            right: frames_from(&rows["right"]),
            left: rows.get("left").map(frames_from),
        };
        let png = pa_media::encode_png(&encode_sheet(&work, w, h)).unwrap();
        let got = pa_media::png::decode_png(&png, Default::default()).unwrap();
        assert_eq!(
            (got.width as u64, got.height as u64),
            (c["width"].as_u64().unwrap(), c["height"].as_u64().unwrap()),
            "{name}: size"
        );
        use base64_like::decode;
        let want = decode(c["rgbaB64"].as_str().unwrap());
        assert_eq!(got.pixels.len(), want.len());
        let mut semi = 0;
        for (i, (g, w)) in got.pixels.chunks(4).zip(want.chunks(4)).enumerate() {
            assert_eq!(g[3], w[3], "{name}: alpha of pixel {i}");
            if g[3] == 0 || g[3] == 255 {
                assert_eq!(g, w, "{name}: pixel {i}");
            } else {
                // DEV-ED-1: the browser's canvas stores premultiplied 8-bit, so a colour channel
                // is off by up to half a premultiplied level, i.e. 127.5 / alpha.
                semi += 1;
                let bound = (127.5 / f64::from(g[3])).ceil() as i32 + 1;
                for k in 0..3 {
                    assert!(
                        (i32::from(g[k]) - i32::from(w[k])).abs() <= bound,
                        "{name}: pixel {i} channel {k}: {} vs {}",
                        g[k],
                        w[k]
                    );
                }
            }
        }
        if name == "semi_alpha" {
            assert!(semi > 0, "the case must exercise semi-transparent cells");
        }
    }
}

/// A base64 decoder for the fixtures (the crate has no base64 dependency and needs none).
mod base64_like {
    pub fn decode(s: &str) -> Vec<u8> {
        let val = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => 255,
        };
        let mut out = Vec::new();
        let mut buf = 0u32;
        let mut bits = 0;
        for &c in s.as_bytes() {
            let v = val(c);
            if v == 255 {
                continue;
            }
            buf = (buf << 6) | u32::from(v);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
                buf &= (1 << bits) - 1;
            }
        }
        out
    }
}

#[test]
fn editors_45_a_grid_cell_scales_nearest_neighbour_like_chromium() {
    let fx = load("import_cell.json");
    let bytes = std::fs::read(fixtures().join("png").join(fx["file"].as_str().unwrap())).unwrap();
    let img = pa_media::png::decode_png(&bytes, Default::default()).unwrap();
    for c in fx["cases"].as_array().unwrap() {
        let g = |k: &str| c[k].as_i64().unwrap() as i32;
        let grid = ImportGrid {
            cw: g("cw"),
            ch: g("ch"),
            ox: g("ox"),
            oy: g("oy"),
            gx: g("gx"),
            gy: g("gy"),
            scale: 1,
        };
        let sx = grid.ox + g("col") * (grid.cw + grid.gx);
        let sy = grid.oy + g("row") * (grid.ch + grid.gy);
        let got = scaled_cell(
            &img,
            sx,
            sy,
            grid.cw,
            grid.ch,
            g("W") as usize,
            g("H") as usize,
        );
        let want = frames_from(&Value::Array(vec![c["out"].clone()])).remove(0);
        assert_eq!(got, want, "cell {c}");
    }
}
