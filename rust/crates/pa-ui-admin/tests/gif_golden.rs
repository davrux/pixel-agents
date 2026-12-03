//! The GIF decoder against `client/src/media/gifDecode.ts` run under Node
//! (`tools/gen-gif-fixtures.mts`): valid files, structural failures and 900 seeded mutations.

use base64::Engine;
use pa_ui_admin::media::gif::{parse_gif, render_gif};
use sha2::{Digest, Sha256};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

type Decoded = (u32, u32, Vec<(u32, String)>);

fn decode(bytes: &[u8]) -> Result<Decoded, String> {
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
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/gif.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let cases = v["cases"].as_array().unwrap();
    assert!(cases.len() > 900);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(case["b64"].as_str().unwrap())
            .unwrap();
        let expect = &case["expect"];
        let got = decode(&bytes);
        if let Some(msg) = expect.get("error") {
            assert_eq!(got.err().as_deref(), msg.as_str(), "{name}");
            continue;
        }
        let (w, h, frames) = got.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(u64::from(w), expect["width"].as_u64().unwrap(), "{name}");
        assert_eq!(u64::from(h), expect["height"].as_u64().unwrap(), "{name}");
        if let Some(list) = expect.get("frames").and_then(|l| l.as_array()) {
            assert_eq!(frames.len(), list.len(), "{name}");
            for (f, e) in frames.iter().zip(list) {
                assert_eq!(u64::from(f.0), e[0].as_u64().unwrap(), "{name}");
                assert_eq!(f.1, e[1].as_str().unwrap(), "{name}");
            }
        } else {
            let mut all = String::new();
            for (d, h) in &frames {
                all.push_str(&format!("{d}:{h};"));
            }
            assert_eq!(
                hex(&Sha256::digest(all.as_bytes())),
                expect["framesDigest"].as_str().unwrap(),
                "{name}"
            );
        }
    }
}
