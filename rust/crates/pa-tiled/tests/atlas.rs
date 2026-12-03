//! The atlas bake against the committed `png/baked/atlas-furniture.{png,json}` — which a
//! TypeScript bake of the committed sources reproduces byte for byte (checked when this port was
//! written). In memory: nothing is written to assets/.

use std::path::Path;

use pa_tiled::furniture_atlas::{
    ATLAS_MANIFEST_REL, ATLAS_PNG_REL, bake_furniture_atlas, collect_sources, encode_png_like_pngjs, source_key,
};

fn tiled_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../assets/tiled")
}

fn rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = dec.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[test]
fn the_bake_reproduces_the_committed_atlas() {
    let dir = tiled_dir();
    let baked = bake_furniture_atlas(&dir).unwrap();
    let committed_json = std::fs::read_to_string(dir.join(ATLAS_MANIFEST_REL)).unwrap();
    let committed_png = std::fs::read(dir.join(ATLAS_PNG_REL)).unwrap();
    assert_eq!(baked.manifest_json, committed_json, "the manifest differs");
    // Pixels first, so a failure says which half broke.
    assert_eq!(rgba(&baked.png), rgba(&committed_png), "the pixels differ");
    assert_eq!(
        baked.png.len(),
        committed_png.len(),
        "same pixels, different encoding (size)"
    );
    assert!(baked.png == committed_png, "same pixels, different encoding");
    assert!(baked.skipped.is_empty());
}

#[test]
fn the_fingerprint_is_the_committed_one() {
    let dir = tiled_dir();
    let sources = collect_sources(&dir).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(ATLAS_MANIFEST_REL)).unwrap()).unwrap();
    assert_eq!(
        manifest["sourceKey"].as_str(),
        Some(source_key(&dir, &sources).as_str())
    );
}

#[test]
fn the_encoder_round_trips() {
    let px: Vec<u8> = (0..(7 * 5 * 4)).map(|i| (i * 37 % 251) as u8).collect();
    let png = encode_png_like_pngjs(7, 5, &px).unwrap();
    assert_eq!(rgba(&png), (7, 5, px));
}
