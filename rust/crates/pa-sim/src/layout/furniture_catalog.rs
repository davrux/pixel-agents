//! `shared/src/office/layout/furnitureCatalog.ts`: the behaviour half of the furniture catalog,
//! `entry_for` (a placement's own size and turn resolved in ONE place), and the instance-first
//! `resolve_*` rules. Behaviour is stated on the tile, never inferred.
//!
//! `pa_world::catalog` carries the art half (images and rects); it has no `onState`,
//! `petCanSitOn` or default Action, which the engine needs — hence this catalog, built from the
//! same tileset texts by the same rules as `server/src/core/assets/tiledFurniture.ts`.

use std::collections::HashMap;

use pa_world::layout::{Action, ApplianceKind, PlacedFurniture, TvScreenRect};
use serde::Deserialize;

use crate::constants::TILE_SIZE;
use crate::tile_orientation::{js_round, turn_facing, turned_extent};
use crate::types::Direction;

/// `FurnitureCatalogEntry` (plus the animation fields of `LoadedAssetData.catalog`). A false
/// flag and an absent one resolve identically (`item.x ?? entry.x ?? false`), so flags are plain.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub footprint_w: i32,
    pub footprint_h: i32,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub action: Option<Action>,
    #[serde(default)]
    pub can_sit_on: bool,
    #[serde(default, deserialize_with = "dir_opt")]
    pub sit_facing: Option<Direction>,
    #[serde(default)]
    pub pet_can_sit_on: bool,
    #[serde(default)]
    pub can_walk_over: bool,
    #[serde(default)]
    pub decal: bool,
    #[serde(default)]
    pub background_tiles: i32,
    #[serde(default)]
    pub on_state: Option<String>,
    #[serde(default)]
    pub animation_group: Option<String>,
    #[serde(default)]
    pub frame: Option<u32>,
    #[serde(default)]
    pub duration_ms: Option<u32>,
}

fn dir_opt<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Direction>, D::Error> {
    Ok(Option::<u8>::deserialize(d)?.map(Direction::from_u8))
}

const DEFAULT_ANIMATION_FRAME_MS: u32 = 200;

/// The engine's catalog (`buildDynamicCatalog`'s tables): id → entry (first wins), and the
/// animation groups in frame order.
#[derive(Clone, Debug, Default)]
pub struct FurnitureCatalog {
    by_id: HashMap<String, CatalogEntry>,
    groups: HashMap<String, Vec<(String, u32)>>,
    group_of: HashMap<String, String>,
}

impl FurnitureCatalog {
    /// `buildDynamicCatalog` over already-built entries (e.g. the TypeScript catalog's JSON).
    pub fn from_entries(entries: Vec<CatalogEntry>) -> FurnitureCatalog {
        let mut cat = FurnitureCatalog::default();
        let mut collect: HashMap<String, Vec<(u32, String, u32)>> = HashMap::new();
        for e in &entries {
            if let (Some(g), Some(f)) = (&e.animation_group, e.frame) {
                collect.entry(g.clone()).or_default().push((
                    f,
                    e.id.clone(),
                    e.duration_ms.unwrap_or(DEFAULT_ANIMATION_FRAME_MS),
                ));
            }
        }
        for (g, mut frames) in collect {
            // A stable sort by frame, like Array.prototype.sort.
            frames.sort_by_key(|f| f.0);
            for (_, id, _) in &frames {
                cat.group_of.entry(id.clone()).or_insert_with(|| g.clone());
            }
            cat.groups
                .insert(g, frames.into_iter().map(|(_, id, d)| (id, d)).collect());
        }
        for e in entries {
            cat.by_id.entry(e.id.clone()).or_insert(e);
        }
        cat
    }

    /// Parse the tileset JSON texts (`(file name, text)`), in the server's order — sorted by file
    /// name, furniture and decal tilesets only — exactly as `loadFurnitureTilesets` +
    /// `parseFurnitureTileset` do. Returns the warnings for tilesets that did not parse.
    pub fn from_tilesets(tilesets: &[(String, String)]) -> (FurnitureCatalog, Vec<String>) {
        let mut files: Vec<&(String, String)> = tilesets.iter().filter(|(f, _)| f.ends_with(".tsj")).collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let mut entries = Vec::new();
        let mut warnings = Vec::new();
        for (file, text) in files {
            match serde_json::from_str::<TilesetJson>(text) {
                Ok(ts) => {
                    let classes = |c: &str| ts.tiles.iter().any(|t| t.class.as_deref() == Some(c));
                    if classes("FurnitureTile") || classes("DecalTile") {
                        parse_furniture_tileset(&ts, &mut entries);
                    }
                }
                Err(e) => warnings.push(format!("{file}: {e}")),
            }
        }
        (FurnitureCatalog::from_entries(entries), warnings)
    }

    /// `getCatalogEntry`.
    pub fn get(&self, id: &str) -> Option<&CatalogEntry> {
        self.by_id.get(id)
    }

    /// `catalogSize`.
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn entries(&self) -> impl Iterator<Item = &CatalogEntry> {
        self.by_id.values()
    }

    /// The frames of the animation group `id` belongs to.
    pub fn animation_frames(&self, id: &str) -> Option<&[(String, u32)]> {
        self.group_of
            .get(id)
            .and_then(|g| self.groups.get(g))
            .map(Vec::as_slice)
    }

    /// `animationFrameAt`: which frame of `id`'s group shows at `elapsed_ms` — the CLIENT's
    /// question (a frame is presentation timing); here for parity.
    pub fn animation_frame_at(&self, id: &str, elapsed_ms: f64) -> Option<&str> {
        let frames = self.animation_frames(id)?;
        let first = frames.first()?;
        let total: f64 = frames.iter().map(|f| f.1 as f64).sum();
        if total <= 0.0 {
            return Some(&first.0);
        }
        let mut t = elapsed_ms % total;
        for f in frames {
            if t < f.1 as f64 {
                return Some(&f.0);
            }
            t -= f.1 as f64;
        }
        frames.last().map(|f| f.0.as_str())
    }
}

/// `entryFor`'s answer: the shared entry plus the box this placement occupies. Copy, no allocation
/// — the TypeScript memo existed only to avoid rebuilding an object per call.
#[derive(Clone, Copy, Debug)]
pub struct Resolved<'a> {
    pub base: &'a CatalogEntry,
    pub width: f64,
    pub height: f64,
    pub footprint_w: i32,
    pub footprint_h: i32,
    /// Background rows, scaled with the art (floored, so doubt goes to solid).
    pub background_tiles: i32,
}

/// `entryFor`: a resized or turned placement's own footprint — drawn size, cells, air rows. A
/// quarter turn swaps the sides; any other angle occupies the rectangle around the turned art.
pub fn entry_for<'a>(cat: &'a FurnitureCatalog, item: &PlacedFurniture) -> Option<Resolved<'a>> {
    let entry = cat.get(&item.id)?;
    let placed_w = item.width.filter(|w| *w != 0.0 && !w.is_nan()).unwrap_or(entry.width);
    let placed_h = item.height.filter(|h| *h != 0.0 && !h.is_nan()).unwrap_or(entry.height);
    let (width, height) = turned_extent(placed_w, placed_h, item.angle);
    if width == entry.width && height == entry.height {
        return Some(Resolved {
            base: entry,
            width,
            height,
            footprint_w: entry.footprint_w,
            footprint_h: entry.footprint_h,
            background_tiles: entry.background_tiles,
        });
    }
    let footprint_h = 1.max((height / TILE_SIZE as f64).ceil() as i32);
    let background_tiles = if entry.background_tiles != 0 {
        footprint_h.min((entry.background_tiles as f64 * (height / entry.height)).floor() as i32)
    } else {
        0
    };
    Some(Resolved {
        base: entry,
        width,
        height,
        footprint_w: 1.max((width / TILE_SIZE as f64).ceil() as i32),
        footprint_h,
        background_tiles,
    })
}

/// `effectiveAction`: the placement's own Action, else the type's.
pub fn effective_action<'a>(item: &'a PlacedFurniture, entry: Option<&Resolved<'a>>) -> Option<&'a Action> {
    item.action
        .as_ref()
        .or_else(|| entry.and_then(|e| e.base.action.as_ref()))
}

/// `isClickAction`: fired by walking up to it. Appliances and talking objects are used by
/// standing there or by the clock; race markers are asked by the kart, sixty times a second.
pub fn is_click_action(action: Option<&Action>) -> bool {
    match action {
        None => false,
        Some(a) => !matches!(
            a,
            Action::RaceGate { .. }
                | Action::RaceStart { .. }
                | Action::Appliance { .. }
                | Action::TalkingObject
                | Action::Unknown
        ),
    }
}

/// `resolveCanSitOn`.
pub fn resolve_can_sit_on(item: &PlacedFurniture, entry: Option<&Resolved>) -> bool {
    item.can_sit_on
        .unwrap_or_else(|| entry.is_some_and(|e| e.base.can_sit_on))
}

/// `resolveSitFacing`: a placement's own value is in WORLD terms and is not turned; the tile's
/// baked default is in the art's frame, so it is mirrored and then turned.
pub fn resolve_sit_facing(item: &PlacedFurniture, entry: Option<&Resolved>) -> Direction {
    if let Some(f) = item.sit_facing {
        return Direction::from_u8(f);
    }
    let base = entry.and_then(|e| e.base.sit_facing).unwrap_or(Direction::Up);
    turn_facing(
        mirror_facing(
            base,
            item.flipped_horizontally.unwrap_or(false),
            item.flipped_vertically.unwrap_or(false),
        ),
        item.angle,
    )
}

/// `resolvePetCanSitOn`.
pub fn resolve_pet_can_sit_on(item: &PlacedFurniture, entry: Option<&Resolved>) -> bool {
    item.pet_can_sit_on
        .unwrap_or_else(|| entry.is_some_and(|e| e.base.pet_can_sit_on))
}

/// `resolveCanWalkOver`.
pub fn resolve_can_walk_over(item: &PlacedFurniture, entry: Option<&Resolved>) -> bool {
    item.can_walk_over
        .unwrap_or_else(|| entry.is_some_and(|e| e.base.can_walk_over))
}

/// `resolveBackgroundTiles` — note the ENTRY's value is the resolved (scaled) one.
pub fn resolve_background_tiles(item: &PlacedFurniture, entry: Option<&Resolved>) -> i32 {
    item.background_tiles
        .unwrap_or_else(|| entry.map_or(0, |e| e.background_tiles))
}

fn mirror_facing(mut dir: Direction, h: bool, v: bool) -> Direction {
    if h {
        dir = match dir {
            Direction::Left => Direction::Right,
            Direction::Right => Direction::Left,
            d => d,
        };
    }
    if v {
        dir = match dir {
            Direction::Up => Direction::Down,
            Direction::Down => Direction::Up,
            d => d,
        };
    }
    dir
}

/// `resolveOnState`: the id this placement turns into when switched on — itself if it has no pair.
pub fn resolve_on_state<'a>(item: &'a PlacedFurniture, entry: Option<&Resolved<'a>>) -> &'a str {
    let on = item
        .on_state
        .as_deref()
        .or_else(|| entry.and_then(|e| e.base.on_state.as_deref()));
    match on {
        Some(s) if !s.is_empty() && s != item.id => s,
        _ => &item.id,
    }
}

// ── Tileset parsing (server/src/core/assets/tiledFurniture.ts) ─────────────────────────────

#[derive(Deserialize)]
struct TilesetJson {
    #[serde(default)]
    tiles: Vec<TileJson>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    columns: Option<u32>,
    #[serde(default)]
    tilewidth: Option<f64>,
    #[serde(default)]
    tileheight: Option<f64>,
}

#[derive(Deserialize)]
struct TileJson {
    id: u32,
    #[serde(default, rename = "type")]
    class: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    imagewidth: Option<f64>,
    #[serde(default)]
    imageheight: Option<f64>,
    #[serde(default)]
    properties: Vec<PropJson>,
    #[serde(default)]
    animation: Option<Vec<FrameJson>>,
}

#[derive(Deserialize)]
struct PropJson {
    name: String,
    value: serde_json::Value,
}

#[derive(Deserialize)]
struct FrameJson {
    tileid: u32,
    duration: u32,
}

type Props<'a> = HashMap<&'a str, &'a serde_json::Value>;

fn props_of(tile: &TileJson) -> Props<'_> {
    tile.properties.iter().map(|p| (p.name.as_str(), &p.value)).collect()
}

fn footprint_of(px: f64) -> i32 {
    (js_round(px / TILE_SIZE as f64) as i32).clamp(1, 16)
}

fn parse_furniture_tileset(ts: &TilesetJson, out: &mut Vec<CatalogEntry>) {
    let by_id: HashMap<u32, &TileJson> = ts.tiles.iter().map(|t| (t.id, t)).collect();
    let frame_components: std::collections::HashSet<u32> = ts
        .tiles
        .iter()
        .flat_map(|t| t.animation.iter().flatten().map(|f| f.tileid))
        .collect();
    for tile in &ts.tiles {
        if tile.animation.is_none() && frame_components.contains(&tile.id) {
            continue;
        }
        let props = props_of(tile);
        let Some(id) = props.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Some(anim) = tile.animation.as_ref().filter(|a| !a.is_empty()) {
            for (frame, fr) in anim.iter().enumerate() {
                let Some(frame_tile) = by_id.get(&fr.tileid) else {
                    continue;
                };
                let fprops = props_of(frame_tile);
                let Some(frame_id) = fprops.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let Some(size) = source_size(ts, frame_tile) else {
                    continue;
                };
                out.push(build_asset(
                    size,
                    frame_tile.class.as_deref(),
                    &fprops,
                    frame_id,
                    Some((format!("{id}__anim"), frame as u32, fr.duration)),
                ));
            }
            continue;
        }
        let Some(size) = source_size(ts, tile) else { continue };
        out.push(build_asset(size, tile.class.as_deref(), &props, id, None));
    }
}

/// `sourceOf`'s size: the tile's own image, or a cell of the grid sheet.
fn source_size(ts: &TilesetJson, tile: &TileJson) -> Option<(f64, f64)> {
    if tile.image.is_some() {
        return Some((tile.imagewidth.unwrap_or(0.0), tile.imageheight.unwrap_or(0.0)));
    }
    if ts.image.is_none() || ts.columns.unwrap_or(0) == 0 {
        return None;
    }
    Some((
        ts.tilewidth.unwrap_or(TILE_SIZE as f64),
        ts.tileheight.unwrap_or(TILE_SIZE as f64),
    ))
}

fn sit_facing_from_letter(v: Option<&&serde_json::Value>) -> Option<Direction> {
    match v.and_then(|v| v.as_str()) {
        Some("N") => Some(Direction::Up),
        Some("E") => Some(Direction::Right),
        Some("S") => Some(Direction::Down),
        Some("W") => Some(Direction::Left),
        _ => None,
    }
}

fn build_asset(
    (width, height): (f64, f64),
    class: Option<&str>,
    props: &Props,
    id: &str,
    anim: Option<(String, u32, u32)>,
) -> CatalogEntry {
    let label = props
        .get("label")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(id)
        .to_owned();
    let decal = class == Some("DecalTile");
    let flag = |k: &str| !decal && props.get(k).and_then(|v| v.as_bool()) == Some(true);
    let (group, frame, duration) = match anim {
        Some((g, f, d)) => (Some(g), Some(f), Some(d)),
        None => (None, None, None),
    };
    CatalogEntry {
        id: id.to_owned(),
        label,
        footprint_w: footprint_of(width),
        footprint_h: footprint_of(height),
        width,
        height,
        action: action_from_props(props, "action"),
        can_sit_on: flag("canSitOn"),
        sit_facing: if decal {
            None
        } else {
            sit_facing_from_letter(props.get("sitFacing"))
        },
        pet_can_sit_on: flag("petCanSitOn"),
        can_walk_over: flag("canWalkOver"),
        decal,
        background_tiles: if decal {
            0
        } else {
            props
                .get("backgroundTiles")
                .and_then(|v| v.as_f64())
                .filter(|n| *n > 0.0)
                .map_or(0, |n| n as i32)
        },
        on_state: if decal {
            None
        } else {
            props
                .get("onState")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        },
        animation_group: group,
        frame,
        duration_ms: duration,
    }
}

/// `cleanName`: whitespace runs collapsed, trimmed, capped at `max` UTF-16 units.
pub fn clean_name(input: &str, max: usize) -> String {
    let collapsed = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    let mut units = 0;
    for c in collapsed.chars() {
        let n = c.len_utf16();
        if units + n > max {
            break; // never half a surrogate pair
        }
        units += n;
        out.push(c);
    }
    out
}

fn js_number_value(v: Option<&&serde_json::Value>) -> f64 {
    match v {
        Some(serde_json::Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(serde_json::Value::String(s)) => crate::protocol::js_number(s),
        Some(serde_json::Value::Bool(b)) => f64::from(u8::from(*b)),
        _ => f64::NAN,
    }
}

/// `actionFromProps` (`server/src/tiled/actionProps.ts`): the Action a property bag states.
pub fn action_from_props(props: &Props, prefix: &str) -> Option<Action> {
    let get = |k: &str| props.get(format!("{prefix}{k}").as_str()).copied();
    let kind = get("Kind")?.as_str()?;
    let int0 = |v: Option<&serde_json::Value>| {
        let n = js_number_value(v.as_ref());
        if n.is_nan() || n == 0.0 { 0.0 } else { n.floor() }
    };
    Some(match kind {
        "meetingRoom" => {
            let name = props
                .get("meetingRoomName")
                .and_then(|v| v.as_str())
                .map(|s| clean_name(s, 32))
                .unwrap_or_default();
            Action::MeetingRoom {
                video: get("Video") == Some(&serde_json::Value::Bool(true)),
                meeting_room_name: (!name.is_empty()).then_some(name),
            }
        }
        "meetingManager" => Action::MeetingManager,
        "arcade" => Action::Arcade,
        "timeClock" => Action::TimeClock,
        "petScores" => Action::PetScores,
        "portal" => Action::Portal,
        "toggle" => Action::Toggle,
        "spawnPoint" => Action::SpawnPoint,
        "talkingObject" => Action::TalkingObject,
        "raceGate" => Action::RaceGate {
            gate: int0(get("Gate")).max(0.0) as u32,
        },
        "raceFinish" => Action::RaceFinish,
        "raceRecords" => Action::RaceRecords,
        "raceStart" => Action::RaceStart {
            slot: int0(get("Slot")).max(0.0) as u32,
            dir: if get("Dir").is_none() { -1.0 } else { int0(get("Dir")) },
        },
        "tvScreen" => Action::TvScreen {
            screen: match get("Screen") {
                Some(serde_json::Value::String(s)) => crate::tv_screen::parse_tv_screen_rect(s),
                Some(serde_json::Value::Object(o)) => {
                    let n = |k: &str| o.get(k).and_then(|v| v.as_f64());
                    match (n("x"), n("y"), n("w"), n("h")) {
                        (Some(x), Some(y), Some(w), Some(h))
                            if [x, y, w, h]
                                .iter()
                                .all(|v| v.fract() == 0.0 && *v >= 0.0 && *v <= 4096.0)
                                && w >= 1.0
                                && h >= 1.0 =>
                        {
                            Some(TvScreenRect { x, y, w, h })
                        }
                        _ => None,
                    }
                }
                _ => None,
            },
        },
        "iframe" => Action::Iframe {
            url: get("Url").and_then(|v| v.as_str()).unwrap_or("").to_owned(),
        },
        "appliance" => Action::Appliance {
            pose: match get("Pose").and_then(|v| v.as_str()) {
                Some("drink") => ApplianceKind::Drink,
                Some("pet_feed") => ApplianceKind::PetFeed,
                _ => ApplianceKind::Coffee,
            },
        },
        _ => return None,
    })
}
