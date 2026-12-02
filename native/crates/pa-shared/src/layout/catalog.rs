//! The furniture catalog and `entryFor` (SHAREDLOGIC-16, -17).
//! TS: `office/furnitureCatalog.ts` (`buildDynamicCatalog`, `getCatalogEntry`, `entryFor`).

use std::borrow::Cow;
use std::collections::HashMap;

use serde_json::Value;

use super::orient::turned_extent;
use super::{Action, PlacedFurniture};
use crate::js;

/// `DEFAULT_ANIMATION_FRAME_MS`.
pub const DEFAULT_ANIMATION_FRAME_MS: f64 = 200.0;

/// One `FurnitureCatalogEntry` as the client keeps it. Fields the wire row has but the entry does
/// not keep: `name`, `file`, `animationGroup`, `frame`, `durationMs` (only the groups survive).
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogEntry {
    /// Catalog id.
    pub id: String,
    /// Display label (a data string).
    pub label: String,
    /// Drawn width px (for a placement entry: the box it OCCUPIES).
    pub width: f64,
    /// Drawn height px.
    pub height: f64,
    /// Footprint columns.
    pub footprint_w: u32,
    /// Footprint rows.
    pub footprint_h: u32,
    /// Seat.
    pub can_sit_on: bool,
    /// Sit facing (a `Direction`); `0` (DOWN) is kept, absent is `None`.
    pub sit_facing: Option<i32>,
    /// Pets may perch.
    pub pet_can_sit_on: bool,
    /// Walk-over piece (rug, doormat).
    pub can_walk_over: bool,
    /// A decal entry.
    pub decal: bool,
    /// Air rows at the top (`0` is dropped, so absent is 0).
    pub background_tiles: u32,
    /// The ON variant's art id.
    pub on_state: Option<String>,
    /// The tile's own action.
    pub action: Option<Action>,
}

impl CatalogEntry {
    /// The entry in the shape the wire row has and the TS `entry` object has: only truthy flags
    /// are present. Used by tests and diagnostics.
    pub fn to_json(&self) -> Value {
        let mut o = serde_json::Map::new();
        o.insert("id".into(), self.id.clone().into());
        o.insert("label".into(), self.label.clone().into());
        o.insert("footprintW".into(), self.footprint_w.into());
        o.insert("footprintH".into(), self.footprint_h.into());
        o.insert("width".into(), self.width.into());
        o.insert("height".into(), self.height.into());
        if self.can_sit_on {
            o.insert("canSitOn".into(), true.into());
        }
        if let Some(f) = self.sit_facing {
            o.insert("sitFacing".into(), f.into());
        }
        if self.pet_can_sit_on {
            o.insert("petCanSitOn".into(), true.into());
        }
        if self.can_walk_over {
            o.insert("canWalkOver".into(), true.into());
        }
        if self.decal {
            o.insert("decal".into(), true.into());
        }
        if self.background_tiles != 0 {
            o.insert("backgroundTiles".into(), self.background_tiles.into());
        }
        if let Some(s) = &self.on_state {
            o.insert("onState".into(), s.clone().into());
        }
        if let Some(a) = &self.action {
            o.insert(
                "action".into(),
                serde_json::to_value(a).unwrap_or(Value::Null),
            );
        }
        Value::Object(o)
    }
}

/// Where a catalog id's pixels are (`spriteRefs`): an image under `/assets/tiled/` and a rect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteRef {
    /// Path relative to `/assets/tiled/`.
    pub img: String,
    /// Rect x.
    pub x: u32,
    /// Rect y.
    pub y: u32,
    /// Rect w.
    pub w: u32,
    /// Rect h.
    pub h: u32,
}

/// One frame of an animation group.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimFrame {
    /// Art id of the frame.
    pub id: String,
    /// How long it shows, ms (`durationMs ?? 200`).
    pub duration_ms: f64,
}

/// The furniture catalog built from `furnitureAssetsLoaded`.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    by_id: HashMap<String, CatalogEntry>,
    /// Groups in creation order (first seen), frames sorted by `frame` ascending (stable).
    groups: Vec<(String, Vec<AnimFrame>)>,
    /// id to index into `groups`: the FIRST group that contains it.
    group_of: HashMap<String, usize>,
    refs: HashMap<String, SpriteRef>,
}

/// Why a catalog could not be built; the caller keeps the old catalog.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CatalogError {
    /// The message had no `catalog` array.
    #[error("furnitureAssetsLoaded: no catalog")]
    Missing,
    /// The catalog had no usable row (`buildDynamicCatalog` returns false and keeps the old one).
    #[error("furnitureAssetsLoaded: the catalog is empty")]
    Empty,
}

fn f64_of(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn truthy_bool(v: Option<&Value>) -> bool {
    v.is_some_and(js::truthy)
}

impl Catalog {
    /// `buildDynamicCatalog` over the `furnitureAssetsLoaded` payload (`catalog`, `spriteRefs`).
    /// The FIRST row with a given id wins; `canSitOn`, `petCanSitOn`, `canWalkOver`, `decal`,
    /// `backgroundTiles`, `onState` and `action` are kept only when truthy; `sitFacing` is kept
    /// whenever defined. An absent or empty catalog is an error (the old catalog stays).
    pub fn from_message(payload: &Value) -> Result<Catalog, CatalogError> {
        let rows = payload
            .get("catalog")
            .and_then(Value::as_array)
            .ok_or(CatalogError::Missing)?;
        let mut cat = Catalog::default();
        let mut collected: Vec<(String, Vec<(f64, AnimFrame)>)> = Vec::new();
        for row in rows {
            let Some(id) = row.get("id").and_then(Value::as_str) else {
                continue;
            };
            let entry = CatalogEntry {
                id: id.to_owned(),
                label: row
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                width: f64_of(row.get("width")).unwrap_or(0.0),
                height: f64_of(row.get("height")).unwrap_or(0.0),
                footprint_w: f64_of(row.get("footprintW")).unwrap_or(1.0).max(0.0) as u32,
                footprint_h: f64_of(row.get("footprintH")).unwrap_or(1.0).max(0.0) as u32,
                can_sit_on: truthy_bool(row.get("canSitOn")),
                sit_facing: f64_of(row.get("sitFacing")).map(|f| f as i32),
                pet_can_sit_on: truthy_bool(row.get("petCanSitOn")),
                can_walk_over: truthy_bool(row.get("canWalkOver")),
                decal: truthy_bool(row.get("decal")),
                background_tiles: f64_of(row.get("backgroundTiles"))
                    .filter(|b| *b > 0.0)
                    .unwrap_or(0.0) as u32,
                on_state: row
                    .get("onState")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                action: row
                    .get("action")
                    .filter(|a| a.is_object())
                    .and_then(|a| serde_json::from_value(a.clone()).ok()),
            };
            if let (Some(group), Some(frame)) = (
                row.get("animationGroup")
                    .and_then(Value::as_str)
                    .filter(|g| !g.is_empty()),
                f64_of(row.get("frame")),
            ) {
                let duration = f64_of(row.get("durationMs")).unwrap_or(DEFAULT_ANIMATION_FRAME_MS);
                let af = (
                    frame,
                    AnimFrame {
                        id: id.to_owned(),
                        duration_ms: duration,
                    },
                );
                match collected.iter_mut().find(|(g, _)| g == group) {
                    Some((_, v)) => v.push(af),
                    None => collected.push((group.to_owned(), vec![af])),
                }
            }
            cat.by_id.entry(id.to_owned()).or_insert(entry);
        }
        if cat.by_id.is_empty() {
            return Err(CatalogError::Empty);
        }
        for (group, mut frames) in collected {
            frames.sort_by(|a, b| a.0.total_cmp(&b.0));
            cat.groups
                .push((group, frames.into_iter().map(|(_, f)| f).collect()));
        }
        for (gi, (_, frames)) in cat.groups.iter().enumerate() {
            for f in frames {
                cat.group_of.entry(f.id.clone()).or_insert(gi);
            }
        }
        if let Some(refs) = payload.get("spriteRefs").and_then(Value::as_object) {
            for (id, r) in refs {
                let n = |k: &str| f64_of(r.get(k)).unwrap_or(0.0).max(0.0) as u32;
                if let Some(img) = r.get("img").and_then(Value::as_str) {
                    cat.refs.insert(
                        id.clone(),
                        SpriteRef {
                            img: img.to_owned(),
                            x: n("x"),
                            y: n("y"),
                            w: n("w"),
                            h: n("h"),
                        },
                    );
                }
            }
        }
        Ok(cat)
    }

    /// `getCatalogEntry(id)`.
    pub fn get(&self, id: &str) -> Option<&CatalogEntry> {
        self.by_id.get(id)
    }

    /// `catalogSize()`: 0 until the message has arrived.
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// Whether the catalog has no entry (the client then keeps its dirty flag).
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// Where the pixels of `id` are (`spriteRefs[id]`).
    pub fn sprite_ref(&self, id: &str) -> Option<&SpriteRef> {
        self.refs.get(id)
    }

    /// The animation groups in creation order.
    pub fn animation_groups(&self) -> impl Iterator<Item = (&str, &[AnimFrame])> {
        self.groups.iter().map(|(g, f)| (g.as_str(), f.as_slice()))
    }

    /// The frames of the FIRST group containing `id` (any frame of a group is a valid key).
    pub(super) fn group_frames(&self, id: &str) -> Option<&[AnimFrame]> {
        self.group_of
            .get(id)
            .map(|&gi| self.groups[gi].1.as_slice())
    }

    /// Whether any animation group exists (a map with animated pieces keeps the loop awake).
    pub fn has_animation(&self, id: &str) -> bool {
        self.group_of.contains_key(id)
    }
}

/// `entryFor(item)`: the entry as it applies to THIS placement (size override, quarter turn,
/// scaled air rows), borrowed (object identity in the TS) when nothing changed.
pub fn entry_for<'a>(
    catalog: &'a Catalog,
    item: &PlacedFurniture,
) -> Option<Cow<'a, CatalogEntry>> {
    entry_for_parts(catalog, &item.id, item.width, item.height, item.angle)
}

/// [`entry_for`] for anything with an id and optional width, height and angle (a decal has none
/// of the three).
///
/// `placedW = item.width || entry.width` (0 and absent both fall back); the occupied box is
/// `turnedExtent(placedW, placedH, angle)`. A non-finite result (a NaN angle, which the server
/// never sends) gives `None`; the TS builds an entry full of NaN there.
pub fn entry_for_parts<'a>(
    catalog: &'a Catalog,
    id: &str,
    width: Option<f64>,
    height: Option<f64>,
    angle: Option<f64>,
) -> Option<Cow<'a, CatalogEntry>> {
    let entry = catalog.get(id)?;
    let pick = |v: Option<f64>, d: f64| match v {
        Some(x) if js::num_truthy(x) => x,
        _ => d,
    };
    let (w, h) = turned_extent(pick(width, entry.width), pick(height, entry.height), angle);
    if w == entry.width && h == entry.height {
        return Some(Cow::Borrowed(entry));
    }
    if !w.is_finite() || !h.is_finite() {
        return None;
    }
    let footprint_h = ((h / 16.0).ceil().max(1.0)) as u32;
    let footprint_w = ((w / 16.0).ceil().max(1.0)) as u32;
    let mut e = entry.clone();
    e.width = w;
    e.height = h;
    e.footprint_w = footprint_w;
    e.footprint_h = footprint_h;
    if entry.background_tiles != 0 {
        let scaled = (f64::from(entry.background_tiles) * (h / entry.height)).floor();
        e.background_tiles = if scaled.is_nan() {
            footprint_h
        } else {
            scaled.min(f64::from(footprint_h)).max(0.0) as u32
        };
    }
    Some(Cow::Owned(e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cat() -> Catalog {
        Catalog::from_message(&json!({
            "catalog": [
                {"id":"A","label":"A","width":32,"height":16,"footprintW":2,"footprintH":1,"canSitOn":true,"sitFacing":0},
                {"id":"A","label":"dup","width":99,"height":99,"footprintW":1,"footprintH":1},
                {"id":"PC","label":"PC","width":16,"height":32,"footprintW":1,"footprintH":2,"backgroundTiles":1,"onState":"PC_ON"},
                {"id":"F1","label":"F","width":16,"height":16,"footprintW":1,"footprintH":1,"animationGroup":"F__anim","frame":1,"durationMs":100},
                {"id":"F0","label":"F","width":16,"height":16,"footprintW":1,"footprintH":1,"animationGroup":"F__anim","frame":0},
                {"id":"Z","label":"Z","width":16,"height":16,"footprintW":1,"footprintH":1,"canSitOn":false,"backgroundTiles":0,"decal":true}
            ],
            "spriteRefs": {"A": {"img":"png/baked/atlas-furniture.png","x":1,"y":2,"w":32,"h":16}}
        })).unwrap()
    }

    #[test]
    fn first_row_wins_and_falsy_fields_drop() {
        let c = cat();
        assert_eq!(c.len(), 5);
        assert_eq!(c.get("A").unwrap().width, 32.0);
        assert_eq!(c.get("A").unwrap().sit_facing, Some(0));
        let z = c.get("Z").unwrap();
        assert!(!z.can_sit_on && z.decal && z.background_tiles == 0);
        assert_eq!(c.sprite_ref("A").unwrap().x, 1);
        assert!(c.sprite_ref("PC").is_none());
    }

    #[test]
    fn groups_sort_by_frame_and_default_the_duration() {
        let c = cat();
        let g: Vec<_> = c.animation_groups().collect();
        assert_eq!(g.len(), 1);
        assert_eq!(
            g[0].1
                .iter()
                .map(|f| (f.id.as_str(), f.duration_ms))
                .collect::<Vec<_>>(),
            [("F0", 200.0), ("F1", 100.0)]
        );
        assert!(c.has_animation("F1") && !c.has_animation("A"));
    }

    #[test]
    fn empty_or_missing_catalog_is_an_error() {
        assert_eq!(
            Catalog::from_message(&json!({"catalog": []})).unwrap_err(),
            CatalogError::Empty
        );
        assert_eq!(
            Catalog::from_message(&json!({})).unwrap_err(),
            CatalogError::Missing
        );
        assert_eq!(
            Catalog::from_message(&json!({"catalog": [{"label": "no id"}]})).unwrap_err(),
            CatalogError::Empty
        );
    }

    #[test]
    fn entry_for_borrows_unless_resized_or_turned() {
        let c = cat();
        assert!(matches!(
            entry_for_parts(&c, "A", None, None, None),
            Some(Cow::Borrowed(_))
        ));
        assert!(matches!(
            entry_for_parts(&c, "A", Some(0.0), Some(0.0), Some(180.0)),
            Some(Cow::Borrowed(_))
        ));
        let turned = entry_for_parts(&c, "A", None, None, Some(90.0)).unwrap();
        assert_eq!(
            (
                turned.width,
                turned.height,
                turned.footprint_w,
                turned.footprint_h
            ),
            (16.0, 32.0, 1, 2)
        );
        let off = entry_for_parts(&c, "A", None, None, Some(37.0)).unwrap();
        assert_eq!((off.width, off.height), (35.0, 32.0));
        assert_eq!((off.footprint_w, off.footprint_h), (3, 2));
        assert!(entry_for_parts(&c, "nope", None, None, None).is_none());
        assert!(entry_for_parts(&c, "A", None, None, Some(f64::NAN)).is_none());
    }

    #[test]
    fn air_rows_scale_with_a_resize_and_are_capped() {
        let c = cat();
        // 16x32 PC with one air row, doubled in height: floor(1 * 64/32) = 2 capped at footprintH 4.
        let e = entry_for_parts(&c, "PC", None, Some(64.0), None).unwrap();
        assert_eq!((e.footprint_h, e.background_tiles), (4, 2));
        let e = entry_for_parts(&c, "PC", None, Some(16.0), None).unwrap();
        assert_eq!((e.footprint_h, e.background_tiles), (1, 0));
    }
}
