//! The art catalog: every furniture and decal id a map can place, and every grid sheet a ground or
//! wall cell can name — built from the Tiled tilesets exactly as `server/src/core/assets/
//! tiledFurniture.ts` builds it, so an id means the same picture on both stacks.
//!
//! IO-free on purpose: the server reads the `.tsj` files and the atlas manifest and hands their
//! text in; the client receives the finished catalog over the wire.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::TILE;

/// A grid tileset (ground, wall, decal sheet): enough to cut cell (col, row) out of its image.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SheetGrid {
    /// Path under `assets/tiled`.
    pub image: String,
    pub columns: u32,
    pub rows: u32,
    pub tile_w: u32,
    pub tile_h: u32,
    pub spacing: u32,
    pub margin: u32,
}

impl SheetGrid {
    /// The pixel rectangle of a cell — `margin + col * (w + spacing)`, as `sheetFrame` cuts it.
    pub fn cell_rect(&self, col: u32, row: u32) -> [u32; 4] {
        [
            self.margin + col * (self.tile_w + self.spacing),
            self.margin + row * (self.tile_h + self.spacing),
            self.tile_w,
            self.tile_h,
        ]
    }

    /// A ground cell's local tile id as a rectangle of this sheet.
    pub fn tile_rect(&self, local_id: u32) -> Option<[u32; 4]> {
        if self.columns == 0 {
            return None;
        }
        let (col, row) = (local_id % self.columns, local_id / self.columns);
        (row < self.rows).then(|| self.cell_rect(col, row))
    }
}

/// One placeable id (`FurnitureCatalogEntry`), plus where its picture is.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    /// Path under `assets/tiled` of the image holding the picture (the furniture atlas, a pack
    /// sheet, or the piece's own file).
    pub image: String,
    /// The picture's rectangle inside `image`.
    pub rect: [u32; 4],
    pub width: f64,
    pub height: f64,
    pub footprint_w: i32,
    pub footprint_h: i32,
    pub decal: bool,
    pub can_sit_on: bool,
    pub sit_facing: Option<u8>,
    pub can_walk_over: bool,
    pub background_tiles: i32,
    /// For an animation frame: (group, frame index, duration in ms).
    pub anim: Option<(String, u32, u32)>,
    /// The art id this piece shows while switched on (`onState`), if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_state: Option<String>,
    /// The tile's default action (a placement's own `action` overrides it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<crate::layout::Action>,
    #[serde(default)]
    pub pet_can_sit_on: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub sheets: HashMap<String, SheetGrid>,
    pub entries: HashMap<String, Entry>,
}

#[derive(Deserialize)]
struct Tileset {
    name: String,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    imageheight: u32,
    #[serde(default)]
    columns: u32,
    #[serde(default)]
    tilewidth: u32,
    #[serde(default)]
    tileheight: u32,
    #[serde(default)]
    spacing: u32,
    #[serde(default)]
    margin: u32,
    #[serde(default)]
    tiles: Vec<Tile>,
}

#[derive(Deserialize)]
struct Tile {
    id: u32,
    #[serde(default, rename = "type")]
    class: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    imagewidth: u32,
    #[serde(default)]
    imageheight: u32,
    #[serde(default)]
    properties: Vec<Prop>,
    #[serde(default)]
    animation: Vec<AnimFrame>,
}

#[derive(Deserialize)]
struct Prop {
    name: String,
    value: serde_json::Value,
}

#[derive(Deserialize)]
struct AnimFrame {
    tileid: u32,
    duration: u32,
}

struct AtlasManifest {
    image: String,
    frames: HashMap<String, [u32; 4]>,
}

impl<'de> Deserialize<'de> for AtlasRect {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct R {
            x: u32,
            y: u32,
            w: u32,
            h: u32,
        }
        let r = R::deserialize(d)?;
        Ok(AtlasRect([r.x, r.y, r.w, r.h]))
    }
}
struct AtlasRect([u32; 4]);

#[derive(Deserialize)]
struct AtlasManifestRaw {
    image: String,
    frames: HashMap<String, AtlasRect>,
}

/// `footprintOf`: the cells a picture covers, rounded and clamped to 1..=16.
fn footprint_of(px: u32) -> i32 {
    ((px as f32 / TILE as f32).round() as i32).clamp(1, 16)
}

fn sit_facing_from_letter(v: Option<&serde_json::Value>) -> Option<u8> {
    match v.and_then(|v| v.as_str()) {
        Some("N") => Some(3),
        Some("E") => Some(2),
        Some("S") => Some(0),
        Some("W") => Some(1),
        _ => None,
    }
}

impl Catalog {
    /// Build the catalog from the tileset JSON texts and the furniture atlas manifest. A tileset
    /// that does not parse is skipped with its name in the returned warnings — one broken file
    /// must not take the whole world's art with it.
    pub fn from_tilesets(tilesets: &[(String, String)], atlas_manifest: Option<&str>) -> (Catalog, Vec<String>) {
        let mut warnings = Vec::new();
        let atlas = atlas_manifest.and_then(|text| match serde_json::from_str::<AtlasManifestRaw>(text) {
            Ok(raw) => Some(AtlasManifest {
                image: raw.image,
                frames: raw.frames.into_iter().map(|(k, v)| (k, v.0)).collect(),
            }),
            Err(e) => {
                warnings.push(format!("atlas manifest: {e}"));
                None
            }
        });
        let mut cat = Catalog::default();
        for (file, text) in tilesets {
            let ts: Tileset = match serde_json::from_str(text) {
                Ok(ts) => ts,
                Err(e) => {
                    warnings.push(format!("{file}: {e}"));
                    continue;
                }
            };
            cat.add_tileset(&ts, atlas.as_ref());
        }
        (cat, warnings)
    }

    fn add_tileset(&mut self, ts: &Tileset, atlas: Option<&AtlasManifest>) {
        let grid = match (&ts.image, ts.columns) {
            (Some(image), columns) if columns > 0 => {
                let th = ts.tileheight.max(1);
                let rows = (ts.imageheight.saturating_sub(2 * ts.margin) + ts.spacing) / (th + ts.spacing);
                let g = SheetGrid {
                    image: image.clone(),
                    columns,
                    rows,
                    tile_w: ts.tilewidth,
                    tile_h: ts.tileheight,
                    spacing: ts.spacing,
                    margin: ts.margin,
                };
                self.sheets.insert(ts.name.clone(), g.clone());
                Some(g)
            }
            _ => None,
        };

        let by_id: HashMap<u32, &Tile> = ts.tiles.iter().map(|t| (t.id, t)).collect();
        let frame_components: std::collections::HashSet<u32> = ts
            .tiles
            .iter()
            .flat_map(|t| t.animation.iter().map(|f| f.tileid))
            .collect();

        for tile in &ts.tiles {
            if tile.animation.is_empty() && frame_components.contains(&tile.id) {
                continue; // a frame of some animation, entered with its group below
            }
            let Some(id) = prop_str(tile, "id") else { continue };
            if tile.animation.is_empty() {
                if let Some(e) = entry_for(tile, grid.as_ref(), atlas, &id, None) {
                    self.entries.insert(id, e);
                }
                continue;
            }
            for (i, fr) in tile.animation.iter().enumerate() {
                let Some(frame_tile) = by_id.get(&fr.tileid) else {
                    continue;
                };
                let Some(frame_id) = prop_str(frame_tile, "id") else {
                    continue;
                };
                let anim = Some((format!("{id}__anim"), i as u32, fr.duration));
                if let Some(e) = entry_for(frame_tile, grid.as_ref(), atlas, &frame_id, anim) {
                    self.entries.insert(frame_id, e);
                }
            }
        }
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.get(id)
    }

    /// The frames of an animation group in order, with their durations.
    pub fn anim_frames(&self, group: &str) -> Vec<(String, u32)> {
        let mut v: Vec<(u32, String, u32)> = self
            .entries
            .iter()
            .filter_map(|(id, e)| e.anim.as_ref().filter(|a| a.0 == group).map(|a| (a.1, id.clone(), a.2)))
            .collect();
        v.sort();
        v.into_iter().map(|(_, id, d)| (id, d)).collect()
    }
}

fn prop<'a>(tile: &'a Tile, name: &str) -> Option<&'a serde_json::Value> {
    tile.properties.iter().find(|p| p.name == name).map(|p| &p.value)
}

fn prop_str(tile: &Tile, name: &str) -> Option<String> {
    prop(tile, name)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn entry_for(
    tile: &Tile,
    grid: Option<&SheetGrid>,
    atlas: Option<&AtlasManifest>,
    id: &str,
    anim: Option<(String, u32, u32)>,
) -> Option<Entry> {
    let (image, rect, w, h) = if let Some(own) = &tile.image {
        // A collection tile: the baked atlas holds it when it is current, its own file otherwise.
        match atlas.and_then(|a| a.frames.get(id).map(|r| (a.image.clone(), *r))) {
            Some((img, r)) => (img, r, tile.imagewidth, tile.imageheight),
            None => (
                own.clone(),
                [0, 0, tile.imagewidth, tile.imageheight],
                tile.imagewidth,
                tile.imageheight,
            ),
        }
    } else {
        let g = grid?;
        let r = g.tile_rect(tile.id)?;
        (g.image.clone(), r, g.tile_w, g.tile_h)
    };
    let decal = tile.class.as_deref() == Some("DecalTile");
    let b = |n: &str| !decal && prop(tile, n).and_then(|v| v.as_bool()).unwrap_or(false);
    Some(Entry {
        image,
        rect,
        width: w as f64,
        height: h as f64,
        footprint_w: footprint_of(w),
        footprint_h: footprint_of(h),
        decal,
        can_sit_on: b("canSitOn"),
        sit_facing: if decal {
            None
        } else {
            sit_facing_from_letter(prop(tile, "sitFacing"))
        },
        can_walk_over: b("canWalkOver"),
        background_tiles: if decal {
            0
        } else {
            prop(tile, "backgroundTiles")
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                .max(0) as i32
        },
        anim,
        // Filled in by the server from the engine's catalog (pa-sim reads the tile's action and
        // onState properties); a catalog built here alone leaves them empty.
        on_state: None,
        action: None,
        pet_can_sit_on: false,
    })
}
