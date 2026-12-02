//! Golden fixtures for the map side: the layout gate, sheet grids, ground cells, decal and wall
//! instances, the catalog, `entryFor`, the resolvers, on-state, furniture stacking, animation and
//! the client's tile queries. The inputs are the real `layoutLoaded` and `furnitureAssetsLoaded`
//! payloads recorded from an unchanged server (`native/fixtures/inputs`), the expectations come
//! from the TypeScript original run over them.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_shared::enums::ApplianceKind;
use pa_shared::layout::{
    self, Catalog, FurnitureInstance, OfficeLayout, Orientation, PlacedFurniture, SheetCellRef,
    SheetGrids, SheetInstance, accept_layout, resolvers, tile_queries,
};
use serde_json::{Value, json};
use std::collections::HashSet;

fn catalog() -> Catalog {
    let msg = load("inputs/furnitureAssets.json");
    Catalog::from_message(&msg).expect("the recorded catalog builds")
}

fn grids() -> SheetGrids {
    SheetGrids::from_json(&load("inputs/sheetGrids.json"))
}

fn real_layout(zone: &str) -> OfficeLayout {
    let raw = load(&format!("inputs/layout-{zone}.json"));
    accept_layout(&raw).unwrap_or_else(|| panic!("layout {zone} accepted"))
}

fn inst_json(i: &FurnitureInstance) -> Value {
    let mut o = json!({"spriteId": i.sprite_id, "width": i.width, "height": i.height, "x": i.x, "y": i.y, "zY": i.z_y});
    if i.mirrored {
        o["mirrored"] = true.into();
    }
    if i.flipped_vertically {
        o["flippedVertically"] = true.into();
    }
    if i.flipped_diagonally {
        o["flippedDiagonally"] = true.into();
    }
    for (k, v) in [
        ("angle", i.angle),
        ("artWidth", i.art_width),
        ("artHeight", i.art_height),
        ("opacity", i.opacity),
    ] {
        if let Some(v) = v {
            o[k] = v.into();
        }
    }
    o
}

fn sheet_json(i: &SheetInstance) -> Value {
    json!({"ref": {"sheet": i.cell.sheet, "row": i.cell.row, "col": i.cell.col}, "x": i.x, "y": i.y, "zY": i.z_y})
}

fn assert_instances(ctx: &str, got: &[FurnitureInstance], want: &Value) {
    let want = want
        .as_array()
        .unwrap_or_else(|| panic!("{ctx}: expectation is not a list"));
    assert_eq!(got.len(), want.len(), "{ctx}: instance count");
    for (n, (g, w)) in got.iter().zip(want).enumerate() {
        assert_json_eq(&format!("{ctx}[{n}]"), &inst_json(g), w);
    }
}

fn ground_json(c: Option<SheetCellRef>) -> Value {
    c.map_or(Value::Null, |c| json!([c.sheet, c.row, c.col]))
}

fn orientation_json(o: Orientation) -> Value {
    json!({"flipX": o.flip_x, "flipY": o.flip_y, "angle": o.angle})
}

/// SHAREDLOGIC-16: the catalog from the real `loadAssetBundle` output (1805 rows, 6 groups, 2
/// onState pairs) equals the TS, entry by entry.
#[test]
fn sharedlogic_16_catalog_from_the_real_bundle() {
    let c = catalog();
    let root = load("sharedlogic/catalog.json");
    assert_eq!(c.len() as u64, root["catalogSize"].as_u64().unwrap());
    assert_eq!(c.len(), 1805);
    assert!(root["duplicateIds"].as_array().unwrap().is_empty());
    let want_groups = cases(&root, "animationGroups");
    let got: Vec<_> = c.animation_groups().collect();
    assert_eq!(got.len(), 6);
    assert_eq!(got.len(), want_groups.len());
    for ((g, frames), w) in got.iter().zip(want_groups) {
        assert_eq!(*g, w["group"].as_str().unwrap());
        let wf = w["frames"].as_array().unwrap();
        assert_eq!(frames.len(), wf.len(), "{g}");
        for (a, b) in frames.iter().zip(wf) {
            assert_eq!(
                (a.id.as_str(), a.duration_ms),
                (b["id"].as_str().unwrap(), b["durationMs"].as_f64().unwrap())
            );
        }
    }
    let on_pairs = ["LAPTOP_FRONT_OFF", "PC_FRONT_OFF"];
    assert_eq!(
        on_pairs
            .iter()
            .filter(|id| c.get(id).and_then(|e| e.on_state.as_ref()).is_some())
            .count(),
        2
    );
    let with_on = load("inputs/furnitureAssets.json")["catalog"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r.get("onState").is_some())
        .count();
    assert_eq!(with_on, 2);
    for case in cases(&root, "getCatalogEntry") {
        let id = case["input"].as_str().unwrap();
        match (c.get(id), case["expect"].is_null()) {
            (None, true) => {}
            (Some(e), false) => assert_json_eq(
                &format!("getCatalogEntry({id})"),
                &e.to_json(),
                &case["expect"],
            ),
            (g, _) => panic!("getCatalogEntry({id}): got {g:?}, want {}", case["expect"]),
        }
    }
    // Every row of the wire payload produced the entry the TS builds (first row of an id wins).
    let msg = load("inputs/furnitureAssets.json");
    let mut seen = HashSet::new();
    for row in msg["catalog"].as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        if !seen.insert(id) {
            continue;
        }
        let e = c.get(id).unwrap();
        assert_eq!(
            (e.width, e.height),
            (
                row["width"].as_f64().unwrap(),
                row["height"].as_f64().unwrap()
            ),
            "{id}"
        );
        assert_eq!(
            e.can_sit_on,
            row["canSitOn"].as_bool().unwrap_or(false),
            "{id}"
        );
        assert_eq!(
            e.sit_facing.map(i64::from),
            row["sitFacing"].as_i64(),
            "{id}"
        );
        assert_eq!(e.decal, row["decal"].as_bool().unwrap_or(false), "{id}");
        assert_eq!(e.on_state.as_deref(), row["onState"].as_str(), "{id}");
        assert_eq!(
            e.action.is_some(),
            row.get("action").is_some_and(|a| !a.is_null()),
            "{id}"
        );
        assert_eq!(
            c.sprite_ref(id).is_some(),
            msg["spriteRefs"].get(id).is_some(),
            "{id}"
        );
    }
    assert_eq!(
        layout::Catalog::from_message(&json!({"catalog": []})).unwrap_err(),
        layout::CatalogError::Empty
    );
}

/// The TS writes `backgroundTiles: 0` explicitly after scaling air rows away; a missing one means
/// the same (`?? 0`), and `CatalogEntry` stores a plain count. Normalise the zero out of the
/// expectation.
fn without_zero_air(v: &Value) -> Value {
    let mut v = v.clone();
    if v.get("backgroundTiles").and_then(Value::as_f64) == Some(0.0) {
        v.as_object_mut().unwrap().remove("backgroundTiles");
    }
    v
}

fn placement(v: &Value) -> PlacedFurniture {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("placement {v}: {e}"))
}

/// SHAREDLOGIC-17/18: `entryFor` over 320 resized and turned variants and the resolvers over 594
/// synthetic placements.
#[test]
fn sharedlogic_17_18_entry_for_and_resolvers() {
    let c = catalog();
    let root = load("sharedlogic/catalog.json");
    for case in cases(&root, "entryFor") {
        let item = placement(&case["input"]["item"]);
        let got = layout::entry_for(&c, &item).map(|e| e.to_json());
        match (got, case["expect"].is_null()) {
            (None, true) => {}
            (Some(g), false) => assert_json_eq(
                &format!("entryFor({})", case["input"]),
                &g,
                &without_zero_air(&case["expect"]),
            ),
            (g, _) => panic!(
                "entryFor({}): got {g:?}, want {}",
                case["input"], case["expect"]
            ),
        }
    }
    let syn = load("sharedlogic/layout_synthetic.json");
    let items: std::collections::HashMap<String, PlacedFurniture> = cases(&syn, "furniture")
        .iter()
        .map(|f| (f["uid"].as_str().unwrap().to_owned(), placement(f)))
        .collect();
    let mut n = 0;
    let mut unknown = 0;
    for case in cases(&root, "resolvers") {
        let item = &items[case["input"]["uid"].as_str().unwrap()];
        let entry = layout::entry_for(&c, item);
        let Some(e) = case["expect"]
            .as_object()
            .filter(|_| !case["expect"].is_null())
        else {
            assert!(entry.is_none(), "{}", case["input"]);
            unknown += 1;
            continue;
        };
        let entry = entry.expect("entry");
        let ctx = case["input"].to_string();
        assert_json_eq(&ctx, &entry.to_json(), &without_zero_air(&e["entryFor"]));
        assert_eq!(
            resolvers::resolve_can_sit_on(item, Some(&entry)),
            e["resolveCanSitOn"],
            "{ctx}"
        );
        assert_eq!(
            f64::from(resolvers::resolve_sit_facing(item, Some(&entry))),
            e["resolveSitFacing"].as_f64().unwrap(),
            "{ctx}"
        );
        assert_eq!(
            resolvers::resolve_pet_can_sit_on(item, Some(&entry)),
            e["resolvePetCanSitOn"],
            "{ctx}"
        );
        assert_eq!(
            resolvers::resolve_can_walk_over(item, Some(&entry)),
            e["resolveCanWalkOver"],
            "{ctx}"
        );
        assert_eq!(
            f64::from(resolvers::resolve_background_tiles(item, Some(&entry))),
            e["resolveBackgroundTiles"].as_f64().unwrap(),
            "{ctx}"
        );
        assert_eq!(
            resolvers::resolve_on_state(item, Some(&entry)),
            e["resolveOnState"].as_str().unwrap(),
            "{ctx}"
        );
        let action = resolvers::effective_action(item, Some(&entry));
        let action_json = action.map_or(Value::Null, |a| serde_json::to_value(a).unwrap());
        assert_json_eq(&ctx, &action_json, &e["effectiveAction"]);
        assert_eq!(
            resolvers::is_click_action(action),
            e["isClickAction"],
            "{ctx}"
        );
        n += 1;
    }
    assert_eq!(
        (n, unknown, n + unknown),
        (566, 28, 594),
        "unknown ids resolve to nothing"
    );
}

/// SHAREDLOGIC-21: `animationFrameAt` for every frame id of every group at twenty clock values,
/// including negative, NaN and 2^53.
#[test]
fn sharedlogic_21_animation_timeline() {
    let c = catalog();
    let root = load("sharedlogic/catalog.json");
    let elapsed: Vec<f64> = root["elapsedMs"]
        .as_array()
        .unwrap()
        .iter()
        .map(pa_shared::js::to_number)
        .collect();
    let mut n = 0;
    for row in cases(&root, "animationFrameAt") {
        let id = row["id"].as_str().unwrap();
        for (t, want) in elapsed.iter().zip(row["results"].as_array().unwrap()) {
            assert_eq!(
                layout::animation_frame_at(&c, id, *t),
                want.as_str(),
                "animationFrameAt({id}, {t})"
            );
            n += 1;
        }
    }
    assert!(n >= 300);
    for case in cases(&root, "animationFrameAtUnknown") {
        assert_eq!(
            layout::animation_frame_at(&c, case["input"].as_str().unwrap(), 100.0),
            None
        );
    }
    // 8.5: the goldfish cycles at 200 ms each (period 600) and a lookup by membership works.
    assert_eq!(
        layout::animation_frame_at(&c, "GOLDFISH_2", 0.0),
        Some("GOLDFISH_1")
    );
    assert_eq!(
        layout::animation_frame_at(&c, "GOLDFISH_1", 450.0),
        Some("GOLDFISH_3")
    );
    assert_eq!(
        layout::animation_next_change_ms(&c, "GOLDFISH_1", 50.0),
        Some(150.0)
    );
}

fn check_layout_family(zone: &str) {
    let l = real_layout(zone);
    let g = grids();
    let c = catalog();
    let root = load(&format!("sharedlogic/layout_{zone}.json"));
    assert_eq!(u64::from(l.cols), root["meta"]["cols"].as_u64().unwrap());
    assert_eq!(
        l.furniture.len() as u64,
        root["meta"]["counts"]["furniture"].as_u64().unwrap()
    );
    assert_eq!(
        l.decals.as_ref().map_or(0, Vec::len) as u64,
        root["meta"]["counts"]["decals"].as_u64().unwrap()
    );
    assert_eq!(
        l.texts.as_ref().map_or(0, Vec::len) as u64,
        root["meta"]["counts"]["texts"].as_u64().unwrap()
    );
    assert_eq!(
        l.images.as_ref().map_or(0, Vec::len) as u64,
        root["meta"]["counts"]["images"].as_u64().unwrap()
    );

    // layoutToTileMap
    let tm = layout::layout_to_tile_map(&l);
    let want = root["tileMap"].as_array().unwrap();
    assert_eq!(tm.len(), want.len());
    for (r, (grow, wrow)) in tm.iter().zip(want).enumerate() {
        let w: Vec<i64> = wrow
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        let got: Vec<i64> = grow
            .iter()
            .map(|t| i64::from(t.expect("tile present")))
            .collect();
        assert_eq!(got, w, "{zone} tile row {r}");
    }

    // groundCellRef for every cell through the layout's own floorSets/tileFloorSet
    let refs = root["groundCellRef"].as_array().unwrap();
    assert_eq!(refs.len(), l.tiles.len());
    let mut painted = 0;
    for (i, w) in refs.iter().enumerate() {
        let got = ground_json(layout::ground_cell_ref(&l, &g, i));
        assert_json_eq(&format!("{zone} groundCellRef[{i}]"), &got, w);
        painted += usize::from(!got.is_null());
    }
    assert!(painted > 0);

    // cellOrientation of every distinct tileFlip value
    for (mask, want) in root["tileFlipOrientations"].as_object().unwrap() {
        let m: f64 = mask.parse().unwrap();
        assert_json_eq(
            &format!("{zone} tileFlip {mask}"),
            &orientation_json(layout::cell_orientation(m)),
            want,
        );
    }
    let flips = l
        .tile_flip
        .as_ref()
        .map_or(0, |v| v.iter().flatten().filter(|m| **m != 0.0).count());
    if zone == "uponu" {
        assert_eq!(flips, 98, "98 flipped ground cells");
    }

    // decals, furniture (all placements off, then every ON variant switched on), walls
    assert_instances(
        &format!("{zone} decals"),
        &layout::decal_instances(&l, &c),
        &root["decalInstances"],
    );
    assert_instances(
        &format!("{zone} furniture off"),
        &layout::furniture_instances(&l.furniture, &c),
        &root["furnitureInstances_allOff"],
    );
    let on: HashSet<String> = root["onStateUids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u.as_str().unwrap().to_owned())
        .collect();
    let derived_on: HashSet<String> = l
        .furniture
        .iter()
        .filter(|f| layout::entry_for(&c, f).is_some_and(|e| e.on_state.is_some()))
        .map(|f| f.uid.clone())
        .collect();
    assert_eq!(
        on, derived_on,
        "{zone}: the placements that have an ON variant"
    );
    if root["furnitureInstances_onStateApplied"].is_null() {
        assert!(on.is_empty());
    } else {
        let build = layout::rebuild_furniture(&l, &c, &on).expect("catalog loaded");
        assert_instances(
            &format!("{zone} furniture on"),
            &build.instances,
            &root["furnitureInstances_onStateApplied"],
        );
    }
    let names = l.wall_sets.clone().unwrap_or_default();
    let walls = l.walls.as_ref();
    let edges = walls.map_or(Vec::new(), |w| {
        layout::wall_edge_instances(w, l.cols as usize, l.rows as usize, &names, &g)
    });
    let want_edges = root["wallEdgeInstances"].as_array().unwrap();
    assert_eq!(edges.len(), want_edges.len(), "{zone} wall edges");
    for (n, (a, b)) in edges.iter().zip(want_edges).enumerate() {
        assert_json_eq(&format!("{zone} wallEdge[{n}]"), &sheet_json(a), b);
    }
    match (
        walls.and_then(|w| w.faces.as_ref()),
        root["wallFaceInstances"].as_array(),
    ) {
        (Some(f), Some(want)) => {
            let got = layout::wall_face_instances(f, l.cols as usize, l.rows as usize, &names, &g);
            assert_eq!(got.len(), want.len(), "{zone} wall faces");
            for (n, (a, b)) in got.iter().zip(want).enumerate() {
                assert_json_eq(&format!("{zone} wallFace[{n}]"), &sheet_json(a), b);
            }
        }
        (None, None) => {}
        (f, w) => panic!("{zone}: faces {} vs {}", f.is_some(), w.is_some()),
    }
    let w = walls.expect("walls");
    let masks = root["latticeMasks"].as_array().unwrap();
    let (cols, rows) = (l.cols as usize, l.rows as usize);
    assert_eq!(masks.len(), (cols + 1) * (rows + 1));
    for (i, m) in masks.iter().enumerate() {
        let got = layout::lattice_mask(w, cols, rows, i % (cols + 1), i / (cols + 1));
        assert_eq!(
            u64::from(got),
            m.as_u64().unwrap(),
            "{zone} latticeMask[{i}]"
        );
    }
}

/// SHAREDLOGIC-10..15, 19, 20: uponu, raceway and monza end to end. render.md 8.1 rows: the same
/// numbers as the TS over every bundled map.
#[test]
fn sharedlogic_10_to_20_real_layouts_uponu() {
    check_layout_family("uponu");
}

#[test]
fn sharedlogic_10_to_20_real_layouts_raceway() {
    check_layout_family("raceway");
}

#[test]
fn sharedlogic_10_to_20_real_layouts_monza() {
    check_layout_family("monza");
}

/// 8.5: facts measured on the recorded maps.
#[test]
fn sharedlogic_10_observable_facts_of_the_bundled_maps() {
    let u = real_layout("uponu");
    assert_eq!((u.cols, u.rows), (56, 57));
    assert_eq!(u.furniture.len(), 165);
    assert_eq!(u.decals.as_ref().unwrap().len(), 121);
    assert!(
        u.tiles.iter().all(|t| *t != layout::VOID),
        "uponu has no VOID cell"
    );
    assert_eq!(
        u.floor_sets.as_deref().unwrap(),
        [
            "decal-overworld",
            "decal-roads",
            "floor-endesga",
            "floor-metro-endesga"
        ]
    );
    assert_eq!(u.wall_sets.as_deref().unwrap(), ["wall-metro-endesga"]);
    let actions = u
        .tile_actions
        .as_ref()
        .unwrap()
        .iter()
        .flatten()
        .filter(|a| a.kind == "meetingRoom")
        .count();
    assert_eq!(actions, 960);
    let r = real_layout("raceway");
    assert_eq!(r.tiles.iter().filter(|t| **t == layout::VOID).count(), 243);
    assert_eq!(r.decals.as_ref().unwrap().len(), 4450);
    assert_eq!(r.laps, Some(3));
    let m = real_layout("monza");
    assert_eq!((m.decals.as_ref().unwrap().len(), m.laps), (3811, Some(3)));
}

/// SHAREDLOGIC-12..15, 20: 594 synthetic placements, 80 decals, hand-built walls and a ground
/// sweep; unknown ids, overlapping stacks, rotated and resized pieces.
#[test]
fn sharedlogic_12_to_20_synthetic_layouts() {
    let c = catalog();
    let g = grids();
    let root = load("sharedlogic/layout_synthetic.json");
    let furniture: Vec<PlacedFurniture> = cases(&root, "furniture").iter().map(placement).collect();
    assert_instances(
        "synthetic off",
        &layout::furniture_instances(&furniture, &c),
        &root["furnitureInstances_allOff"],
    );
    let mut l = layout::default_layout();
    l.furniture = furniture.clone();
    let on: HashSet<String> = furniture
        .iter()
        .filter(|f| layout::entry_for(&c, f).is_some_and(|e| e.on_state.is_some()))
        .map(|f| f.uid.clone())
        .collect();
    let build = layout::rebuild_furniture(&l, &c, &on).unwrap();
    assert_instances(
        "synthetic on",
        &build.instances,
        &root["furnitureInstances_onStateApplied"],
    );
    let decals: Vec<layout::PlacedDecal> = cases(&root, "decals")
        .iter()
        .map(|d| serde_json::from_value(d.clone()).unwrap())
        .collect();
    assert_eq!(decals.len(), 80);
    let mut dl = layout::default_layout();
    dl.decals = Some(decals);
    assert_instances(
        "synthetic decals",
        &layout::decal_instances(&dl, &c),
        &root["decalInstances"],
    );

    let w = &root["walls"];
    let (cols, rows) = (
        w["cols"].as_u64().unwrap() as usize,
        w["rows"].as_u64().unwrap() as usize,
    );
    let names: Vec<String> = w["setNames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect();
    let edges_of = |walls: &Value, names: &[String]| {
        let we: layout::WallEdges = serde_json::from_value(walls.clone()).unwrap();
        (layout::wall_edge_instances(&we, cols, rows, names, &g), we)
    };
    let assert_sheet = |ctx: &str, got: &[SheetInstance], want: &Value| {
        let want = want.as_array().unwrap();
        assert_eq!(got.len(), want.len(), "{ctx}");
        for (a, b) in got.iter().zip(want) {
            assert_json_eq(ctx, &sheet_json(a), b);
        }
    };
    let (e, we) = edges_of(&w["derived"]["walls"], &names);
    assert_sheet("derived", &e, &w["derived"]["edge"]);
    for (i, m) in w["derived"]["masks"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            u64::from(layout::lattice_mask(
                &we,
                cols,
                rows,
                i % (cols + 1),
                i / (cols + 1)
            )),
            m.as_u64().unwrap(),
            "derived mask {i}"
        );
    }
    let (e, _) = edges_of(&w["authored"]["walls"], &names);
    assert_sheet("authored", &e, &w["authored"]["edge"]);
    let (e, faced) = edges_of(&w["faced"]["walls"], &names);
    assert_sheet("faced edges", &e, &w["faced"]["edge"]);
    let faces = layout::wall_face_instances(faced.faces.as_ref().unwrap(), cols, rows, &names, &g);
    assert_sheet("faces", &faces, &w["faced"]["face"]);
    assert_eq!(faces.len(), 1, "an unknown piece (9999) draws nothing");
    let (e, _) = edges_of(&w["derived"]["walls"], &["no-such-set".to_owned()]);
    assert!(e.is_empty() && w["unknownSetNames"]["edge"].as_array().unwrap().is_empty());
    assert!(
        layout::wall_edge_instances(&we, cols, rows, &names, &SheetGrids::default()).is_empty(),
        "no sheets, no walls"
    );

    let sweep = cases(&root, "groundCellRefSweep");
    assert_eq!(sweep.len(), 105);
    for case in sweep {
        let set = case["input"]["set"].as_str();
        let id = case["input"]["localId"].as_f64().unwrap() as i64;
        let got = ground_json(layout::ground_cell_ref_for(&g, set, id));
        let want = if case["expect"].is_null() {
            Value::Null
        } else {
            json!([
                case["expect"]["sheet"],
                case["expect"]["row"],
                case["expect"]["col"]
            ])
        };
        assert_json_eq(&format!("ground {}", case["input"]), &got, &want);
    }
}

/// SHAREDLOGIC-10: the pre-layout default and the WIRE-20 gate.
#[test]
fn sharedlogic_10_default_layout_and_wire_20_gate() {
    let root = load("sharedlogic/layout_defaults.json");
    let want = &root["createDefaultLayout"];
    let d = layout::default_layout();
    let got = serde_json::to_value(&d).unwrap();
    assert_json_eq("createDefaultLayout", &got, want);
    for case in cases(&root, "emptyZoneMap") {
        let (c, r) = (
            case["input"]["cols"].as_u64().unwrap() as u32,
            case["input"]["rows"].as_u64().unwrap() as u32,
        );
        if case["expect"].is_null() || case["expect"].get("throws").is_some() {
            continue;
        }
        assert_json_eq(
            &format!("emptyZoneMap({c},{r})"),
            &serde_json::to_value(layout::empty_zone_map(c, r)).unwrap(),
            &case["expect"],
        );
    }
    // WIRE-20: only version 3, every other value (and no layout at all) is ignored.
    let mut l = load("inputs/layout-uponu.json");
    assert!(accept_layout(&l).is_some());
    for v in [
        json!(1),
        json!(2),
        json!(4),
        json!(0),
        json!(null),
        json!("3"),
        json!(3.0001),
    ] {
        l["version"] = v.clone();
        assert!(accept_layout(&l).is_none(), "version {v} must be refused");
    }
    assert!(accept_layout(&json!(null)).is_none());
}

/// SHAREDLOGIC-22: `isSeatTile`, `actionAt`, `applianceAt`, `meetingRoomNameAt` over every tile of
/// the three maps (with the ON variants applied) and the synthetic television placements.
#[test]
fn sharedlogic_22_tile_queries() {
    let c = catalog();
    let root = load("sharedlogic/scene_queries.json");
    let run = |label: &str, l: &OfficeLayout, placements: &[PlacedFurniture], q: &Value| {
        let (c0, c1) = (
            q["queriedRange"]["cols"][0].as_i64().unwrap() as i32,
            q["queriedRange"]["cols"][1].as_i64().unwrap() as i32,
        );
        let (r0, r1) = (
            q["queriedRange"]["rows"][0].as_i64().unwrap() as i32,
            q["queriedRange"]["rows"][1].as_i64().unwrap() as i32,
        );
        let seats: HashSet<(i32, i32)> = q["isSeatTile_true"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p[0].as_i64().unwrap() as i32, p[1].as_i64().unwrap() as i32))
            .collect();
        let actions: std::collections::HashMap<(i32, i32), &Value> = q["actionAt_nonNull"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    (
                        a["col"].as_i64().unwrap() as i32,
                        a["row"].as_i64().unwrap() as i32,
                    ),
                    &a["result"],
                )
            })
            .collect();
        let appliances: std::collections::HashMap<(i32, i32), &Value> = q["applianceAt_nonNull"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    (
                        a["col"].as_i64().unwrap() as i32,
                        a["row"].as_i64().unwrap() as i32,
                    ),
                    &a["result"],
                )
            })
            .collect();
        let names: std::collections::HashMap<(i32, i32), &str> = q["meetingRoomNameAt_defined"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    (
                        a["col"].as_i64().unwrap() as i32,
                        a["row"].as_i64().unwrap() as i32,
                    ),
                    a["name"].as_str().unwrap(),
                )
            })
            .collect();
        let mut n = 0;
        for row in r0..=r1 {
            for col in c0..=c1 {
                assert_eq!(
                    tile_queries::is_seat_tile(placements, &c, col, row),
                    seats.contains(&(col, row)),
                    "{label} isSeatTile({col},{row})"
                );
                match (
                    tile_queries::action_at(placements, &c, col, row),
                    actions.get(&(col, row)),
                ) {
                    (None, None) => {}
                    (Some(a), Some(w)) => {
                        assert_eq!(
                            (i64::from(a.col), i64::from(a.row)),
                            (w["col"].as_i64().unwrap(), w["row"].as_i64().unwrap()),
                            "{label} actionAt({col},{row})"
                        );
                        assert_json_eq(
                            &format!("{label} action"),
                            &serde_json::to_value(a.action).unwrap(),
                            &w["action"],
                        );
                        assert_eq!(a.name, w["name"].as_str(), "{label} name at ({col},{row})");
                    }
                    (g, w) => panic!("{label} actionAt({col},{row}): got {g:?}, want {w:?}"),
                }
                assert_eq!(
                    tile_queries::appliance_at(placements, &c, col, row),
                    appliances.get(&(col, row)).map(|w| (
                        w["col"].as_i64().unwrap() as i32,
                        w["row"].as_i64().unwrap() as i32
                    )),
                    "{label} applianceAt({col},{row})"
                );
                assert_eq!(
                    tile_queries::meeting_room_name_at(l, col, row),
                    names.get(&(col, row)).copied(),
                    "{label} meetingRoomNameAt({col},{row})"
                );
                n += 1;
            }
        }
        assert!(n > 100);
    };
    for zone in ["uponu", "raceway", "monza"] {
        let l = real_layout(zone);
        let q = &root[format!("{zone}_allOff")];
        run(&format!("{zone} off"), &l, &l.furniture, q);
        if zone == "uponu" {
            let on: HashSet<String> = l
                .furniture
                .iter()
                .filter(|f| layout::entry_for(&c, f).is_some_and(|e| e.on_state.is_some()))
                .map(|f| f.uid.clone())
                .collect();
            let placed = layout::overlay_on_state(&l, &c, &on);
            run("uponu on", &l, &placed, &root["uponu_onStateApplied"]);
        }
    }
    let tv: Vec<PlacedFurniture> = cases(&root, "synthetic_tv_placements")
        .iter()
        .map(placement)
        .collect();
    let mut l = layout::default_layout();
    l.furniture = tv.clone();
    let q = &root["synthetic_tv"];
    run("synthetic tv", &l, &tv, q);
    assert_eq!(ApplianceKind::parse("coffee"), Some(ApplianceKind::Coffee));
}
