//! Receiving a zone map pushed from a mapper's machine — the validation and import logic of
//! `server/src/tiled/zonePushApi.ts`, as plain functions. The HTTP routes (`POST /tiled/zone`,
//! `GET`/`POST /tiled/assets`), the `X-Pixel-Admin-Token` check in constant time, the body limit
//! of [`MAX_PUSH_BYTES`] and the "layout changed" event are the router's.
//!
//! Every refusal carries the status and the exact error text of the TypeScript route.

use std::collections::HashMap;
use std::path::Path;

use pa_world::catalog::Catalog;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::js;
use crate::shared::{MAX_COLS, MAX_ROWS};
use crate::tiled_registry::TiledRegistry;
use crate::zone_import::{NO_IMPORT_SUFFIX, ZoneImportResult, ZoneMapStore, ZoneStore, import_zone_tmj};

/// A `.tmj` is a few hundred KB of JSON plus any images it carries.
pub const MAX_PUSH_BYTES: usize = 32 * 1024 * 1024;

/// A refused request: the HTTP status and the `{ error }` text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub error: String,
}

impl Refusal {
    fn bad(error: impl Into<String>) -> Refusal {
        Refusal {
            status: 400,
            error: error.into(),
        }
    }
    /// The JSON body the route answers with.
    pub fn body(&self) -> Value {
        json!({ "error": self.error })
    }
}

/// `mapSizeRefusal`: is this map an acceptable size? A zone stays at most about twice a screen
/// (`MAX_COLS`×`MAX_ROWS`). REFUSED rather than clamped: a clamp silently drops whatever was
/// painted past the edge, and the fix is to split the map into zones joined by a portal. At the
/// route and not in the import, because seeding runs at boot and may never keep a server down.
pub fn map_size_refusal(tmj: &Value) -> Option<String> {
    let (w, h) = (tmj.get("width"), tmj.get("height"));
    let cols = js::number(w);
    let rows = js::number(h);
    let whole = |n: f64| n.is_finite() && n.fract() == 0.0;
    if !whole(cols) || !whole(rows) || cols < 1.0 || rows < 1.0 {
        return Some(format!(
            "map size {}×{} is not a whole number of tiles",
            js::to_string(w),
            js::to_string(h)
        ));
    }
    if cols > MAX_COLS as f64 || rows > MAX_ROWS as f64 {
        return Some(format!(
            "map is {}×{} tiles, over the {MAX_COLS}×{MAX_ROWS} a zone may be — a zone stays at most about twice a screen. Split it into zones joined by a portal instead.",
            js::num_str(cols),
            js::num_str(rows)
        ));
    }
    None
}

/// A push that passed every check before the import.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidPush {
    pub zone_id: String,
    pub tmj: Value,
    /// Pictures the map references, by path under `assets/tiled`, decoded.
    pub files: HashMap<String, Vec<u8>>,
}

/// `handlePush`'s checks, in its order: the zone id (sent explicitly, so pusher and server cannot
/// disagree), the scratch-copy rule, the map's presence, its size (before anything is parsed into
/// a layout or written), then the carried files (traversal-shaped keys refused).
pub fn validate_push(body: &Value) -> Result<ValidPush, Refusal> {
    let zone_id = body
        .get("zoneId")
        .and_then(Value::as_str)
        .map(|s| s.trim_matches(js::is_space).to_lowercase());
    let zone_id = zone_id.unwrap_or_default();
    if !valid_zone_id(&zone_id) {
        return Err(Refusal::bad("invalid zoneId"));
    }
    if zone_id.ends_with(NO_IMPORT_SUFFIX) {
        return Err(Refusal::bad(format!(
            "zone ids ending in {NO_IMPORT_SUFFIX} are never imported"
        )));
    }
    let tmj = match body.get("tmj") {
        Some(t @ (Value::Object(_) | Value::Array(_))) => t.clone(),
        _ => return Err(Refusal::bad("missing tmj")),
    };
    if let Some(too_big) = map_size_refusal(&tmj) {
        return Err(Refusal::bad(too_big));
    }
    let mut files = HashMap::new();
    if let Some(Value::Object(map)) = body.get("files") {
        for (rel, b64) in map {
            let Value::String(b64) = b64 else {
                return Err(Refusal::bad(format!("invalid file path: {rel}")));
            };
            if rel.contains("..") || rel.starts_with('/') {
                return Err(Refusal::bad(format!("invalid file path: {rel}")));
            }
            files.insert(rel.clone(), decode_base64(b64));
        }
    }
    Ok(ValidPush { zone_id, tmj, files })
}

/// `^[a-z0-9][a-z0-9_-]{0,63}$`.
fn valid_zone_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// The whole of `POST /tiled/zone` after authentication: validate, load the registry fresh (a
/// tileset added since boot must resolve), import and store. The answer is the route's JSON.
#[allow(clippy::too_many_arguments)]
pub fn handle_push(
    body: &Value,
    tiled_dir: &Path,
    catalog: &Catalog,
    maps: &mut dyn ZoneMapStore,
    zones: &mut dyn ZoneStore,
    now_ms: i64,
) -> Result<(String, ZoneImportResult), Refusal> {
    let push = validate_push(body)?;
    let registry = TiledRegistry::load_dir(tiled_dir).map_err(Refusal::bad)?;
    let result = import_zone_tmj(
        &push.tmj,
        &registry,
        catalog,
        tiled_dir,
        &push.zone_id,
        maps,
        zones,
        Some(&push.files),
        now_ms,
    )
    .map_err(Refusal::bad)?;
    Ok((push.zone_id, result))
}

/// The success body of `POST /tiled/zone`.
pub fn push_response(zone_id: &str, r: &ZoneImportResult) -> Value {
    json!({
        "ok": true,
        "zoneId": zone_id,
        "cols": r.cols,
        "rows": r.rows,
        "furnitureCount": r.furniture_count,
        "imageCount": r.image_count,
        "unresolvedCount": r.unresolved_count,
        "notices": r.notices,
    })
}

/// `isPushableAsset`: an allow-list by SHAPE — a tileset at the top level, or a PNG under `png/`.
/// A write primitive accepting arbitrary paths under an app directory is worth more to an attacker
/// than the feature is to us.
pub fn is_pushable_asset(rel: &str) -> bool {
    if rel.contains("..") || rel.starts_with('/') || rel.contains('\\') {
        return false;
    }
    let name_char = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-');
    if let Some(stem) = rel.strip_suffix(".tsj")
        && !stem.is_empty()
        && stem.bytes().all(name_char)
    {
        return true;
    }
    match rel.strip_prefix("png/").and_then(|r| r.strip_suffix(".png")) {
        Some(mid) => !mid.is_empty() && mid.bytes().all(|c| name_char(c) || c == b'/') && !rel.contains("//"),
        None => false,
    }
}

/// `listPushableAssets`: every pushable file under `tiled_dir`, sorted.
pub fn list_pushable_assets(tiled_dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&e.path(), &rel, out);
            } else if is_pushable_asset(&rel) {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(tiled_dir, "", &mut out);
    out.sort();
    out
}

/// `hashFile`: 16 hex chars of sha256 — only ever compared for equality.
pub fn hash_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The body of `GET /tiled/assets`: what the server has, so a pusher sends only what differs.
pub fn asset_listing(tiled_dir: &Path) -> Value {
    let mut files = serde_json::Map::new();
    for rel in list_pushable_assets(tiled_dir) {
        if let Ok(bytes) = std::fs::read(tiled_dir.join(&rel)) {
            files.insert(rel, json!(hash_bytes(&bytes)));
        }
    }
    json!({ "files": files })
}

/// `POST /tiled/assets` after authentication: write each allowed file. Returns how many were
/// written; reloading the catalog afterwards is the caller's (the TypeScript did it explicitly,
/// because its watcher only reacted to furniture tilesets).
pub fn handle_asset_push(body: &Value, tiled_dir: &Path) -> Result<usize, Refusal> {
    let Some(Value::Object(files)) = body.get("files") else {
        return Err(Refusal::bad("missing files"));
    };
    let mut written = 0;
    for (rel, b64) in files {
        let Value::String(b64) = b64 else {
            return Err(Refusal::bad(format!("refused: {rel}")));
        };
        if !is_pushable_asset(rel) {
            return Err(Refusal::bad(format!("refused: {rel}")));
        }
        let full = tiled_dir.join(rel);
        // Belt and braces: whatever the join made of it must still be inside the directory.
        if !full.starts_with(tiled_dir) || full == tiled_dir {
            return Err(Refusal::bad(format!("refused: {rel}")));
        }
        let res = full
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&full, decode_base64(b64)));
        if let Err(e) = res {
            return Err(Refusal {
                status: 500,
                error: e.to_string(),
            });
        }
        written += 1;
    }
    Ok(written)
}

/// `Buffer.from(s, 'base64')`: lenient like Node's — both alphabets, characters outside them
/// skipped, decoding stops at the first `=`, a trailing partial group yields what it can.
pub fn decode_base64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushable_shapes() {
        assert!(is_pushable_asset("decal.tsj"));
        assert!(is_pushable_asset("png/src/images/a-b_c.png"));
        assert!(!is_pushable_asset("zones/uponu.tmj"));
        assert!(!is_pushable_asset("png/../x.png"));
        assert!(!is_pushable_asset("png//x.png"));
        assert!(!is_pushable_asset("sub/decal.tsj"));
        assert!(!is_pushable_asset("Pixels.tiled-project"));
    }

    #[test]
    fn push_validation_order() {
        let r = |v: Value| validate_push(&v).err().map(|r| r.error);
        assert_eq!(r(json!({})), Some("invalid zoneId".into()));
        assert_eq!(r(json!({"zoneId":"-x"})), Some("invalid zoneId".into()));
        assert_eq!(
            r(json!({"zoneId":"a-noimport"})),
            Some("zone ids ending in -noimport are never imported".into())
        );
        assert_eq!(r(json!({"zoneId":" Uponu "})), Some("missing tmj".into()));
        assert!(
            r(json!({"zoneId":"uponu","tmj":{"width":300,"height":5}}))
                .unwrap()
                .starts_with("map is 300×5 tiles")
        );
        assert_eq!(
            r(json!({"zoneId":"uponu","tmj":{"width":3,"height":5},"files":{"../x.png":"AA=="}})),
            Some("invalid file path: ../x.png".into())
        );
        let ok = validate_push(&json!({"zoneId":" Uponu ","tmj":{"width":3,"height":5},"files":{"png/a.png":"aGk="}}))
            .unwrap();
        assert_eq!(ok.zone_id, "uponu");
        assert_eq!(ok.files["png/a.png"], b"hi");
    }

    #[test]
    fn base64_is_lenient() {
        assert_eq!(decode_base64("aGVsbG8="), b"hello");
        assert_eq!(decode_base64("aGVs\nbG8"), b"hello");
        assert_eq!(decode_base64("_-8"), vec![0xff, 0xef]);
        assert_eq!(hash_bytes(b""), "e3b0c44298fc1c14");
    }
}
