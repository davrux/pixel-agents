//! GID bookkeeping across every `assets/tiled/*.tsj` tileset — port of
//! `server/src/tiled/tiledRegistry.ts`.
//!
//! The registry numbers the tilesets alphabetically, the way Tiled numbers the tilesets of a map.
//! An IMPORT does not trust that numbering: it resolves a gid against the map's own `tilesets`
//! table ([`resolve_from_tmj_tilesets`]), and only reads class and properties from here.

use std::path::Path;

use serde_json::{Map, Value};

use crate::js;

/// The Tiled class every furniture tile carries — THE discriminator for "is this a furniture
/// tileset", never the filename.
pub const FURNITURE_TILE_CLASS: &str = "FurnitureTile";
/// Map art painted on a DecalLayer and nothing more (see `decal_props`).
pub const DECAL_TILE_CLASS: &str = "DecalTile";

/// One tile slot of a tileset (`RegistryTile`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegistryTile {
    /// Tiled's class for this tile, `None` for an unclassed one (or an empty slot).
    pub class: Option<String>,
    pub props: Map<String, Value>,
    /// This tile's own image (relative to `assets/tiled`) in a collection-of-images set.
    pub image: Option<String>,
}

/// One tileset file (`RegistryTileset`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegistryTileset {
    /// e.g. `floor-endesga.tsj`.
    pub file: String,
    pub name: String,
    pub firstgid: u32,
    pub tile_count: u32,
    /// Grid width in tiles; 0 for a collection of images.
    pub columns: u32,
    pub spacing: u32,
    /// Transparent px round the outside of the sheet: where the first cell starts.
    pub margin: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    /// A grid tileset's image under `assets/tiled`, `""` for a collection.
    pub image: String,
    /// Indexed by local tile id.
    pub tiles: Vec<RegistryTile>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TiledRegistry {
    pub tilesets: Vec<RegistryTileset>,
}

/// What a gid resolves to in one map.
#[derive(Clone, Copy, Debug)]
pub struct Resolved<'a> {
    pub tileset: &'a RegistryTileset,
    pub local_id: u32,
    pub tile: Option<&'a RegistryTile>,
}

impl<'a> Resolved<'a> {
    pub fn class(self) -> Option<&'a str> {
        self.tile.and_then(|t| t.class.as_deref())
    }
    pub fn prop(self, name: &str) -> Option<&'a Value> {
        self.tile.and_then(|t| t.props.get(name))
    }
    /// A string property, if it is one (`typeof props[name] === 'string'`).
    pub fn prop_str(self, name: &str) -> Option<&'a str> {
        self.prop(name).and_then(Value::as_str)
    }
    pub fn image(self) -> Option<&'a str> {
        self.tile.and_then(|t| t.image.as_deref())
    }
}

/// Does a tileset (as JSON) hold tiles of `class`? Asked of its tiles, never of its filename.
pub fn tileset_holds(json: &Value, class: &str) -> bool {
    json.get("tiles").and_then(Value::as_array).is_some_and(|tiles| {
        tiles
            .iter()
            .any(|t| t.get("type").and_then(Value::as_str) == Some(class))
    })
}

pub fn is_furniture_tileset(json: &Value) -> bool {
    tileset_holds(json, FURNITURE_TILE_CLASS)
}

pub fn is_decal_tileset(json: &Value) -> bool {
    tileset_holds(json, DECAL_TILE_CLASS)
}

/// One grid sheet, as `gridSheets` hands it to the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridSheet {
    pub name: String,
    pub columns: u32,
    pub spacing: u32,
    pub margin: u32,
    pub img: String,
    pub tile_width: u32,
    pub tile_height: u32,
}

/// Every GRID tileset with its geometry — all of them, because a map's ground may name any grid
/// tileset. Sorted by name (`localeCompare`).
pub fn grid_sheets(registry: &TiledRegistry) -> Vec<GridSheet> {
    let mut out: Vec<GridSheet> = registry
        .tilesets
        .iter()
        .filter(|ts| !ts.image.is_empty() && ts.columns > 0)
        .map(|ts| GridSheet {
            name: ts.file.strip_suffix(".tsj").unwrap_or(&ts.file).to_owned(),
            columns: ts.columns,
            spacing: ts.spacing,
            margin: ts.margin,
            img: ts.image.clone(),
            tile_width: ts.tile_width,
            tile_height: ts.tile_height,
        })
        .collect();
    out.sort_by(|a, b| js::locale_compare(&a.name, &b.name));
    out
}

fn u32_of(json: &Value, key: &str) -> u32 {
    json.get(key)
        .and_then(Value::as_f64)
        .map(|f| f.max(0.0) as u32)
        .unwrap_or(0)
}

impl TiledRegistry {
    /// `loadTiledRegistry`: every `.tsj` in `<assets_root>/assets/tiled`, alphabetically. A file
    /// that is not JSON fails the whole load, as `JSON.parse` does there.
    pub fn load(assets_root: &Path) -> Result<TiledRegistry, String> {
        Self::load_dir(&assets_root.join("assets").join("tiled"))
    }

    /// The same, from the `assets/tiled` directory itself.
    pub fn load_dir(tiled_dir: &Path) -> Result<TiledRegistry, String> {
        let mut files: Vec<String> = std::fs::read_dir(tiled_dir)
            .map_err(|e| format!("{}: {e}", tiled_dir.display()))?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|f| f.ends_with(".tsj"))
            .collect();
        files.sort();
        let mut texts = Vec::with_capacity(files.len());
        for f in files {
            let text = std::fs::read_to_string(tiled_dir.join(&f)).map_err(|e| format!("{f}: {e}"))?;
            texts.push((f, text));
        }
        Self::from_files(&texts)
    }

    /// IO-free: `(filename, JSON text)` pairs, numbered in the order given.
    pub fn from_files(files: &[(String, String)]) -> Result<TiledRegistry, String> {
        let mut tilesets = Vec::with_capacity(files.len());
        // GID 0 is reserved for "empty".
        let mut next_gid = 1u32;
        for (file, text) in files {
            let json: Value = serde_json::from_str(text).map_err(|e| format!("{file}: {e}"))?;
            let tiles_json: &[Value] = json
                .get("tiles")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            // Sized to reach the highest tile id, not just `tilecount`: deleting a tile from the
            // middle of a collection does not renumber what is left, so the last id can sit past
            // the count and must still resolve.
            let max_id = tiles_json
                .iter()
                .filter_map(|t| t.get("id").and_then(Value::as_i64))
                .max()
                .unwrap_or(-1);
            let slots = (u32_of(&json, "tilecount") as i64).max(max_id + 1).max(0) as u32;
            let mut tiles = vec![RegistryTile::default(); slots as usize];
            for t in tiles_json {
                let Some(id) = t.get("id").and_then(Value::as_i64) else {
                    continue;
                };
                if id < 0 || id >= slots as i64 {
                    continue;
                }
                let mut props = Map::new();
                for p in t.get("properties").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(name) = p.get("name").and_then(Value::as_str) {
                        props.insert(name.to_owned(), p.get("value").cloned().unwrap_or(Value::Null));
                    }
                }
                tiles[id as usize] = RegistryTile {
                    class: t.get("type").and_then(Value::as_str).map(str::to_owned),
                    props,
                    image: t.get("image").and_then(Value::as_str).map(str::to_owned),
                };
            }
            tilesets.push(RegistryTileset {
                file: file.clone(),
                name: json.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                firstgid: next_gid,
                tile_count: slots,
                columns: u32_of(&json, "columns"),
                spacing: u32_of(&json, "spacing"),
                margin: u32_of(&json, "margin"),
                image: json.get("image").and_then(Value::as_str).unwrap_or_default().to_owned(),
                tile_width: u32_of(&json, "tilewidth"),
                tile_height: u32_of(&json, "tileheight"),
                tiles,
            });
            next_gid += slots;
        }
        Ok(TiledRegistry { tilesets })
    }

    /// The tileset loaded from `file` (e.g. `floor-endesga.tsj`).
    pub fn by_source(&self, file: &str) -> Option<&RegistryTileset> {
        self.tilesets.iter().find(|t| t.file == file)
    }
}

/// `gidAt`: the registry gid of a local tile id in `file`.
pub fn gid_at(registry: &TiledRegistry, file: &str, local_id: i64) -> Option<u32> {
    let ts = registry.by_source(file)?;
    (local_id >= 0 && local_id < ts.tile_count as i64).then(|| ts.firstgid + local_id as u32)
}

/// A gid resolver for one map, built from THAT map's own `tilesets` table.
pub struct GidResolver<'a> {
    entries: Vec<(f64, &'a RegistryTileset, Option<f64>)>,
}

/// `resolveFromTmjTilesets`.
///
/// The map's table also decides where each tileset ENDS: capped at the next entry's `firstgid`
/// (including entries this build has no tileset for — an unknown tileset still owns its slice of
/// the number space in this map). That is what makes appending art to a tileset harmless for
/// maps saved before it, and the smaller of the two answers makes a map newer than the tilesets
/// leave a visible hole rather than confident nonsense.
pub fn resolve_from_tmj_tilesets<'a>(registry: &'a TiledRegistry, tmj_tilesets: &[Value]) -> GidResolver<'a> {
    let mut raw: Vec<(f64, String)> = tmj_tilesets
        .iter()
        .map(|t| {
            let firstgid = js::number(t.get("firstgid"));
            let source = js::to_string(t.get("source"));
            let base = source.rsplit('/').next().unwrap_or("").to_owned();
            (firstgid, base)
        })
        .filter(|(g, _)| g.is_finite() && *g > 0.0)
        .collect();
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let entries = raw
        .iter()
        .enumerate()
        .filter_map(|(i, (g, src))| registry.by_source(src).map(|ts| (*g, ts, raw.get(i + 1).map(|n| n.0))))
        .collect();
    GidResolver { entries }
}

impl<'a> GidResolver<'a> {
    pub fn resolve(&self, gid: f64) -> Option<Resolved<'a>> {
        if gid <= 0.0 || gid.is_nan() {
            return None;
        }
        for &(firstgid, tileset, next) in &self.entries {
            let end = (firstgid + tileset.tile_count as f64).min(next.unwrap_or(f64::MAX));
            if gid >= firstgid && gid < end {
                let local = gid - firstgid;
                // A fractional gid resolves to a tileset with no tile there; this port refuses it
                // outright (no real map carries one).
                if local.fract() != 0.0 {
                    return None;
                }
                let local_id = local as u32;
                return Some(Resolved {
                    tileset,
                    local_id,
                    tile: tileset.tiles.get(local_id as usize),
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reg() -> TiledRegistry {
        let a = json!({"name":"a","tilecount":3,"columns":0,"tiles":[{"id":0,"type":"FurnitureTile","properties":[{"name":"id","value":"A0"}]},{"id":4,"properties":[{"name":"id","value":"A4"}]}]});
        let b = json!({"name":"b","tilecount":2,"columns":2,"image":"png/b.png","tilewidth":16,"tileheight":16});
        TiledRegistry::from_files(&[("a.tsj".into(), a.to_string()), ("b.tsj".into(), b.to_string())]).unwrap()
    }

    #[test]
    fn slots_reach_the_highest_id() {
        let r = reg();
        assert_eq!(r.tilesets[0].tile_count, 5);
        assert_eq!(r.tilesets[1].firstgid, 6);
        assert_eq!(gid_at(&r, "b.tsj", 1), Some(7));
        assert!(is_furniture_tileset(&json!({"tiles":[{"type":"FurnitureTile"}]})));
    }

    #[test]
    fn the_map_decides_where_a_tileset_ends() {
        let r = reg();
        // The map was saved when a.tsj had 2 tiles: gid 3 is b's first tile, not a's third.
        let res = resolve_from_tmj_tilesets(
            &r,
            &[
                json!({"firstgid":1,"source":"../a.tsj"}),
                json!({"firstgid":3,"source":"b.tsj"}),
            ],
        );
        let t = res.resolve(3.0).unwrap();
        assert_eq!((t.tileset.file.as_str(), t.local_id), ("b.tsj", 0));
        assert_eq!(res.resolve(1.0).unwrap().prop_str("id"), Some("A0"));
        // An unknown tileset still owns its slice.
        let res = resolve_from_tmj_tilesets(
            &r,
            &[
                json!({"firstgid":1,"source":"a.tsj"}),
                json!({"firstgid":2,"source":"zzz.tsj"}),
            ],
        );
        assert!(res.resolve(2.0).is_none());
        // A map newer than the tilesets: past the file's count is a hole.
        let res = resolve_from_tmj_tilesets(&r, &[json!({"firstgid":1,"source":"b.tsj"})]);
        assert!(res.resolve(3.0).is_none());
    }

    #[test]
    fn grid_sheets_are_named_sorted_grids() {
        let s = grid_sheets(&reg());
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].name, "b");
    }
}
