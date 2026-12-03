//! Tiled `.tmj` → [`Layout`] — port of `server/src/tiled/mapBridge.ts`.
//!
//! One-way by design: Tiled is where a zone is authored, the layout is what the engine runs, and
//! nothing travels back. So nothing in a `.tmj` has to be producible by us, only readable — the
//! importer derives (zOffset from object list order, a fresh uid per import) and refuses what the
//! engine cannot honour, saying so in `notices`.
//!
//! Classification is by NATURE, never by layer name: tile layers by their `class`
//! (GroundLayer, WallLatticeLayer, WallFaceLayer, CollisionLayer, DecalLayer, SurfaceLayer),
//! objects by Tiled's own `text` field, a custom `type`, or the class of the tile their gid
//! resolves to — a sprite dragged straight from the Tilesets panel has a gid and nothing else.

use std::collections::{BTreeMap, HashMap, HashSet};

use pa_world::catalog::{Catalog, Entry};
use pa_world::layout::{
    Action, Layout, PlacedDecal, PlacedFurniture, PlacedImage, PlacedText, Side, SurfaceKind, WallFaces, Walls,
};
use serde_json::{Map, Value};

use crate::action_props::{action_from_props, prop_bag};
use crate::decal_props::DECAL_LAYER_OCCLUDES;
use crate::furniture_props::apply_furniture_behaviour_from_object;
use crate::js;
use crate::shared::{
    ORIENT_D, ORIENT_H, ORIENT_V, TILE_SIZE, TILED_SHEET_COLUMNS, WALL_BITMASK_COUNT, h_index, is_surface_kind,
    lattice_index, quarter_turns_of, v_index,
};
use crate::tiled_registry::{DECAL_TILE_CLASS, RegistryTileset, TiledRegistry, resolve_from_tmj_tilesets};

/// Tiled's gid flip bits. Subtraction rather than masking, as there: the JS original avoided
/// `&` because it coerces to a signed Int32, and keeping the same arithmetic keeps the same
/// answers for out-of-range input.
const TILED_FLIP_H: f64 = 2147483648.0;
const TILED_FLIP_V: f64 = 1073741824.0;
/// The third bit: the axes swap, which with H/V spans all eight orientations.
const TILED_FLIP_D: f64 = 536870912.0;

/// Tile properties meaning "this item does something", checked when furniture art is painted
/// onto a decal layer — where doing something is exactly what it stops being able to do.
const DECLARED_BEHAVIOUR: [&str; 4] = ["canSitOn", "petCanSitOn", "onState", "actionKind"];

/// A picture a map draws (`TmjImportResult.images`): where its file belongs under
/// `assets/tiled`, plus its bytes when they could be read — the caller writes any file the server
/// lacks (see `zone_import::write_missing_images`).
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedImage {
    pub image_id: String,
    pub label: String,
    pub src: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmjImportResult {
    pub layout: Layout,
    pub images: Vec<ImportedImage>,
    /// The map's own `mapName` property, if set.
    pub map_name: Option<String>,
    /// Everything the import complained about, in the order noticed; empty on a clean map. The
    /// push returns these, because the server console is not where a mapper is looking.
    pub notices: Vec<String>,
}

/// `generateUid`: `imported_` plus eight base-36 digits. Engine plumbing only (station claims,
/// on/off state), so fresh per import and never read from the map.
pub fn generate_uid() -> String {
    use rand::Rng;
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut rng = rand::rng();
    let tail: String = (0..8).map(|_| DIGITS[rng.random_range(0..36)] as char).collect();
    format!("imported_{tail}")
}

/// `turnedTopLeftPx`: the top-left of a tile object's box after Tiled turned it.
///
/// Tiled rotates "clockwise around (x, y)", and for a tile object that is the BOTTOM-left of the
/// unrotated box — so a quarter turn swings the box around that corner rather than spinning it in
/// place:
///
/// ```text
///   0°    above the pivot        → (x,     y − h)   w × h
///   90°   swings right and down  → (x,     y    )   h × w
///   180°  hangs left and down    → (x − w, y    )   w × h
///   270°  swings left and up     → (x − h, y − w)   h × w
/// ```
///
/// `w`/`h` are the object's own DRAWN size, never the catalog's footprint.
pub fn turned_top_left_px(x: f64, y: f64, w: f64, h: f64, angle: f64) -> (f64, f64) {
    let rad = ((angle % 360.0) * std::f64::consts::PI) / 180.0;
    let (sin, cos) = (rad.sin(), rad.cos());
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    for (dx, dy) in [(0.0, -h), (w, -h), (w, 0.0), (0.0, 0.0)] {
        // Clockwise on screen (y grows downwards).
        let rx = dx * cos - dy * sin;
        let ry = dx * sin + dy * cos;
        if rx < min_x {
            min_x = rx;
        }
        if ry < min_y {
            min_y = ry;
        }
    }
    // Snapped for the quarter turns, whose trig is 0 or ±1 only up to 6e-17 — a hair below a cell
    // boundary rounds the piece a whole cell the wrong way.
    let snap = |n: f64| {
        if (n - js::round(n)).abs() < 1e-6 {
            js::round(n)
        } else {
            n
        }
    };
    (snap(x + min_x), snap(y + min_y))
}

/// `tiledColorToRgbHex`: Tiled writes `#rrggbb` or `#aarrggbb` (alpha FIRST); a label colour is
/// opaque, so the alpha pair is stripped.
fn tiled_color_to_rgb_hex(color: &str) -> Option<String> {
    let hex = color.strip_prefix('#').unwrap_or(color);
    let is_hex = hex.bytes().all(|b| b.is_ascii_hexdigit());
    match hex.len() {
        6 if is_hex => Some(format!("#{hex}")),
        8 if is_hex => Some(format!("#{}", &hex[2..])),
        _ => None,
    }
}

/// `rowAndSwatchFromLocalId`: undo the floor/wall bake's sheet layout — column 0 is Natural
/// (`None`), column 1+i the palette's swatch i; the row is the pattern or wall piece. The column
/// count is the tileset's OWN (sets differ: 65 for a palette bake, 1 for a natural-only one).
fn row_and_swatch(local_id: u32, tileset_columns: u32) -> (i32, Option<i32>) {
    let columns = if tileset_columns > 0 {
        tileset_columns
    } else {
        TILED_SHEET_COLUMNS
    };
    let row = (local_id / columns) as i32;
    let col = local_id % columns;
    (row, if col == 0 { None } else { Some(col as i32 - 1) })
}

/// `warnOnce`: one notice per distinct message — a mistake is usually made once and repeated
/// across thousands of cells.
fn warn_once(seen: &mut HashSet<String>, message: String, sink: &mut Vec<String>) {
    if seen.insert(message.clone()) {
        sink.push(message);
    }
}

/// `groundFits`: a ground cell is drawn into exactly one map cell, so bigger tiles would overflow
/// their neighbours. 0 (unstated) counts as fitting.
fn ground_fits(tileset: &RegistryTileset, seen: &mut HashSet<String>, sink: &mut Vec<String>) -> bool {
    let w = if tileset.tile_width == 0 {
        16
    } else {
        tileset.tile_width
    };
    let h = if tileset.tile_height == 0 {
        16
    } else {
        tileset.tile_height
    };
    if w == 16 && h == 16 {
        return true;
    }
    warn_once(
        seen,
        format!(
            "ground tile from \"{}\": tiles are {w}×{h}, but a ground cell is 16×16 — paint it on a DecalLayer instead",
            tileset.file
        ),
        sink,
    );
    false
}

/// `setIndexInto`: this tileset's index in the table being built, appended on first use — so a
/// layout names exactly the sets it uses, in the order met.
fn set_index_into(table: &mut Vec<String>, file: &str) -> usize {
    let name = file.strip_suffix(".tsj").unwrap_or(file);
    if let Some(i) = table.iter().position(|n| n == name) {
        return i;
    }
    table.push(name.to_owned());
    table.len() - 1
}

/// `imageIdFromPath`: `png/src/images/foo.png` → `foo`, sanitised to the shape of an asset key
/// (one `_` per UTF-16 unit replaced, as the JS regex does).
fn image_id_from_path(image: Option<&str>) -> String {
    let Some(image) = image.filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let base = image.rsplit('/').next().unwrap_or("");
    let stem = match base.rfind('.') {
        Some(i) if i + 1 < base.len() && base[i + 1..].bytes().all(|b| b.is_ascii_alphanumeric()) => &base[..i],
        _ => base,
    };
    let mut out = String::with_capacity(stem.len());
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('_', c.len_utf16()));
        }
    }
    out
}

fn base_gid(gid: Option<&Value>) -> f64 {
    let mut raw = js::number_or_zero(gid);
    for bit in [TILED_FLIP_H, TILED_FLIP_V, TILED_FLIP_D] {
        if raw >= bit {
            raw -= bit;
        }
    }
    raw
}

/// The gid's three flip bits as the mask a ground cell stores.
fn orient_bits(gid: Option<&Value>) -> u8 {
    let mut raw = js::number_or_zero(gid);
    let mut bits = 0;
    if raw >= TILED_FLIP_H {
        raw -= TILED_FLIP_H;
        bits |= ORIENT_H;
    }
    if raw >= TILED_FLIP_V {
        raw -= TILED_FLIP_V;
        bits |= ORIENT_V;
    }
    if raw >= TILED_FLIP_D {
        bits |= ORIENT_D;
    }
    bits
}

/// The H and V flips of an object or decal gid.
fn hv_flips(raw_gid: f64) -> (bool, bool, f64) {
    let mut bits = raw_gid;
    let h = bits >= TILED_FLIP_H;
    if h {
        bits -= TILED_FLIP_H;
    }
    let v = bits >= TILED_FLIP_V;
    if v {
        bits -= TILED_FLIP_V;
    }
    (h, v, bits)
}

fn layer_data(layer: Option<&Value>) -> &[Value] {
    layer
        .and_then(|l| l.get("data"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// `importTmjToLayout` with fresh random uids.
pub fn import_tmj_to_layout(
    tmj: &Value,
    registry: &TiledRegistry,
    catalog: &Catalog,
    read_image_file: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> TmjImportResult {
    import_tmj_to_layout_with(tmj, registry, catalog, read_image_file, &mut generate_uid)
}

/// `importTmjToLayout`, with the uid source injected (tests make it deterministic).
///
/// The catalog is the one built from the tilesets (`Catalog::from_tilesets`); it answers the
/// sizes and the seat/air-row defaults a placement is checked against.
pub fn import_tmj_to_layout_with(
    tmj: &Value,
    registry: &TiledRegistry,
    catalog: &Catalog,
    read_image_file: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    uid: &mut dyn FnMut() -> String,
) -> TmjImportResult {
    let mut notices: Vec<String> = Vec::new();
    // A size that is not a whole positive number is the push route's refusal (`mapSizeRefusal`);
    // here it is only kept from making negative arrays.
    let cols_f = js::number(tmj.get("width"));
    let rows_f = js::number(tmj.get("height"));
    let cols = if cols_f.is_finite() { cols_f.max(0.0) as i32 } else { 0 };
    let rows = if rows_f.is_finite() { rows_f.max(0.0) as i32 } else { 0 };
    let cells = (cols * rows) as usize;
    let layers: &[Value] = tmj
        .get("layers")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let map_props = prop_bag(tmj.get("properties"));
    let map_name = map_props
        .get("mapName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    // Laps mean something only together with gates; the number alone claims nothing.
    let laps_n = js::number(map_props.get("laps"));
    let laps = laps_n.is_finite().then(|| laps_n.floor().max(1.0) as u32);

    let tmj_tilesets: &[Value] = tmj
        .get("tilesets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let resolver = resolve_from_tmj_tilesets(registry, tmj_tilesets);
    let resolve = |gid: f64| resolver.resolve(gid);

    let by_class = |class: &str| layers.iter().find(|l| str_field(l, "class") == Some(class));
    let ground = layer_data(by_class("GroundLayer"));
    let collision = layer_data(by_class("CollisionLayer"));
    let wall_lattice = layer_data(by_class("WallLatticeLayer"));
    let wall_face = layer_data(by_class("WallFaceLayer"));

    let all_objects: Vec<&Value> = layers
        .iter()
        .filter(|l| str_field(l, "type") == Some("objectgroup"))
        .flat_map(|l| l.get("objects").and_then(Value::as_array).into_iter().flatten())
        .collect();
    let gid_class_is = |o: &Value, class: &str| {
        let gid = base_gid(o.get("gid"));
        gid > 0.0
            && resolve(gid)
                .and_then(|r| r.class().map(|c| c == class))
                .unwrap_or(false)
    };
    // Tiled's own `text` field wins outright over a stale `type` a copy-pasted object dragged
    // along — confirmed on a live map that double-imported such an object as image AND label.
    let is_text = |o: &Value| o.get("text").is_some();
    let furniture_objects: Vec<&Value> = all_objects
        .iter()
        .copied()
        .filter(|o| {
            !is_text(o) && (str_field(o, "type") == Some("FurnitureObject") || gid_class_is(o, "FurnitureTile"))
        })
        .collect();
    let action_objects: Vec<&Value> = all_objects
        .iter()
        .copied()
        .filter(|o| !is_text(o) && str_field(o, "type") == Some("ActionArea"))
        .collect();
    let text_objects: Vec<&Value> = all_objects.iter().copied().filter(|o| is_text(o)).collect();
    let image_objects: Vec<&Value> = all_objects
        .iter()
        .copied()
        .filter(|o| !is_text(o) && (str_field(o, "type") == Some("Image") || gid_class_is(o, "ImageTile")))
        .collect();

    // ── Ground ──
    let mut tiles: Vec<i32> = Vec::with_capacity(cells);
    let mut tile_floor_set: Vec<usize> = Vec::with_capacity(cells);
    let mut tile_flip: Vec<u8> = Vec::with_capacity(cells);
    let mut tile_blocked: Vec<bool> = Vec::with_capacity(cells);
    let mut floor_sets: Vec<String> = Vec::new();
    let mut wall_sets: Vec<String> = Vec::new();
    let mut ground_warnings = HashSet::new();
    for i in 0..cells {
        // Through base_gid like every gid read: a flipped tile is still that tile (without it, a
        // mirrored floor tile resolved to nothing and the cell silently became VOID). The bits are
        // kept as the cell's orientation; only the renderer reads them.
        let resolved = resolve(base_gid(ground.get(i)));
        // ANY grid tileset can be ground — the LAYER is the whole statement.
        match resolved {
            Some(r) if r.tileset.columns > 0 && ground_fits(r.tileset, &mut ground_warnings, &mut notices) => {
                tiles.push(r.local_id as i32);
                tile_floor_set.push(set_index_into(&mut floor_sets, &r.tileset.file));
                // Safe to keep all three bits: ground_fits established one square cell.
                tile_flip.push(orient_bits(ground.get(i)));
            }
            _ => {
                if let Some(r) = resolved.filter(|r| r.tileset.columns == 0) {
                    warn_once(
                        &mut ground_warnings,
                        format!(
                            "ground tile from \"{}\": a collection-of-images tileset cannot be ground (it has no grid) — paint it on a DecalLayer instead",
                            r.tileset.file
                        ),
                        &mut notices,
                    );
                }
                tiles.push(pa_world::VOID);
                tile_floor_set.push(0);
                tile_flip.push(0);
            }
        }
        // `!!v && v !== 0`: any truthy value, which already excludes the number 0.
        tile_blocked.push(js::truthy(collision.get(i)));
    }

    // ── Walls ──
    // A painted lattice piece's bitmask IS the statement about which of the four edges at that
    // point are wall; the union across points lets two neighbours that disagree both get their
    // way. Pieces past the bitmask range are north-wall FACES: decoration that sets no edge.
    let walls = {
        let lattice = ((cols + 1) * (rows + 1)) as usize;
        let mut w = Walls {
            vertical: vec![false; ((cols + 1) * rows) as usize],
            horizontal: vec![false; (cols * (rows + 1)) as usize],
            ..Walls::default()
        };
        let mut lattice_set = vec![0usize; lattice];
        let mut lattice_color: Vec<Option<i32>> = vec![None; lattice];
        let mut lattice_piece: Vec<Option<i32>> = vec![None; lattice];
        for r in 0..rows {
            for c in 0..cols {
                // A mirrored wall piece used to match no tileset range and simply vanish.
                let Some(res) = resolve(base_gid(wall_lattice.get((r * cols + c) as usize))) else {
                    continue;
                };
                // A grid is required: a piece is a ROW of a sheet.
                if res.tileset.columns == 0 {
                    continue;
                }
                let (piece, swatch) = row_and_swatch(res.local_id, res.tileset.columns);
                let li = lattice_index(cols, c, r);
                lattice_set[li] = set_index_into(&mut wall_sets, &res.tileset.file);
                lattice_color[li] = swatch;
                // EVERY piece is recorded, not just faces: re-deriving them from the edges
                // overshoots by one stub past each end of a run.
                lattice_piece[li] = Some(piece);
                if piece >= WALL_BITMASK_COUNT as i32 {
                    continue; // a face asserts no edges
                }
                if piece & 1 != 0 && r > 0 {
                    w.vertical[v_index(cols, c, r - 1)] = true; // N
                }
                if piece & 2 != 0 {
                    w.horizontal[h_index(cols, c, r)] = true; // E
                }
                if piece & 4 != 0 && r < rows {
                    w.vertical[v_index(cols, c, r)] = true; // S
                }
                if piece & 8 != 0 && c > 0 {
                    w.horizontal[h_index(cols, c - 1, r)] = true; // W
                }
            }
        }
        // Faces are read per cell off their own un-offset layer.
        let mut face_piece: Vec<Option<i32>> = vec![None; cells];
        let mut face_set = vec![0usize; cells];
        let mut face_color: Vec<Option<i32>> = vec![None; cells];
        let mut any_face = false;
        for i in 0..cells {
            let Some(res) = resolve(base_gid(wall_face.get(i))) else {
                continue;
            };
            if res.tileset.columns == 0 {
                continue;
            }
            let (piece, swatch) = row_and_swatch(res.local_id, res.tileset.columns);
            face_piece[i] = Some(piece);
            face_set[i] = set_index_into(&mut wall_sets, &res.tileset.file);
            face_color[i] = swatch;
            any_face = true;
        }
        w.lattice_set = Some(lattice_set);
        w.lattice_color = Some(lattice_color);
        w.lattice_piece = Some(lattice_piece);
        if any_face {
            w.faces = Some(WallFaces {
                piece: face_piece,
                set: Some(face_set),
                color: Some(face_color),
            });
        }
        w
    };

    // ── Furniture ──
    let mut turn_warnings = HashSet::new();
    let mut furniture: Vec<PlacedFurniture> = Vec::with_capacity(furniture_objects.len());
    for (idx, obj) in furniture_objects.iter().enumerate() {
        let props = prop_bag(obj.get("properties"));
        // Identity comes from the GID — the tile whose sprite you can see — and an `id` property
        // only when there is no gid at all. With the property winning, a hand-edited `id`
        // repointed the placement while the canvas showed the old sprite.
        let raw_gid = js::number_or_zero(obj.get("gid"));
        let resolved_tile = if raw_gid > 0.0 {
            resolve(base_gid(obj.get("gid")))
        } else {
            None
        };
        let tile_id = resolved_tile.and_then(|r| r.prop_str("id")).unwrap_or("");
        let prop_id = props.get("id").and_then(Value::as_str);
        let id = if !tile_id.is_empty() {
            tile_id
        } else {
            prop_id.unwrap_or("")
        }
        .to_owned();
        if let Some(pid) = prop_id.filter(|p| !tile_id.is_empty() && !p.is_empty() && *p != tile_id) {
            warn_once(
                &mut turn_warnings,
                format!(
                    "furniture object at {},{} carries id \"{pid}\" but its tile is \"{tile_id}\" — the tile wins; delete the stale property",
                    js::to_string(obj.get("x")),
                    js::to_string(obj.get("y"))
                ),
                &mut notices,
            );
        }
        let entry: Option<&Entry> = catalog.entry(&id);
        let has_gid = raw_gid > 0.0;
        // The size Tiled shows, stored only when it differs from the art.
        let obj_w = js::round(js::number_or_zero(obj.get("width")));
        let obj_h = js::round(js::number_or_zero(obj.get("height")));
        let sized = entry.is_some_and(|e| obj_w > 0.0 && obj_h > 0.0 && (obj_w != e.width || obj_h != e.height));
        let drawn_h = if sized {
            obj_h
        } else {
            entry.map_or(TILE_SIZE, |e| e.height)
        };
        let drawn_w = if sized {
            obj_w
        } else {
            entry.map_or(TILE_SIZE, |e| e.width)
        };
        let can_sit = entry.is_some_and(|e| e.can_sit_on);
        let air_rows = entry.map_or(0, |e| e.background_tiles);
        // A quarter turn keeps everything (sides, seats, facing swap with it). Any OTHER angle is
        // drawn as Tiled shows it and occupies the enclosing rectangle — which covers cells the
        // art does not reach, so seats and air rows are dropped rather than guessed. A seat where
        // there is no couch is worse than a couch you cannot sit on.
        let raw_angle = ((js::number_or_zero(obj.get("rotation")) % 360.0) + 360.0) % 360.0;
        let quarters = quarter_turns_of(raw_angle);
        let free_angle = quarters.is_none() && raw_angle != 0.0;
        if free_angle {
            let loses: Vec<&str> = [
                if can_sit { "its seats" } else { "" },
                if air_rows > 0 { "its air rows" } else { "" },
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
            let loses = loses.join(" and ");
            let mut msg = format!(
                "\"{id}\" is rotated {}° — drawn as Tiled shows it, occupying the rectangle around it",
                js::to_fixed1(raw_angle)
            );
            if !loses.is_empty() {
                msg.push_str(&format!(
                    ", but without {loses}: the rectangle covers cells the art does not reach"
                ));
            }
            warn_once(&mut turn_warnings, msg, &mut notices);
        } else if quarters != Some(0) && air_rows > 0 {
            warn_once(
                &mut turn_warnings,
                format!(
                    "\"{id}\" is rotated but its top {air_rows} row(s) are air (backgroundTiles) — that only means something while the top is the top, so the air rows are dropped"
                ),
                &mut notices,
            );
        }
        let angle = match quarters {
            None => raw_angle,
            Some(q) => f64::from(q) * 90.0,
        };
        let (x, y) = (js::number_or_zero(obj.get("x")), js::number_or_zero(obj.get("y")));
        let (tx, ty) = if has_gid {
            turned_top_left_px(x, y, drawn_w, drawn_h, angle)
        } else {
            (x, y)
        };
        let mut item = PlacedFurniture {
            uid: uid(),
            id: id.clone(),
            col: js::round(tx / TILE_SIZE) as i32,
            row: js::round(ty / TILE_SIZE) as i32,
            width: sized.then_some(obj_w),
            height: sized.then_some(obj_h),
            // From the object's position in Tiled's own list — drag to reorder there.
            z_offset: Some(idx as f64),
            ..PlacedFurniture::default()
        };
        let (fh, fv, _) = hv_flips(raw_gid);
        if fh {
            item.flipped_horizontally = Some(true);
        }
        if fv {
            item.flipped_vertically = Some(true);
        }
        if angle != 0.0 {
            item.angle = Some(angle);
        }
        // Written as ordinary overrides, so nothing downstream has to learn about angles.
        if free_angle {
            if can_sit {
                item.can_sit_on = Some(false);
            }
            if air_rows > 0 {
                item.background_tiles = Some(0);
            }
        } else if angle != 0.0 && air_rows > 0 {
            item.background_tiles = Some(0);
        }
        if let Some(name) = str_field(obj, "name").filter(|s| !s.is_empty()) {
            item.name = Some(name.to_owned());
        }
        // Tiled writes opacity on every object; only a real reduction is stored.
        let opacity = js::number(obj.get("opacity"));
        if opacity.is_finite() && (0.0..1.0).contains(&opacity) {
            item.opacity = Some(opacity);
        }
        if let Some(sides) = props
            .get("approachSides")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            item.approach_sides = Some(
                sides
                    .split(',')
                    .filter_map(|s| match s {
                        "N" => Some(Side::N),
                        "S" => Some(Side::S),
                        "E" => Some(Side::E),
                        "W" => Some(Side::W),
                        _ => None,
                    })
                    .collect(),
            );
        }
        if props.get("approachThrough") == Some(&Value::Bool(true)) {
            item.approach_through = Some(true);
        }
        if let Some(action) = action_from_props(&props, "action") {
            item.action = Some(action);
        }
        // The OBJECT's own properties only — the tile's are the catalog default these override.
        apply_furniture_behaviour_from_object(&mut item, &props);
        furniture.push(item);
    }

    // ── Surfaces ── one layer per kind, painted like collision; the TOPMOST wins, as draw order
    // already teaches in Tiled (layers are listed bottom-first, so later entries overwrite).
    let mut surface_warnings = HashSet::new();
    let mut surface_at: HashMap<usize, SurfaceKind> = HashMap::new();
    for layer in layers.iter().filter(|l| str_field(l, "class") == Some("SurfaceLayer")) {
        let Some(data) = layer.get("data").and_then(Value::as_array) else {
            continue;
        };
        let props = prop_bag(layer.get("properties"));
        let kind = props.get("surface");
        let Some(kind) = kind
            .and_then(Value::as_str)
            .filter(|k| is_surface_kind(k))
            .and_then(surface_kind)
        else {
            if kind.is_some_and(|k| k.as_str() != Some("")) {
                warn_once(
                    &mut surface_warnings,
                    format!(
                        "surface layer \"{}\": \"{}\" is not a surface this build knows",
                        js::to_string(layer.get("name")),
                        js::to_string(kind)
                    ),
                    &mut notices,
                );
            }
            continue;
        };
        for (i, v) in data.iter().enumerate().take(cells) {
            if js::number_or_zero(Some(v)) != 0.0 {
                surface_at.insert(i, kind);
            }
        }
    }
    let mut surfaces: BTreeMap<SurfaceKind, Vec<u32>> = BTreeMap::new();
    for (cell, kind) in surface_at {
        surfaces.entry(kind).or_default().push(cell as u32);
    }
    for list in surfaces.values_mut() {
        list.sort_unstable();
    }

    // ── Decals ── every DecalLayer, in map order (the stacking order of flat decals). Each
    // layer's `occludes` is copied onto its cells — read off the LAYER, never the tile, so
    // background-or-obstacle stays a decision about the place. Tiled anchors an oversized tile at
    // its cell's BOTTOM edge; a decal stores its top-left cell, so the art's height converts.
    let mut decals: Vec<PlacedDecal> = Vec::new();
    let mut decal_warnings = HashSet::new();
    for layer in layers.iter().filter(|l| str_field(l, "class") == Some("DecalLayer")) {
        let Some(data) = layer.get("data").and_then(Value::as_array) else {
            continue;
        };
        let layer_props = prop_bag(layer.get("properties"));
        let occludes = layer_props.get(DECAL_LAYER_OCCLUDES) == Some(&Value::Bool(true));
        for (i, v) in data.iter().enumerate().take(cells) {
            let raw_gid = js::number_or_zero(Some(v));
            if raw_gid == 0.0 {
                continue;
            }
            let resolved = resolve(base_gid(Some(v)));
            let id = resolved.and_then(|r| r.prop_str("id")).unwrap_or("").to_owned();
            if id.is_empty() {
                continue;
            }
            if resolved.and_then(|r| r.class()) != Some(DECAL_TILE_CLASS) {
                // Furniture art on a decal layer is allowed — it is how a decorative item stops
                // being a synced object — but losing a declared behaviour silently would baffle.
                let declares: Vec<&str> = DECLARED_BEHAVIOUR
                    .iter()
                    .copied()
                    .filter(|k| match resolved.and_then(|r| r.prop(k)) {
                        Some(Value::Bool(true)) => true,
                        Some(Value::String(s)) => !s.is_empty(),
                        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
                        _ => false,
                    })
                    .collect();
                if !declares.is_empty() {
                    let layer_name = match layer.get("name") {
                        None | Some(Value::Null) => String::new(),
                        n => js::to_string(n),
                    };
                    warn_once(
                        &mut decal_warnings,
                        format!(
                            "\"{id}\" is painted on decal layer \"{layer_name}\" but declares {} — a decal is art only: no behaviour, no collision (paint the CollisionLayer for that). Place it as a Furniture object if you want the behaviour.",
                            declares.join(", ")
                        ),
                        &mut notices,
                    );
                }
            }
            let entry = catalog.entry(&id);
            // From the art's real height, not the footprint (clamped to 16 tiles).
            let sprite_rows = entry.map_or(1.0, |e| js::round(e.height / TILE_SIZE).max(1.0));
            let mut decal = PlacedDecal {
                id: id.clone(),
                col: (i as i32) % cols,
                row: (i as i32) / cols - (sprite_rows as i32 - 1),
                occludes: occludes.then_some(true),
                ..PlacedDecal::default()
            };
            let (fh, fv, rest) = hv_flips(raw_gid);
            if fh {
                decal.flipped_horizontally = Some(true);
            }
            if fv {
                decal.flipped_vertically = Some(true);
            }
            if rest >= TILED_FLIP_D {
                // A quarter turn swaps width and height, so only square art lands on the cells it
                // was placed on. The mirrors are kept, the turn is dropped, and the id is named.
                if entry.is_some_and(|e| e.width == e.height) {
                    decal.flipped_diagonally = Some(true);
                } else {
                    let art = entry.map_or_else(
                        || "not square".to_owned(),
                        |e| format!("{}×{}", js::num_str(e.width), js::num_str(e.height)),
                    );
                    warn_once(
                        &mut decal_warnings,
                        format!(
                            "decal \"{id}\" is rotated in the map but its art is {art} — only a square decal can be turned a quarter of the way round (its mirrors still apply)"
                        ),
                        &mut notices,
                    );
                }
            }
            decals.push(decal);
        }
    }

    // ── Tile actions ── position IS the data. A Point's x/y is its tile's centre, a Rectangle's
    // its top-left with a whole-tile size (minimum one); later objects win, like zOffset.
    let mut tile_actions: Vec<Option<Action>> = vec![None; cells];
    for obj in &action_objects {
        let props = prop_bag(obj.get("properties"));
        let Some(action) = action_from_props(&props, "action") else {
            continue;
        };
        let col0 = (js::number(obj.get("x")) / TILE_SIZE).floor();
        let row0 = (js::number(obj.get("y")) / TILE_SIZE).floor();
        let point = obj.get("point") == Some(&Value::Bool(true));
        // `Math.max(1, NaN)` is NaN in JS, which then covers nothing — kept.
        let span = |v: Option<&Value>| {
            let n = js::round(js::number(v) / TILE_SIZE);
            if n.is_nan() { f64::NAN } else { n.max(1.0) }
        };
        let w_tiles = if point { 1.0 } else { span(obj.get("width")) };
        let h_tiles = if point { 1.0 } else { span(obj.get("height")) };
        let (row_end, col_end) = (row0 + h_tiles, col0 + w_tiles);
        if [col0, row0, row_end, col_end].iter().any(|n| n.is_nan()) {
            continue;
        }
        // Clamped to the map: the same cells the unbounded JS loop would have written.
        let (r_from, r_to) = (row0.max(0.0), row_end.min(f64::from(rows)));
        let (c_from, c_to) = (col0.max(0.0), col_end.min(f64::from(cols)));
        let mut row = r_from;
        while row < r_to {
            let mut col = c_from;
            while col < c_to {
                tile_actions[(row as i32 * cols + col as i32) as usize] = Some(action.clone());
                col += 1.0;
            }
            row += 1.0;
        }
    }

    // ── Texts ──
    let texts: Vec<PlacedText> = text_objects
        .iter()
        .map(|obj| {
            let empty = Map::new();
            let text_data = obj.get("text").and_then(Value::as_object).unwrap_or(&empty);
            // The object's own box (a user may have resized it in Tiled).
            let box_w = js::number(obj.get("width"));
            let box_w = if box_w.is_nan() || box_w == 0.0 {
                8.0 * TILE_SIZE
            } else {
                box_w
            };
            let box_h = js::number(obj.get("height"));
            let box_h = if box_h.is_nan() || box_h == 0.0 {
                2.0 * TILE_SIZE
            } else {
                box_h
            };
            let rotation = obj.get("rotation").and_then(Value::as_f64).filter(|r| *r != 0.0);
            PlacedText {
                uid: uid(),
                x: js::number(obj.get("x")) + box_w / 2.0,
                y: js::number(obj.get("y")) + box_h,
                text: text_data
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                font_family: text_data.get("fontfamily").and_then(Value::as_str).map(str::to_owned),
                font_size: text_data.get("pixelsize").and_then(Value::as_f64),
                color: text_data
                    .get("color")
                    .and_then(Value::as_str)
                    .and_then(tiled_color_to_rgb_hex),
                angle: rotation.map(|r| ((r % 360.0) + 360.0) % 360.0),
            }
        })
        .collect();

    // ── Images ──
    let mut images: Vec<PlacedImage> = Vec::new();
    let mut imported_images: Vec<ImportedImage> = Vec::new();
    for obj in &image_objects {
        let props = prop_bag(obj.get("properties"));
        let raw_gid = js::number_or_zero(obj.get("gid"));
        let resolved_tile = if raw_gid > 0.0 {
            resolve(base_gid(obj.get("gid")))
        } else {
            None
        };
        // Own property, then the tile's, then the tile's FILE NAME — a tile added in Tiled's
        // Tileset editor carries no custom property, and requiring one silently dropped it.
        let image_id = props
            .get("imageId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                resolved_tile
                    .and_then(|r| r.prop_str("imageId"))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| image_id_from_path(resolved_tile.and_then(|r| r.image())));
        if image_id.is_empty() {
            continue;
        }
        let height = js::number_or_zero(obj.get("height"));
        let height = if height == 0.0 { TILE_SIZE } else { height };
        // Where the picture lives, relative to assets/tiled: the file is the source of truth.
        let src = resolved_tile
            .and_then(|r| r.image())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("png/src/images/{image_id}.png"));
        if let Some(bytes) = read_image_file(&src) {
            imported_images.push(ImportedImage {
                image_id: image_id.clone(),
                label: image_id.clone(),
                src: src.clone(),
                bytes,
            });
        }
        let width = js::number_or_zero(obj.get("width"));
        let mut image = PlacedImage {
            uid: uid(),
            x: js::number_or_zero(obj.get("x")),
            // The same bottom-edge anchor as any tile object; no rounding.
            y: js::number_or_zero(obj.get("y")) - height,
            width: if width == 0.0 { TILE_SIZE } else { width },
            height,
            image_id,
            src: Some(src),
            ..PlacedImage::default()
        };
        let opacity = js::number(obj.get("opacity"));
        if opacity.is_finite() && (0.0..1.0).contains(&opacity) {
            image.opacity = Some(opacity);
        }
        // Any angle: an image has a free pixel box and no cells, so nothing to refuse.
        let a = js::number(obj.get("rotation"));
        if a.is_finite() && a % 360.0 != 0.0 {
            image.angle = Some(((a % 360.0) + 360.0) % 360.0);
        }
        let (fh, fv, _) = hv_flips(raw_gid);
        if fh {
            image.flipped_horizontally = Some(true);
        }
        if fv {
            image.flipped_vertically = Some(true);
        }
        images.push(image);
    }

    let any_flip = tile_flip.iter().any(|b| *b != 0);
    let layout = Layout {
        version: 3,
        cols,
        rows,
        laps,
        tiles,
        furniture,
        tile_floor_set: Some(tile_floor_set),
        floor_sets: Some(floor_sets),
        wall_sets: Some(wall_sets),
        walls: Some(walls),
        tile_blocked: Some(tile_blocked),
        tile_actions: Some(tile_actions),
        texts: Some(texts),
        images: Some(images),
        // Left out unless the map turns something: 3192 zeros on every join otherwise.
        tile_flip: any_flip.then_some(tile_flip),
        surfaces: (!surfaces.is_empty()).then_some(surfaces),
        decals: (!decals.is_empty()).then_some(decals),
        tile_colors: None,
    };
    TmjImportResult {
        layout,
        images: imported_images,
        map_name,
        notices,
    }
}

fn surface_kind(s: &str) -> Option<SurfaceKind> {
    match s {
        "rough" => Some(SurfaceKind::Rough),
        "boost" => Some(SurfaceKind::Boost),
        "item" => Some(SurfaceKind::Item),
        "ice" => Some(SurfaceKind::Ice),
        _ => None,
    }
}
