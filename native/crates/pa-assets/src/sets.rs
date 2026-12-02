//! `sets.json` and the furniture atlas manifest (`client/src/net/tiledSheets.ts`): HTTP-21,
//! HTTP-22, RENDER-09, RENDER-10.

use std::collections::{BTreeSet, HashMap};

use pa_shared::layout::{OfficeLayout, SetsEntry, sets_json_entries};
use serde_json::Value;

use crate::AssetError;

/// Where the atlas manifest is when `sets.json` names none (`png/baked/atlas-furniture.json`).
pub const DEFAULT_ATLAS_MANIFEST: &str = "png/baked/atlas-furniture.json";

/// The prefix every tileset, atlas and ref image path is joined to (`/assets/tiled/`).
pub const TILED_PREFIX: &str = "/assets/tiled/";

/// `sets.json`: `{sheets?: [...], atlas?: string}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetsJson {
    /// Every grid tileset the server has, in the server's order (sorted by name).
    pub entries: Vec<SetsEntry>,
    /// Where the atlas manifest is, relative to `assets/tiled`; `None` when absent or empty
    /// (`sets.atlas || DEFAULT`).
    pub atlas: Option<String>,
}

impl SetsJson {
    /// The manifest path: `sets.atlas || 'png/baked/atlas-furniture.json'`.
    pub fn atlas_manifest_path(&self) -> &str {
        self.atlas.as_deref().unwrap_or(DEFAULT_ATLAS_MANIFEST)
    }
}

/// Parses `sets.json`. `tileWidth`/`tileHeight` fall back to 16 when absent OR 0 (`||`),
/// `margin` to 0 (`??`), `img` to `png/baked/<name>.png` when absent or empty.
pub fn parse_sets_json(v: &Value) -> SetsJson {
    SetsJson {
        entries: sets_json_entries(v),
        atlas: v
            .get("atlas")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

/// One frame of the atlas manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtlasRect {
    /// x.
    pub x: u32,
    /// y.
    pub y: u32,
    /// w.
    pub w: u32,
    /// h.
    pub h: u32,
}

/// The furniture atlas manifest: `{image, width, height, gap, extrude, frames: {id: {x,y,w,h}}}`.
/// Rects, not a grid: the art has mixed sizes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtlasManifest {
    /// The image path, relative to `assets/tiled`.
    pub image: String,
    /// Declared width.
    pub width: u32,
    /// Declared height.
    pub height: u32,
    /// Gap between frames (informational).
    pub gap: u32,
    /// Extrusion of every frame (informational).
    pub extrude: u32,
    /// Where each catalog id sits.
    pub frames: HashMap<String, AtlasRect>,
}

/// Reads the manifest. Refused (`manifest has no frames`) when `frames` is missing or empty, and
/// when `image` is not a string (the TS would fetch `.../undefined`).
pub fn parse_manifest(v: &Value) -> Result<AtlasManifest, AssetError> {
    let frames = v
        .get("frames")
        .and_then(Value::as_object)
        .filter(|f| !f.is_empty())
        .ok_or_else(|| AssetError::Manifest("manifest has no frames".into()))?;
    let image = v
        .get("image")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AssetError::Manifest("manifest names no image".into()))?
        .to_owned();
    let n = |o: &Value, k: &str| {
        o.get(k)
            .and_then(Value::as_f64)
            .filter(|x| x.is_finite() && *x >= 0.0 && x.fract() == 0.0)
            .map(|x| x as u32)
    };
    let frames = frames
        .iter()
        .filter_map(|(id, r)| {
            Some((
                id.clone(),
                AtlasRect {
                    x: n(r, "x")?,
                    y: n(r, "y")?,
                    w: n(r, "w")?,
                    h: n(r, "h")?,
                },
            ))
        })
        .collect();
    Ok(AtlasManifest {
        image,
        width: n(v, "width").unwrap_or(0),
        height: n(v, "height").unwrap_or(0),
        gap: n(v, "gap").unwrap_or(0),
        extrude: n(v, "extrude").unwrap_or(0),
        frames,
    })
}

/// The tilesets a layout names: `floorSets` then `wallSets`, each name once, in first-seen order
/// (`new Set([...floorSets, ...wallSets])`).
pub fn named_sets(layout: &OfficeLayout) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for n in layout
        .floor_sets
        .iter()
        .flatten()
        .chain(layout.wall_sets.iter().flatten())
    {
        if seen.insert(n.clone()) {
            out.push(n.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sets_json_fallbacks_are_the_typescripts() {
        let s = parse_sets_json(&json!({
            "sheets": [
                {"name": "a", "columns": 3, "spacing": 2},
                {"name": "b", "columns": 5, "spacing": 6, "margin": 1, "img": "png/src/b.png", "tileWidth": 0, "tileHeight": 32},
                {"name": "c", "columns": 1, "spacing": 0, "img": ""}
            ],
            "atlas": ""
        }));
        assert_eq!(s.entries.len(), 3);
        assert_eq!(s.entries[0].img, "png/baked/a.png");
        assert_eq!(
            (
                s.entries[0].tile_w,
                s.entries[0].tile_h,
                s.entries[0].margin
            ),
            (16, 16, 0)
        );
        assert_eq!(
            (
                s.entries[1].tile_w,
                s.entries[1].tile_h,
                s.entries[1].margin
            ),
            (16, 32, 1)
        );
        assert_eq!(s.entries[2].img, "png/baked/c.png");
        assert_eq!(s.atlas_manifest_path(), DEFAULT_ATLAS_MANIFEST);
        let s = parse_sets_json(&json!({"atlas": "png/baked/x.json"}));
        assert_eq!(s.atlas_manifest_path(), "png/baked/x.json");
        assert!(s.entries.is_empty());
    }

    #[test]
    fn a_manifest_needs_frames_and_an_image() {
        assert!(parse_manifest(&json!({"image": "a.png", "frames": {}})).is_err());
        assert!(parse_manifest(&json!({"image": "a.png"})).is_err());
        assert!(parse_manifest(&json!({"frames": {"A": {"x":0,"y":0,"w":1,"h":1}}})).is_err());
        let m = parse_manifest(&json!({
            "image": "a.png", "width": 8, "height": 4, "gap": 2, "extrude": 1,
            "frames": {"A": {"x":1,"y":2,"w":3,"h":4}, "bad": {"x":"1"}}
        }))
        .unwrap();
        assert_eq!(m.frames.len(), 1);
        assert_eq!(
            m.frames["A"],
            AtlasRect {
                x: 1,
                y: 2,
                w: 3,
                h: 4
            }
        );
        assert_eq!((m.width, m.height), (8, 4));
    }
}
