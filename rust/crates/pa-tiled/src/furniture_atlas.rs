//! Pack every collection-of-images tile — furniture and decals — into ONE atlas PNG plus a
//! manifest of where each id sits, and keep that artifact current. Port of
//! `server/src/tiled/furnitureAtlas.ts`.
//!
//! The server bakes it itself when the sources changed (at startup and on a tileset save), so
//! "atlas or single files" is not a question anyone has to remember. A grid tileset is already an
//! atlas and stays one.
//!
//! Layout: shelf packing, 2 px between cells, each cell's border extruded 1 px into that gap — a
//! full-bleed decal next to a neighbour bleeds a stripe at fractional zoom otherwise. Tallest
//! first, ids breaking ties, so unchanged art gives a byte-identical file: the PNG is encoded the
//! way pngjs encodes it (adaptive filter by pngjs's own heuristic, zlib level 9 with `Z_RLE`, one
//! IDAT), which is what keeps a bake on either stack from churning the committed artifact.

use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::js;
use crate::tiled_registry::{is_decal_tileset, is_furniture_tileset};

/// Both relative to `assets/tiled`, under `png/baked/` — "a script owns these files".
pub const ATLAS_PNG_REL: &str = "png/baked/atlas-furniture.png";
pub const ATLAS_MANIFEST_REL: &str = "png/baked/atlas-furniture.json";

const GAP: u32 = 2;
const EXTRUDE: u32 = 1;
/// A fixed width keeps the packing, and so the file, stable.
const WIDTH: u32 = 1024;
/// Bumped when the packing itself changes, so an older bake counts as stale.
const LAYOUT_VERSION: u32 = 1;

/// One collection tile that belongs in the atlas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    /// Path relative to `assets/tiled`.
    pub file: String,
}

/// `collectSources`: every collection tile of a furniture or decal tileset (asked of its TILES,
/// never its filename), in a deterministic order; a duplicate id counts once.
pub fn collect_sources(tiled_dir: &Path) -> Result<Vec<Source>, String> {
    let mut files: Vec<String> = std::fs::read_dir(tiled_dir)
        .map_err(|e| format!("{}: {e}", tiled_dir.display()))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".tsj"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for file in files {
        let text = std::fs::read_to_string(tiled_dir.join(&file)).map_err(|e| format!("{file}: {e}"))?;
        let json: Value = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
        if !is_furniture_tileset(&json) && !is_decal_tileset(&json) {
            continue;
        }
        if json.get("image").is_some_and(|i| js::truthy(Some(i))) {
            continue; // a grid set is already one image
        }
        for tile in json.get("tiles").and_then(Value::as_array).into_iter().flatten() {
            let id = tile
                .get("properties")
                .and_then(Value::as_array)
                .and_then(|ps| ps.iter().find(|p| p.get("name").and_then(Value::as_str) == Some("id")))
                .and_then(|p| p.get("value"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let image = tile.get("image").and_then(Value::as_str).unwrap_or("");
            if id.is_empty() || image.is_empty() {
                continue;
            }
            if !seen.insert(id.to_owned()) {
                continue;
            }
            out.push(Source {
                id: id.to_owned(),
                file: image.to_owned(),
            });
        }
    }
    Ok(out)
}

/// `sourceKey`: a fingerprint of ids, paths and file CONTENT — not mtimes, which a fresh clone
/// renews and would turn every checkout into a re-bake and a git diff.
pub fn source_key(tiled_dir: &Path, sources: &[Source]) -> String {
    let mut h = Sha256::new();
    h.update(format!("v{LAYOUT_VERSION}|{WIDTH}|{GAP}|{EXTRUDE}"));
    for s in sources {
        h.update(format!("\0{}\0{}\0", s.id, s.file));
        match std::fs::read(tiled_dir.join(&s.file)) {
            Ok(bytes) => h.update(&bytes),
            Err(_) => h.update(b"missing"),
        }
    }
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// One packed frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub id: String,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// What a bake produced, written or not.
#[derive(Clone, Debug, PartialEq)]
pub struct Baked {
    pub png: Vec<u8>,
    /// `JSON.stringify(manifest, null, 2)` plus a newline, byte for byte.
    pub manifest_json: String,
    pub width: u32,
    pub height: u32,
    /// Sorted by id (`localeCompare`), as the manifest lists them.
    pub frames: Vec<Frame>,
    pub source_key: String,
    /// Sum of the source files, for the log line.
    pub source_bytes: u64,
    /// `<id>: <file> missing`.
    pub skipped: Vec<String>,
}

struct Rgba {
    w: u32,
    h: u32,
    data: Vec<u8>,
}

/// Decode any PNG to 8-bit RGBA, as `PNG.sync.read` hands it over.
fn decode_rgba(bytes: &[u8]) -> Result<Rgba, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width, info.height);
    let px = (w * h) as usize;
    let src = &buf[..info.buffer_size()];
    let data = match info.color_type {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => src.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => src.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => src.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    };
    if data.len() != px * 4 {
        return Err("unexpected PNG layout".into());
    }
    Ok(Rgba { w, h, data })
}

/// `PNG.bitblt`: copy a `w × h` rectangle.
#[allow(clippy::too_many_arguments)]
fn bitblt(src: &Rgba, dst: &mut Rgba, sx: u32, sy: u32, w: u32, h: u32, dx: u32, dy: u32) {
    for row in 0..h {
        let s = (((sy + row) * src.w + sx) * 4) as usize;
        let d = (((dy + row) * dst.w + dx) * 4) as usize;
        let n = (w * 4) as usize;
        dst.data[d..d + n].copy_from_slice(&src.data[s..s + n]);
    }
}

/// `bakeFurnitureAtlas` without writing: pack and encode.
pub fn bake_furniture_atlas(tiled_dir: &Path) -> Result<Baked, String> {
    let sources = collect_sources(tiled_dir)?;
    let mut skipped = Vec::new();
    let mut items: Vec<(Source, Rgba, u64)> = Vec::new();
    for s in &sources {
        let abs = tiled_dir.join(&s.file);
        let Ok(bytes) = std::fs::read(&abs) else {
            skipped.push(format!("{}: {} missing", s.id, s.file));
            continue;
        };
        let img = decode_rgba(&bytes).map_err(|e| format!("{}: {e}", s.file))?;
        items.push((s.clone(), img, bytes.len() as u64));
    }
    if items.is_empty() {
        return Err("no collection tiles found — is assets/tiled populated?".into());
    }
    // Tallest first packs shelves tightly; the id breaks ties, so the bytes never depend on
    // directory order.
    items.sort_by(|a, b| b.1.h.cmp(&a.1.h).then_with(|| js::locale_compare(&a.0.id, &b.0.id)));

    let mut placed: Vec<(u32, u32)> = Vec::with_capacity(items.len());
    let (mut cx, mut cy, mut shelf_h) = (EXTRUDE, EXTRUDE, 0);
    for (_, img, _) in &items {
        if cx + img.w + EXTRUDE > WIDTH {
            cx = EXTRUDE;
            cy += shelf_h + GAP;
            shelf_h = 0;
        }
        placed.push((cx, cy));
        cx += img.w + GAP;
        shelf_h = shelf_h.max(img.h);
    }
    let height = cy + shelf_h + EXTRUDE;

    let mut atlas = Rgba {
        w: WIDTH,
        h: height,
        data: vec![0; (WIDTH * height * 4) as usize],
    };
    for ((_, png, _), &(x, y)) in items.iter().zip(&placed) {
        let (w, h) = (png.w, png.h);
        bitblt(png, &mut atlas, 0, 0, w, h, x, y);
        // The one-pixel skirt: edges, then corners — a sample one texel outside the frame has to
        // land on this cell's own colour.
        bitblt(png, &mut atlas, 0, 0, 1, h, x - 1, y);
        bitblt(png, &mut atlas, w - 1, 0, 1, h, x + w, y);
        bitblt(png, &mut atlas, 0, 0, w, 1, x, y - 1);
        bitblt(png, &mut atlas, 0, h - 1, w, 1, x, y + h);
        bitblt(png, &mut atlas, 0, 0, 1, 1, x - 1, y - 1);
        bitblt(png, &mut atlas, w - 1, 0, 1, 1, x + w, y - 1);
        bitblt(png, &mut atlas, 0, h - 1, 1, 1, x - 1, y + h);
        bitblt(png, &mut atlas, w - 1, h - 1, 1, 1, x + w, y + h);
    }

    let mut frames: Vec<Frame> = items
        .iter()
        .zip(&placed)
        .map(|((s, img, _), &(x, y))| Frame {
            id: s.id.clone(),
            x,
            y,
            w: img.w,
            h: img.h,
        })
        .collect();
    frames.sort_by(|a, b| js::locale_compare(&a.id, &b.id));
    let key = source_key(tiled_dir, &sources);
    let manifest_json = manifest_json(height, &key, &frames);
    let png = encode_png_like_pngjs(WIDTH, height, &atlas.data)?;
    Ok(Baked {
        png,
        manifest_json,
        width: WIDTH,
        height,
        frames,
        source_key: key,
        source_bytes: items.iter().map(|i| i.2).sum(),
        skipped,
    })
}

/// The manifest exactly as `JSON.stringify(manifest, null, 2)` writes it.
fn manifest_json(height: u32, key: &str, frames: &[Frame]) -> String {
    let q = |s: &str| serde_json::to_string(s).expect("a string serializes");
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"image\": {},\n", q(ATLAS_PNG_REL)));
    out.push_str(&format!("  \"width\": {WIDTH},\n  \"height\": {height},\n"));
    out.push_str(&format!("  \"gap\": {GAP},\n  \"extrude\": {EXTRUDE},\n"));
    out.push_str(&format!("  \"sourceKey\": {},\n", q(key)));
    if frames.is_empty() {
        out.push_str("  \"frames\": {}\n}\n");
        return out;
    }
    out.push_str("  \"frames\": {\n");
    for (i, f) in frames.iter().enumerate() {
        out.push_str(&format!(
            "    {}: {{\n      \"x\": {},\n      \"y\": {},\n      \"w\": {},\n      \"h\": {}\n    }}{}\n",
            q(&f.id),
            f.x,
            f.y,
            f.w,
            f.h,
            if i + 1 < frames.len() { "," } else { "" }
        ));
    }
    out.push_str("  }\n}\n");
    out
}

/// Bake and write both files (`bakeFurnitureAtlas` without `dryRun`).
pub fn bake_and_write_furniture_atlas(tiled_dir: &Path) -> Result<Baked, String> {
    let baked = bake_furniture_atlas(tiled_dir)?;
    let png_path = tiled_dir.join(ATLAS_PNG_REL);
    if let Some(dir) = png_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&png_path, &baked.png).map_err(|e| e.to_string())?;
    std::fs::write(tiled_dir.join(ATLAS_MANIFEST_REL), &baked.manifest_json).map_err(|e| e.to_string())?;
    Ok(baked)
}

/// `ensureFurnitureAtlas`: bake only if the art changed since the last bake. Never fails — a
/// world with a stale atlas still runs (ids it lacks fall back to their own file) — and returns
/// whether it baked and why, for the caller to log.
pub fn ensure_furniture_atlas(assets_root: &Path) -> (bool, String) {
    let tiled_dir = assets_root.join("assets").join("tiled");
    if !tiled_dir.exists() {
        return (false, "no assets/tiled directory".into());
    }
    let sources = match collect_sources(&tiled_dir) {
        Ok(s) => s,
        Err(e) => return (false, format!("bake failed: {e}")),
    };
    if sources.is_empty() {
        return (false, "no collection tiles".into());
    }
    let key = source_key(&tiled_dir, &sources);
    let manifest = tiled_dir.join(ATLAS_MANIFEST_REL);
    if manifest.exists() && tiled_dir.join(ATLAS_PNG_REL).exists() {
        let current = std::fs::read_to_string(&manifest)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        if current
            .as_ref()
            .and_then(|m| m.get("sourceKey"))
            .and_then(Value::as_str)
            == Some(key.as_str())
        {
            return (false, format!("current ({} tiles)", sources.len()));
        }
    }
    match bake_and_write_furniture_atlas(&tiled_dir) {
        Ok(r) => {
            let mut reason = format!(
                "{} tiles → {}×{}, {} KB",
                r.frames.len(),
                r.width,
                r.height,
                js::num_str((r.png.len() as f64 / 1024.0).round())
            );
            if !r.skipped.is_empty() {
                reason.push_str(&format!(", {} skipped", r.skipped.len()));
            }
            (true, reason)
        }
        Err(e) => (false, format!("bake failed: {e}")),
    }
}

/// An RGBA8 PNG as `PNG.sync.write` (pngjs 5) writes one: IHDR, one IDAT, IEND; each row filtered
/// with whichever of the five filters has the smallest sum of |signed difference| (pngjs's own
/// heuristic, first one wins a tie), then zlib at level 9 with the RLE strategy.
pub fn encode_png_like_pngjs(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let filtered = filter_like_pngjs(width as usize, height as usize, rgba);
    let config = zlib_rs::DeflateConfig {
        level: 9,
        method: zlib_rs::Method::Deflated,
        window_bits: 15,
        mem_level: 8,
        strategy: zlib_rs::Strategy::Rle,
    };
    let mut out = vec![0u8; zlib_rs::compress_bound(filtered.len())];
    let (compressed, rc) = zlib_rs::compress_slice(&mut out, &filtered, config);
    if rc != zlib_rs::ReturnCode::Ok {
        return Err(format!("deflate failed: {rc:?}"));
    }
    let mut png = Vec::with_capacity(compressed.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", compressed);
    chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc = crc32fast::Hasher::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.finalize().to_be_bytes());
}

fn paeth(left: i32, above: i32, up_left: i32) -> i32 {
    let p = left + above - up_left;
    let (pl, pa, pu) = ((p - left).abs(), (p - above).abs(), (p - up_left).abs());
    if pl <= pa && pl <= pu {
        left
    } else if pa <= pu {
        above
    } else {
        up_left
    }
}

/// `filter-pack.js` with all five filter types, bpp 4.
fn filter_like_pngjs(width: usize, height: usize, px: &[u8]) -> Vec<u8> {
    const BPP: usize = 4;
    let bw = width * BPP;
    let mut raw = Vec::with_capacity((bw + 1) * height);
    let predict = |ft: u8, row: usize, x: usize| -> i32 {
        let pos = row * bw;
        let left = if x >= BPP { i32::from(px[pos + x - BPP]) } else { 0 };
        let up = if row > 0 { i32::from(px[pos + x - bw]) } else { 0 };
        let up_left = if row > 0 && x >= BPP {
            i32::from(px[pos + x - bw - BPP])
        } else {
            0
        };
        match ft {
            0 => 0,
            1 => left,
            2 => up,
            3 => (left + up) >> 1,
            _ => paeth(left, up, up_left),
        }
    };
    for row in 0..height {
        let pos = row * bw;
        let mut sel = 0u8;
        let mut min = u64::MAX;
        for ft in 0..5u8 {
            let sum: u64 = (0..bw)
                .map(|x| (i32::from(px[pos + x]) - predict(ft, row, x)).unsigned_abs() as u64)
                .sum();
            if sum < min {
                sel = ft;
                min = sum;
            }
        }
        raw.push(sel);
        for x in 0..bw {
            raw.push((i32::from(px[pos + x]) - predict(sel, row, x)) as u8);
        }
    }
    raw
}
