//! `OfficeLayout` as the Node server stores it — the field names and meanings of
//! `shared/src/office/types.ts`, deserialized from the JSON in `pixel.db`'s `layouts` table and
//! serialized back to the same shape (an absent optional stays absent: `skip_serializing_if`).
//!
//! Every field of the TypeScript type is declared, so a layout read here and written back is the
//! layout that was read — the Tiled import, the zone push and the engine all share this one type.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// 3: ground cells hold a sheet's local tile id, image placements carry their file path.
    pub version: u32,
    pub cols: i32,
    pub rows: i32,
    /// How many laps a race over this map is (only meaningful when it has gates).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laps: Option<u32>,
    /// Per cell: the local tile id in `floor_sets[tile_floor_set[i]]`, or VOID.
    pub tiles: Vec<i32>,
    /// Which cells carry which race surface, as cell indices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surfaces: Option<BTreeMap<SurfaceKind, Vec<u32>>>,
    #[serde(default)]
    pub furniture: Vec<PlacedFurniture>,
    /// Legacy (version 1 only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_colors: Option<Vec<Option<i32>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_floor_set: Option<Vec<usize>>,
    /// Tiled's three flip bits per cell (H=1, V=2, D=4); absent when nothing is turned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_flip: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_sets: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_sets: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walls: Option<Walls>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_blocked: Option<Vec<bool>>,
    /// Per cell: the painted action, or null.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_actions: Option<Vec<Option<Action>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decals: Option<Vec<PlacedDecal>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texts: Option<Vec<PlacedText>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<PlacedImage>>,
}

impl Layout {
    pub fn in_bounds(&self, col: i32, row: i32) -> bool {
        col >= 0 && row >= 0 && col < self.cols && row < self.rows
    }

    pub fn idx(&self, col: i32, row: i32) -> usize {
        (row * self.cols + col) as usize
    }

    pub fn tile(&self, col: i32, row: i32) -> i32 {
        if !self.in_bounds(col, row) {
            return crate::VOID;
        }
        self.tiles.get(self.idx(col, row)).copied().unwrap_or(crate::VOID)
    }

    pub fn tile_action(&self, col: i32, row: i32) -> Option<&Action> {
        if !self.in_bounds(col, row) {
            return None;
        }
        self.tile_actions().get(self.idx(col, row)).and_then(Option::as_ref)
    }

    // Absent and empty are different on the wire (a round trip keeps which one it was); readers
    // only care about the contents.
    pub fn tile_floor_set(&self) -> &[usize] {
        self.tile_floor_set.as_deref().unwrap_or(&[])
    }

    pub fn tile_flip(&self) -> &[u8] {
        self.tile_flip.as_deref().unwrap_or(&[])
    }

    pub fn floor_sets(&self) -> &[String] {
        self.floor_sets.as_deref().unwrap_or(&[])
    }

    pub fn wall_sets(&self) -> &[String] {
        self.wall_sets.as_deref().unwrap_or(&[])
    }

    pub fn tile_blocked(&self) -> &[bool] {
        self.tile_blocked.as_deref().unwrap_or(&[])
    }

    pub fn tile_actions(&self) -> &[Option<Action>] {
        self.tile_actions.as_deref().unwrap_or(&[])
    }

    pub fn decals(&self) -> &[PlacedDecal] {
        self.decals.as_deref().unwrap_or(&[])
    }

    pub fn texts(&self) -> &[PlacedText] {
        self.texts.as_deref().unwrap_or(&[])
    }

    pub fn images(&self) -> &[PlacedImage] {
        self.images.as_deref().unwrap_or(&[])
    }
}

/// `SurfaceKind`: race physics painted on cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SurfaceKind {
    Rough,
    Boost,
    Item,
    Ice,
}

/// `ApplianceKind`: what an appliance tile is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ApplianceKind {
    #[serde(rename = "coffee")]
    Coffee,
    #[serde(rename = "drink")]
    Drink,
    #[serde(rename = "pet_feed")]
    PetFeed,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TvScreenRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// `Action`: what happens on a tile or at a placement. An action kind this build does not know
/// deserializes to [`Action::Unknown`] instead of failing the whole map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    MeetingRoom {
        #[serde(default)]
        video: bool,
        #[serde(default, rename = "meetingRoomName", skip_serializing_if = "Option::is_none")]
        meeting_room_name: Option<String>,
    },
    MeetingManager,
    Iframe {
        url: String,
    },
    Appliance {
        #[serde(default = "default_appliance")]
        pose: ApplianceKind,
    },
    Arcade,
    TimeClock,
    PetScores,
    Portal,
    Toggle,
    SpawnPoint,
    RaceGate {
        gate: u32,
    },
    RaceStart {
        slot: u32,
        dir: f64,
    },
    RaceFinish,
    RaceRecords,
    TvScreen {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screen: Option<TvScreenRect>,
    },
    TalkingObject,
    #[serde(other)]
    Unknown,
}

fn default_appliance() -> ApplianceKind {
    ApplianceKind::Coffee
}

impl Action {
    /// `isClickAction`: fires when a player walks up to it (everything but appliances and
    /// talking objects, which are used by standing there).
    pub fn is_click_action(&self) -> bool {
        !matches!(self, Action::Appliance { .. } | Action::TalkingObject | Action::Unknown)
    }
}

/// Walls as edges between cells (`WallEdges`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Walls {
    /// `(cols + 1) * rows`: the edge on the WEST side of cell (c, r) is `r * (cols + 1) + c`.
    #[serde(default)]
    pub vertical: Vec<bool>,
    /// `cols * (rows + 1)`: the edge on the NORTH side of cell (c, r) is `r * cols + c`.
    #[serde(default)]
    pub horizontal: Vec<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lattice_set: Option<Vec<usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lattice_color: Option<Vec<Option<i32>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lattice_piece: Option<Vec<Option<i32>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<WallFaces>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WallFaces {
    pub piece: Vec<Option<i32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<Vec<usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec<Option<i32>>>,
}

impl Walls {
    /// Is the crossing between two 4-adjacent cells walled off (`crossingBlocked`)?
    pub fn crossing_blocked(&self, cols: i32, fc: i32, fr: i32, tc: i32, tr: i32) -> bool {
        let (dc, dr) = (tc - fc, tr - fr);
        if dr == 0 && dc.abs() == 1 {
            let i = (fr * (cols + 1) + fc.max(tc)) as usize;
            return self.vertical.get(i).copied().unwrap_or(false);
        }
        if dc == 0 && dr.abs() == 1 {
            let i = (fr.max(tr) * cols + fc) as usize;
            return self.horizontal.get(i).copied().unwrap_or(false);
        }
        false
    }

    /// `wallOnNorthEdge`.
    pub fn on_north_edge(&self, cols: i32, col: i32, row: i32) -> bool {
        self.horizontal
            .get((row * cols + col) as usize)
            .copied()
            .unwrap_or(false)
    }

    /// Which wall edges meet at lattice point (c, r): N=1, E=2, S=4, W=8 (`latticeMask`).
    pub fn lattice_mask(&self, cols: i32, rows: i32, c: i32, r: i32) -> i32 {
        let v = |c: i32, r: i32| {
            self.vertical
                .get((r * (cols + 1) + c) as usize)
                .copied()
                .unwrap_or(false)
        };
        let h = |c: i32, r: i32| self.horizontal.get((r * cols + c) as usize).copied().unwrap_or(false);
        let mut mask = 0;
        if r > 0 && v(c, r - 1) {
            mask |= 1;
        }
        if c < cols && h(c, r) {
            mask |= 2;
        }
        if r < rows && v(c, r) {
            mask |= 4;
        }
        if c > 0 && h(c - 1, r) {
            mask |= 8;
        }
        mask
    }
}

/// One side a piece may be approached from (`approachSides`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    N,
    S,
    E,
    W,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedFurniture {
    #[serde(default)]
    pub uid: String,
    pub id: String,
    pub col: i32,
    pub row: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_sit_on: Option<bool>,
    /// A `Direction` number (0 down, 1 left, 2 right, 3 up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sit_facing: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pet_can_sit_on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_walk_over: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_tiles: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_state: Option<String>,
    /// The size the mapper resized the object to in Tiled, in px (0/absent = the art's own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approach_sides: Option<Vec<Side>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_offset: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flipped_horizontally: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flipped_vertically: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approach_through: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedDecal {
    pub id: String,
    pub col: i32,
    pub row: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occludes: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flipped_horizontally: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flipped_vertically: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flipped_diagonally: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedText {
    #[serde(default)]
    pub uid: String,
    pub x: f64,
    pub y: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedImage {
    #[serde(default)]
    pub uid: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub image_id: String,
    /// Path under `assets/tiled` (layout version 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flipped_horizontally: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flipped_vertically: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every map in the dev world's `pixel.db` (when there is one) deserializes and survives a
    /// round trip to the same JSON value — the fields are complete, and absent stays absent.
    #[test]
    fn stored_maps_round_trip() {
        let db = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tmp/data/pixel.db");
        let Ok(conn) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else {
            eprintln!("no dev database at {db}; skipped");
            return;
        };
        let mut stmt = conn.prepare("SELECT name, data FROM layouts").unwrap();
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .flatten()
            .collect();
        for (name, text) in rows {
            let original: serde_json::Value = serde_json::from_str(&text).unwrap();
            let layout: Layout = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            let back = serde_json::to_value(&layout).unwrap();
            let mut diffs = Vec::new();
            diff("", &normalize(original), &normalize(back), &mut diffs);
            assert!(
                diffs.is_empty(),
                "{name} changed in a round trip: {:?}",
                &diffs[..diffs.len().min(8)]
            );
        }
    }

    fn diff(path: &str, a: &serde_json::Value, b: &serde_json::Value, out: &mut Vec<String>) {
        use serde_json::Value::*;
        match (a, b) {
            (Object(x), Object(y)) => {
                for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                    match (x.get(k), y.get(k)) {
                        (Some(p), Some(q)) => diff(&format!("{path}.{k}"), p, q, out),
                        (p, q) => out.push(format!("{path}.{k}: {p:?} vs {q:?}")),
                    }
                }
            }
            (Array(x), Array(y)) if x.len() == y.len() => {
                for (i, (p, q)) in x.iter().zip(y).enumerate() {
                    diff(&format!("{path}[{i}]"), p, q, out);
                }
            }
            _ if a != b => out.push(format!("{path}: {a} vs {b}")),
            _ => {}
        }
    }

    /// Numbers compare by value (1 == 1.0), which is how JSON means them.
    fn normalize(v: serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Number(n) => serde_json::json!(n.as_f64().unwrap()),
            serde_json::Value::Array(a) => serde_json::Value::Array(a.into_iter().map(normalize).collect()),
            serde_json::Value::Object(o) => {
                serde_json::Value::Object(o.into_iter().map(|(k, v)| (k, normalize(v))).collect())
            }
            x => x,
        }
    }
}
