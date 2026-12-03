//! The import-side assertions of `server/src/tiled/*.int.test.ts` (placementSize, furnitureTurn,
//! decalImport, decalFlip, groundFlip, imageTurn), plus seeding, the push and the migrate-on-read
//! decision. Assertions that belong to the engine (blocked tiles, seats, draw instances) stay with
//! the engine's port; where `pa_world::draw::entry_for` already answers a footprint it is used.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use pa_tiled::layout_migrate::{StoredMigration, migrate_stored};
use pa_tiled::layout_sanitize::sanitize_layout_images;
use pa_tiled::seed_bundled_zones::seed_bundled_zone_maps;
use pa_tiled::shared::{ORIENT_D, ORIENT_H, ORIENT_V};
use pa_tiled::tiled_registry::resolve_from_tmj_tilesets;
use pa_tiled::zone_import::{ZoneMapStore, ZoneStore};
use pa_tiled::zone_push::handle_push;
use pa_tiled::{TiledRegistry, TmjImportResult, import_tmj_to_layout};
use pa_world::catalog::Catalog;
use pa_world::draw::entry_for;
use pa_world::layout::Layout;
use serde_json::{Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

struct World {
    registry: TiledRegistry,
    catalog: Catalog,
}

fn world() -> World {
    let dir = repo().join("assets/tiled");
    let mut files: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "tsj"))
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read_to_string(e.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    let atlas = std::fs::read_to_string(dir.join("png/baked/atlas-furniture.json")).ok();
    World {
        registry: TiledRegistry::from_files(&files).unwrap(),
        catalog: Catalog::from_tilesets(&files, atlas.as_deref()).0,
    }
}

impl World {
    fn import(&self, tmj: &Value) -> TmjImportResult {
        import_tmj_to_layout(tmj, &self.registry, &self.catalog, &mut |_| None)
    }
    /// (tileset file, local id) of the tile carrying `id`.
    fn tile_of(&self, id: &str) -> (String, u32) {
        for ts in &self.registry.tilesets {
            if let Some(i) = ts
                .tiles
                .iter()
                .position(|t| t.props.get("id").and_then(Value::as_str) == Some(id))
            {
                return (ts.file.clone(), i as u32);
            }
        }
        panic!("no tileset carries {id}");
    }
    fn size(&self, id: &str) -> (f64, f64) {
        let e = self
            .catalog
            .entry(id)
            .unwrap_or_else(|| panic!("{id} not in the catalog"));
        (e.width, e.height)
    }
    /// A one-object map placing `id` at Tiled's bottom-left anchor (col, bottomRow + 1).
    fn furniture_map(&self, id: &str, col: i32, bottom_row: i32, rotation: f64, size: Option<(f64, f64)>) -> Value {
        let (file, local) = self.tile_of(id);
        let (w, h) = size.unwrap_or_else(|| self.size(id));
        json!({
            "width": 12, "height": 12,
            "tilesets": [{ "firstgid": 1, "source": format!("../{file}") }],
            "layers": [{ "class": "FurnitureLayer", "name": "Furniture", "type": "objectgroup", "objects": [{
                "id": 1, "gid": 1 + local, "type": "FurnitureObject",
                "x": col * 16, "y": (bottom_row + 1) * 16, "width": w, "height": h,
                "visible": true, "rotation": rotation, "name": ""
            }]}]
        })
    }
    /// One tile layer of class `class` over a `cols × rows` map, with `cells` painted.
    fn tile_map(&self, file: &str, class: &str, cols: usize, rows: usize, cells: &[(usize, u64)]) -> Value {
        let mut data = vec![0u64; cols * rows];
        for &(i, gid) in cells {
            data[i] = gid;
        }
        let _ = self
            .registry
            .by_source(file)
            .unwrap_or_else(|| panic!("{file} not on disk"));
        json!({
            "width": cols, "height": rows,
            "tilesets": [{ "firstgid": 1, "source": format!("../{file}") }],
            "layers": [{ "class": class, "name": "L", "type": "tilelayer", "data": data }]
        })
    }
}

const H: u64 = 0x8000_0000;
const V: u64 = 0x4000_0000;
const D: u64 = 0x2000_0000;

// ── placementSize ──

#[test]
fn a_resized_placement_keeps_its_size_and_lands_where_tiled_shows_it() {
    let w = world();
    assert_eq!(
        w.size("ESPRESSO_MACHINE").1,
        32.0,
        "this test needs art taller than one cell"
    );
    let r = w.import(&w.furniture_map("ESPRESSO_MACHINE", 5, 5, 0.0, Some((16.0, 16.0))));
    let item = &r.layout.furniture[0];
    assert_eq!((item.width, item.height), (Some(16.0), Some(16.0)));
    assert_eq!(
        (item.col, item.row),
        (5, 5),
        "placed at half size, its bottom on row 5, it occupies row 5"
    );
    let e = entry_for(&w.catalog, item).unwrap();
    assert_eq!((e.footprint_w, e.footprint_h), (1, 1), "the cells follow from the size");
    assert_eq!(
        e.background_tiles, 0,
        "1 air row of 2 cells is half a cell at half size"
    );
}

#[test]
fn an_unresized_placement_is_untouched() {
    let w = world();
    let r = w.import(&w.furniture_map("ESPRESSO_MACHINE", 5, 5, 0.0, None));
    let item = &r.layout.furniture[0];
    assert_eq!(
        (item.width, item.height),
        (None, None),
        "no size is stored when it is the art's own"
    );
    assert_eq!(
        (item.col, item.row),
        (5, 4),
        "32px art anchored on row 5 covers rows 4 and 5"
    );
    let r = w.import(&w.furniture_map("ESPRESSO_MACHINE", 3, 3, 0.0, Some((8.0, 8.0))));
    let e = entry_for(&w.catalog, &r.layout.furniture[0]).unwrap();
    assert_eq!(
        (e.footprint_w, e.footprint_h),
        (1, 1),
        "a piece smaller than a cell still occupies one"
    );
}

// ── furnitureTurn ──

#[test]
fn the_sofa_still_has_the_shape_these_tests_need() {
    let w = world();
    let e = w.catalog.entry("SOFA_BACK").unwrap();
    assert_eq!(
        (e.width, e.height, e.can_sit_on, e.background_tiles),
        (32.0, 16.0, true, 0)
    );
    assert_eq!(e.sit_facing, Some(3), "its sitter faces UP");
}

#[test]
fn a_quarter_turn_swaps_the_footprint() {
    let w = world();
    let r = w.import(&w.furniture_map("SOFA_BACK", 5, 5, 90.0, None));
    let item = &r.layout.furniture[0];
    assert_eq!(item.angle, Some(90.0), "the turn must survive the import");
    let e = entry_for(&w.catalog, item).unwrap();
    assert_eq!((e.footprint_w, e.footprint_h, e.width, e.height), (1, 2, 16.0, 32.0));
    let r = w.import(&w.furniture_map("SOFA_BACK", 5, 5, 180.0, None));
    let e = entry_for(&w.catalog, &r.layout.furniture[0]).unwrap();
    assert_eq!((e.footprint_w, e.footprint_h), (2, 1), "a half turn swaps nothing");
}

#[test]
fn each_angle_lands_the_piece_where_tiled_shows_it() {
    let w = world();
    // Tiled turns around the bottom-left of the unrotated box, so the box SWINGS.
    for (rotation, at) in [
        (0.0, (5, 5)),
        (90.0, (5, 6)),
        (180.0, (3, 6)),
        (270.0, (4, 4)),
        (-90.0, (4, 4)),
    ] {
        let r = w.import(&w.furniture_map("SOFA_BACK", 5, 5, rotation, None));
        let item = &r.layout.furniture[0];
        assert_eq!((item.col, item.row), at, "{rotation}° landed in the wrong cell");
    }
}

#[test]
fn a_free_angle_is_kept_without_its_seats_and_says_so() {
    let w = world();
    let r = w.import(&w.furniture_map("SOFA_BACK", 5, 5, 37.0, None));
    let item = &r.layout.furniture[0];
    assert_eq!(item.angle, Some(37.0), "37° is honoured, not rounded to a quarter turn");
    assert_eq!(item.can_sit_on, Some(false), "no seats on a diagonal couch");
    assert!(
        r.notices
            .iter()
            .any(|n| n.contains("SOFA_BACK") && n.contains("37") && n.contains("seats")),
        "the mapper must be told what the angle cost: {:?}",
        r.notices
    );
}

#[test]
fn a_turned_piece_with_air_rows_loses_the_air_rows() {
    let w = world();
    assert!(w.catalog.entry("ESPRESSO_MACHINE").unwrap().background_tiles > 0);
    let r = w.import(&w.furniture_map("ESPRESSO_MACHINE", 5, 5, 90.0, None));
    let item = &r.layout.furniture[0];
    assert_eq!(item.angle, Some(90.0));
    assert_eq!(
        item.background_tiles,
        Some(0),
        "dropped towards SOLID, not reinterpreted"
    );
    assert_eq!(entry_for(&w.catalog, item).unwrap().footprint_w, 2);
    assert!(
        r.notices
            .iter()
            .any(|n| n.contains("ESPRESSO_MACHINE") && n.contains("air")),
        "{:?}",
        r.notices
    );
}

#[test]
fn an_upright_placement_is_untouched_by_any_of_this() {
    let w = world();
    let r = w.import(&w.furniture_map("SOFA_BACK", 5, 5, 0.0, None));
    assert_eq!(r.layout.furniture[0].angle, None, "nothing new on the wire");
    assert!(r.notices.is_empty(), "a clean map reports nothing: {:?}", r.notices);
}

// ── decalImport ──

#[test]
fn a_decal_layer_produces_decals_and_no_furniture() {
    let w = world();
    let (_, local) = w.tile_of("METRO_OUT_10");
    let r = w.import(&w.tile_map("decal.tsj", "DecalLayer", 10, 10, &[(4 * 10 + 3, 1 + local as u64)]));
    let decals = r
        .layout
        .decals
        .as_ref()
        .expect("the painted cell did not become a decal");
    assert_eq!(decals.len(), 1);
    assert!(
        r.layout.furniture.is_empty(),
        "a decal layer must never produce furniture"
    );
    assert_eq!((decals[0].col, decals[0].row), (3, 4));
    assert!(
        !serde_json::to_value(&decals[0])
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("uid")
    );
}

#[test]
fn an_oversized_decal_converts_from_the_bottom_anchor() {
    let w = world();
    let (_, local) = w.tile_of("METRO_OUT_02");
    assert_eq!(w.size("METRO_OUT_02").1, 48.0);
    let r = w.import(&w.tile_map("decal.tsj", "DecalLayer", 10, 10, &[(6 * 10 + 2, 1 + local as u64)]));
    let d = &r.layout.decals.unwrap()[0];
    assert_eq!(
        (d.col, d.row),
        (2, 4),
        "a three-row sprite painted on row 6 starts on row 4"
    );
}

#[test]
fn several_decal_layers_are_read_in_map_order_and_the_layer_decides_standing() {
    let w = world();
    let (_, local) = w.tile_of("METRO_OUT_10");
    let gid = 1 + local as u64;
    let tmj = json!({
        "width": 2, "height": 1,
        "tilesets": [{ "firstgid": 1, "source": "../decal.tsj" }],
        "layers": [
            { "class": "DecalLayer", "type": "tilelayer", "data": [gid, 0] },
            { "class": "DecalLayer", "type": "tilelayer", "data": [0, gid],
              "properties": [{ "name": "occludes", "type": "bool", "value": true }] },
        ]
    });
    let decals = w.import(&tmj).layout.decals.unwrap();
    assert_eq!(
        decals.iter().map(|d| (d.col, d.occludes)).collect::<Vec<_>>(),
        vec![(0, None), (1, Some(true))]
    );
}

#[test]
fn a_behaviour_carrying_tile_painted_as_a_decal_warns_but_imports() {
    let w = world();
    let (file, local) = w.tile_of("CUSHIONED_BENCH");
    let r = w.import(&w.tile_map(&file, "DecalLayer", 3, 3, &[(4, 1 + local as u64)]));
    assert_eq!(
        r.layout.decals.map(|d| d.len()),
        Some(1),
        "furniture art must still be paintable as a decal"
    );
    assert!(r.layout.furniture.is_empty());
    assert!(
        r.notices
            .iter()
            .any(|n| n.contains("CUSHIONED_BENCH") && n.contains("canSitOn")),
        "{:?}",
        r.notices
    );
}

#[test]
fn imported_sheet_art_on_the_ground_layer_is_ground() {
    let w = world();
    let ts = w.registry.by_source("decal-overworld.tsj").unwrap();
    let local = ts.tiles.iter().position(|t| t.props.contains_key("id")).unwrap() as u64;
    let r = w.import(&w.tile_map("decal-overworld.tsj", "GroundLayer", 6, 6, &[(3 * 6 + 4, 1 + local)]));
    assert_eq!(r.layout.version, 3);
    assert_eq!(
        r.layout.tiles[3 * 6 + 4],
        local as i32,
        "the cell keeps the tile id it was painted with"
    );
    assert_eq!(r.layout.floor_sets(), ["decal-overworld"]);
    assert_eq!(r.layout.tiles[0], pa_world::VOID, "an unpainted cell stays a hole");
    assert!(r.layout.decals.is_none() && r.layout.furniture.is_empty());
}

#[test]
fn a_piece_on_the_wall_lattice_layer_becomes_wall_edges() {
    let w = world();
    // Row 15 of the sheet is the N|E|S|W piece; lattice point (2, 2) of a 5×5 map.
    let r = w.import(&w.tile_map(
        "wall-metro-endesga.tsj",
        "WallLatticeLayer",
        5,
        5,
        &[(2 * 5 + 2, 1 + 65 * 15)],
    ));
    assert_eq!(r.layout.wall_sets(), ["wall-metro-endesga"]);
    let walls = r.layout.walls.unwrap();
    let painted: Vec<i32> = walls
        .lattice_piece
        .as_ref()
        .unwrap()
        .iter()
        .flatten()
        .copied()
        .collect();
    assert_eq!(painted, vec![15], "exactly the painted lattice point carries a piece");
    let edges = walls.vertical.iter().chain(&walls.horizontal).filter(|e| **e).count();
    assert_eq!(edges, 4, "an N|E|S|W piece sets all four edges meeting at that point");
}

#[test]
fn gid_ranges_end_where_the_map_says() {
    let w = world();
    let misc = w.registry.by_source("furniture-misc.tsj").unwrap();
    assert!(
        misc.tile_count > 6,
        "furniture-misc must have grown past 6 tiles for this to mean anything"
    );
    let owner = |tilesets: Value, gid: f64| {
        let res = resolve_from_tmj_tilesets(&w.registry, tilesets.as_array().unwrap());
        res.resolve(gid).map(|r| {
            (
                r.tileset.file.clone(),
                r.local_id,
                r.prop_str("id").unwrap_or("").to_owned(),
            )
        })
    };
    // Saved when furniture-misc had six tiles: gid 7 is decal.tsj's first.
    let stale =
        json!([{ "firstgid": 1, "source": "../furniture-misc.tsj" }, { "firstgid": 7, "source": "../decal.tsj" }]);
    assert_eq!(
        owner(stale.clone(), 7.0),
        Some(("decal.tsj".into(), 0, "METRO_OUT_01".into()))
    );
    assert_eq!(owner(stale, 1.0).unwrap().2, "BIN");
    // A tileset this build lacks keeps its slice of the numbers.
    let unknown = json!([{ "firstgid": 1, "source": "a.tsj" }, { "firstgid": 1, "source": "../furniture-misc.tsj" },
        { "firstgid": 7, "source": "../gone.tsj" }, { "firstgid": 10, "source": "../decal.tsj" }]);
    assert_eq!(
        owner(unknown.clone(), 7.0),
        None,
        "a missing tileset resolves to nothing, not to its neighbour"
    );
    assert_eq!(owner(unknown, 10.0).unwrap().2, "METRO_OUT_01");
    // A map newer than the tilesets leaves a hole.
    let ahead =
        json!([{ "firstgid": 1, "source": "../furniture-misc.tsj" }, { "firstgid": 1000, "source": "../decal.tsj" }]);
    assert_eq!(owner(ahead.clone(), 500.0), None);
    assert_eq!(owner(ahead, 1000.0).unwrap().2, "METRO_OUT_01");
}

// ── groundFlip ──

#[test]
fn each_of_the_eight_ground_orientations_survives_as_itself() {
    let w = world();
    let ts = w.registry.by_source("floor-endesga.tsj").unwrap();
    assert_eq!((ts.tile_width, ts.tile_height), (16, 16));
    let gid = 1 + 70;
    let cases = [
        (0, 0),
        (H, ORIENT_H),
        (V, ORIENT_V),
        (D, ORIENT_D),
        (H + V, ORIENT_H | ORIENT_V),
        (H + D, ORIENT_H | ORIENT_D),
        (V + D, ORIENT_V | ORIENT_D),
        (H + V + D, 7),
    ];
    let cells: Vec<(usize, u64)> = cases.iter().enumerate().map(|(i, (bits, _))| (i, gid + bits)).collect();
    let r = w.import(&w.tile_map("floor-endesga.tsj", "GroundLayer", 8, 1, &cells));
    let flip = r
        .layout
        .tile_flip
        .as_ref()
        .expect("a map that mirrors cells carries tileFlip");
    assert_eq!(flip.len(), 8, "one entry per cell");
    for (i, (_, expect)) in cases.iter().enumerate() {
        assert_eq!(flip[i], *expect, "cell {i}");
        assert_eq!(r.layout.tiles[i], 70, "cell {i} lost its tile");
        assert_eq!(r.layout.tile_floor_set()[i], 0);
    }
    let plain = w.import(&w.tile_map("floor-endesga.tsj", "GroundLayer", 3, 1, &[(0, gid), (1, gid)]));
    assert_eq!(plain.layout.tile_flip, None, "zeros must not travel to every client");
}

#[test]
fn every_committed_zone_map_carries_exactly_the_orientations_its_file_states() {
    let w = world();
    for e in std::fs::read_dir(repo().join("assets/tiled/zones")).unwrap().flatten() {
        let tmj: Value = serde_json::from_str(&std::fs::read_to_string(e.path()).unwrap()).unwrap();
        let ground = tmj["layers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["class"] == "GroundLayer");
        let stated = ground.and_then(|g| g["data"].as_array()).map_or(0, |d| {
            d.iter()
                .filter(|g| g.as_u64().is_some_and(|g| g >= D && (g & 0x1fff_ffff) > 0))
                .count()
        });
        let r = w.import(&tmj);
        let carried = r.layout.tile_flip().iter().filter(|b| **b != 0).count();
        assert_eq!(carried, stated, "{:?}", e.file_name());
        if stated == 0 {
            assert_eq!(r.layout.tile_flip, None);
        }
    }
}

// ── decalFlip ──

#[test]
fn a_square_decal_takes_all_eight_orientations_and_a_non_square_one_its_mirrors() {
    let w = world();
    let (_, sq) = w.tile_of("METRO_OUT_11");
    for (bits, h, v, d) in [
        (0, None, None, None),
        (H + V + D, Some(true), Some(true), Some(true)),
        (D, None, None, Some(true)),
    ] {
        let r = w.import(&w.tile_map("decal.tsj", "DecalLayer", 4, 4, &[(10, 1 + sq as u64 + bits)]));
        let decal = &r.layout.decals.unwrap()[0];
        assert_eq!(
            (
                decal.flipped_horizontally,
                decal.flipped_vertically,
                decal.flipped_diagonally
            ),
            (h, v, d)
        );
        assert!(r.notices.is_empty());
    }
    let (_, wide) = w.tile_of("METRO_OUT_18");
    let r = w.import(&w.tile_map("decal.tsj", "DecalLayer", 4, 4, &[(10, 1 + wide as u64 + H + D)]));
    let decal = &r.layout.decals.as_ref().unwrap()[0];
    assert_eq!(decal.flipped_horizontally, Some(true), "the mirror still applies");
    assert_eq!(decal.flipped_diagonally, None, "a non-square decal must not be rotated");
    assert!(
        r.notices
            .iter()
            .any(|n| n.contains("METRO_OUT_18") && n.contains("32×16")),
        "{:?}",
        r.notices
    );
}

// ── imageTurn ──

fn image_map(rotation: Option<f64>) -> Value {
    let mut obj = json!({ "id": 1, "gid": 1, "x": 32, "y": 64, "width": 200, "height": 37 });
    if let Some(r) = rotation {
        obj["rotation"] = json!(r);
    }
    json!({
        "width": 10, "height": 10,
        "tilesets": [{ "firstgid": 1, "source": "../images.tsj" }],
        "layers": [{ "type": "objectgroup", "objects": [obj] }]
    })
}

#[test]
fn an_image_keeps_any_angle_against_its_unrotated_box() {
    let w = world();
    for r in [37.0, 90.0, 123.5] {
        assert_eq!(w.import(&image_map(Some(r))).layout.images()[0].angle, Some(r));
    }
    let upright = w.import(&image_map(None)).layout.images()[0].clone();
    let turned = w.import(&image_map(Some(37.0))).layout.images()[0].clone();
    assert_eq!(
        (upright.x, upright.y, upright.width, upright.height),
        (turned.x, turned.y, turned.width, turned.height)
    );
    assert_eq!((upright.y, upright.angle), (27.0, None));
    assert_eq!(w.import(&image_map(Some(-90.0))).layout.images()[0].angle, Some(270.0));
    assert_eq!(w.import(&image_map(Some(450.0))).layout.images()[0].angle, Some(90.0));
    assert_eq!(w.import(&image_map(Some(360.0))).layout.images()[0].angle, None);
    assert_eq!(
        upright.src.as_deref(),
        Some("png/src/images/space_invaders.png"),
        "the tile's own path, the file being the truth"
    );
}

#[test]
fn the_picture_path_and_angle_survive_the_save_and_nonsense_does_not() {
    let mut layout = json!({ "images": [
        { "uid": "a", "x": 0, "y": 0, "width": 16, "height": 16, "imageId": "x", "src": "png/src/images/x.png", "angle": -90 },
        { "uid": "b", "x": 0, "y": 0, "width": 16, "height": 16, "imageId": "x", "src": "/etc/x.png", "angle": "nope" },
        { "uid": "c", "x": 0, "y": 0, "width": 16, "height": 16, "imageId": "x", "src": "png/../../x.png", "angle": null },
        { "uid": "d", "x": 0, "y": 0, "width": 16, "height": 16, "imageId": "x", "src": "https://evil/x.png" },
        { "uid": "e", "x": 0, "y": 0, "width": 16, "height": 16, "imageId": "x", "src": "png/x.svg" },
    ]});
    sanitize_layout_images(layout.as_object_mut().unwrap());
    let images = layout["images"].as_array().unwrap();
    assert_eq!(
        images[0]["src"], "png/src/images/x.png",
        "without this the picture is never fetched"
    );
    assert_eq!(images[0]["angle"], 270);
    for img in &images[1..] {
        assert!(img.get("src").is_none() && img.get("angle").is_none(), "{img}");
    }
}

// ── zoneImport / seedBundledZones / zonePushApi ──

#[derive(Default)]
struct Mem {
    maps: HashMap<String, Layout>,
}
impl ZoneMapStore for Mem {
    fn has(&self, zone: &str) -> bool {
        self.maps.contains_key(zone)
    }
    fn put(&mut self, zone: &str, layout: &Layout, _now: i64) {
        self.maps.insert(zone.to_owned(), layout.clone());
    }
}
#[derive(Default)]
struct Zones(HashMap<String, Option<(i32, i32)>>);
impl ZoneStore for Zones {
    fn has(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }
    fn create(&mut self, label: &str, _c: i32, _r: i32, _now: i64) -> String {
        let id: String = label
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        self.0.insert(id.clone(), None);
        id
    }
    fn set_arrive(&mut self, id: &str, col: i32, row: i32) {
        if let Some(a) = self.0.get_mut(id) {
            *a = Some((col, row));
        }
    }
}

/// A throwaway copy of the tilesets and zone maps: seeding and pushing may write pictures.
fn scratch_assets(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("pa-tiled-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let tiled = root.join("assets/tiled");
    std::fs::create_dir_all(tiled.join("zones")).unwrap();
    let src = repo().join("assets/tiled");
    for e in std::fs::read_dir(&src).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "tsj") {
            std::fs::copy(e.path(), tiled.join(e.file_name())).unwrap();
        }
    }
    for e in std::fs::read_dir(src.join("zones")).unwrap().flatten() {
        std::fs::copy(e.path(), tiled.join("zones").join(e.file_name())).unwrap();
    }
    root
}

#[test]
fn seeding_fills_empty_zones_only_and_never_imports_a_scratch_copy() {
    let w = world();
    let root = scratch_assets("seed");
    let mut maps = Mem::default();
    let mut zones = Zones::default();
    let first = seed_bundled_zone_maps(&root, &w.catalog, &mut maps, &mut zones, 0);
    assert_eq!(first.seeded, vec!["monza", "raceway", "uponu"], "{:?}", first.warnings);
    assert!(first.kept.is_empty());
    assert!(
        !maps.maps.keys().any(|k| k.contains("noimport")),
        "a scratch copy was imported"
    );
    assert!(zones.0.contains_key("uponu"), "the zone is created with its map");
    let before = maps.maps["uponu"].clone();
    let second = seed_bundled_zone_maps(&root, &w.catalog, &mut maps, &mut zones, 1);
    assert!(second.seeded.is_empty(), "seeding never overwrites");
    assert_eq!(second.kept, vec!["monza", "raceway", "uponu"]);
    assert_eq!(maps.maps["uponu"].tiles, before.tiles);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_push_imports_writes_its_pictures_and_sets_the_arrival() {
    let w = world();
    let root = scratch_assets("push");
    let tiled = root.join("assets/tiled");
    let tmj = json!({
        "width": 4, "height": 3,
        "tilesets": [{ "firstgid": 1, "source": "../images.tsj" }],
        "layers": [
            { "type": "objectgroup", "objects": [
                { "id": 1, "type": "Image", "x": 0, "y": 16, "width": 16, "height": 16,
                  "properties": [{ "name": "imageId", "type": "string", "value": "pushed_pic" }] },
                { "id": 2, "type": "ActionArea", "x": 40, "y": 24, "point": true,
                  "properties": [{ "name": "actionKind", "type": "string", "value": "spawnPoint" }] },
            ]},
        ]
    });
    let body = json!({ "zoneId": "Pushed", "tmj": tmj, "files": { "png/src/images/pushed_pic.png": "aGVsbG8=" } });
    let mut maps = Mem::default();
    let mut zones = Zones::default();
    let (zone, result) = handle_push(&body, &tiled, &w.catalog, &mut maps, &mut zones, 0).unwrap();
    assert_eq!(zone, "pushed");
    assert_eq!((result.cols, result.rows, result.image_count), (4, 3, 1));
    assert_eq!(
        std::fs::read(tiled.join("png/src/images/pushed_pic.png")).unwrap(),
        b"hello"
    );
    assert_eq!(
        zones.0["pushed"],
        Some((2, 1)),
        "the spawn point is where players arrive"
    );
    assert_eq!(
        maps.maps["pushed"].images()[0].src.as_deref(),
        Some("png/src/images/pushed_pic.png")
    );

    let too_big = json!({ "zoneId": "big", "tmj": { "width": 201, "height": 10 } });
    let refused = handle_push(&too_big, &tiled, &w.catalog, &mut maps, &mut zones, 0).unwrap_err();
    assert_eq!(refused.status, 400);
    assert!(refused.error.contains("Split it into zones"), "{}", refused.error);
    assert!(!maps.maps.contains_key("big"), "an oversized map is written nowhere");
    std::fs::remove_dir_all(root).unwrap();
}

// ── migrate on read ──

#[test]
fn an_incomplete_migration_is_never_handed_back_for_persisting() {
    let cols = |n: &str| (n == "floor-a").then_some(65);
    let srcs = |_: &str| None;
    let v1: Layout = serde_json::from_value(json!({
        "version": 1, "cols": 2, "rows": 1, "tiles": [1, 2], "furniture": [],
        "floorSets": ["a-set-nobody-has"], "tileFloorSet": [0, 0]
    }))
    .unwrap();
    match migrate_stored(v1.clone(), &cols, &srcs) {
        StoredMigration::Incomplete { original, unresolved } => {
            assert_eq!(original, v1, "the stored map is handed back untouched");
            assert_eq!(unresolved, vec!["a-set-nobody-has"]);
        }
        other => panic!("expected Incomplete, got {other:?}"),
    }
    let ok: Layout = serde_json::from_value(json!({
        "version": 1, "cols": 2, "rows": 1, "tiles": [1, 3], "tileColors": [null, 4], "furniture": [],
        "floorSets": ["floor-a"]
    }))
    .unwrap();
    match migrate_stored(ok, &cols, &srcs) {
        StoredMigration::Migrated(l) => {
            assert_eq!(
                (l.version, l.tiles.clone(), l.tile_colors.clone()),
                (3, vec![0, 135], None)
            );
        }
        other => panic!("expected Migrated, got {other:?}"),
    }
    let v3: Layout =
        serde_json::from_value(json!({ "version": 3, "cols": 1, "rows": 1, "tiles": [0], "furniture": [] })).unwrap();
    assert!(matches!(migrate_stored(v3, &cols, &srcs), StoredMigration::Current(_)));
}

#[test]
fn the_batch_import_overwrites_and_skips_scratch_copies() {
    use pa_tiled::zone_import::{BatchOutcome, import_all_zones};
    let w = world();
    let root = scratch_assets("batch");
    let tiled = root.join("assets/tiled");
    let mut maps = Mem::default();
    maps.maps.insert("uponu".into(), Layout::default());
    let mut zones = Zones::default();
    let out = import_all_zones(&tiled, &w.registry, &w.catalog, &mut maps, &mut zones, 0).unwrap();
    let skipped: Vec<&str> = out
        .iter()
        .filter(|(_, o)| *o == BatchOutcome::Skipped)
        .map(|(f, _)| f.as_str())
        .collect();
    assert_eq!(skipped, vec!["gidtest-noimport.tmj", "uponu-noimport.tmj"]);
    assert!(
        out.iter().all(|(_, o)| !matches!(o, BatchOutcome::Failed { .. })),
        "{out:?}"
    );
    assert_eq!(
        maps.maps["uponu"].version, 3,
        "unlike seeding, the batch replaces the map"
    );
    std::fs::remove_dir_all(root).unwrap();
}
