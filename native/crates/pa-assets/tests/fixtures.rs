//! Golden tables from the TypeScript original (`native/oracle/pa-assets/gen.sh`) and real art:
//! sheet cell rects, mirror and shift, tileset frames, the ids and images the loading phase asks
//! for, and what the packer wrote into the pages.

mod common;

use std::collections::HashMap;
use std::path::PathBuf;

use common::{fixtures, served};
use pa_assets::sets::{named_sets, parse_manifest, parse_sets_json};
use pa_assets::{
    ArtStore, AtlasRef, FrameLookup, LoadedTileset, PageUpload, SheetGeom, loader::ids_to_prefetch,
};
use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};
use pa_shared::layout::{Catalog, SheetCellRef, SheetGrid, SheetGrids, accept_layout};
use serde_json::Value;

fn load(name: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}

fn input(name: &str) -> Value {
    let p = fixtures().join("inputs").join(name);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}

fn png(rel: &str) -> RgbaImage {
    decode_png(&served(rel), DecodeOpts::default()).unwrap()
}

/// What the GPU pages would hold: uploads applied to CPU copies, for reading pixels back.
#[derive(Default)]
struct Pages(HashMap<u32, Vec<u8>>);

impl Pages {
    fn apply(&mut self, ups: &[PageUpload]) {
        for u in ups {
            let page = self
                .0
                .entry(u.page)
                .or_insert_with(|| vec![0; 1024 * 1024 * 4]);
            assert_eq!(u.rgba.len(), (u.rect.w * u.rect.h * 4) as usize);
            for y in 0..u.rect.h {
                let dst = (((u.rect.y + y) * 1024 + u.rect.x) * 4) as usize;
                let src = (y * u.rect.w * 4) as usize;
                page[dst..dst + (u.rect.w * 4) as usize]
                    .copy_from_slice(&u.rgba[src..src + (u.rect.w * 4) as usize]);
            }
        }
    }
    fn px(&self, f: AtlasRef, x: i64, y: i64) -> [u8; 4] {
        let p = &self.0[&f.page];
        let i = (((i64::from(f.y) + y) * 1024 + i64::from(f.x) + x) * 4) as usize;
        [p[i], p[i + 1], p[i + 2], p[i + 3]]
    }
    fn frame(&self, f: AtlasRef) -> Vec<[u8; 4]> {
        let mut v = Vec::new();
        for y in 0..i64::from(f.h) {
            for x in 0..i64::from(f.w) {
                v.push(self.px(f, x, y));
            }
        }
        v
    }
}

fn region(img: &RgbaImage, x: u32, y: u32, w: u32, h: u32) -> Vec<[u8; 4]> {
    let mut v = Vec::new();
    for yy in y..y + h {
        for xx in x..x + w {
            v.push(img.get(xx, yy));
        }
    }
    v
}

// ---- render.md 8.1: sheetCellFrame / sheetRowFrame -------------------------------------------------------

#[test]
fn render_15_sheet_cell_rects_mirror_and_shift_equal_the_typescript() {
    let f = load("cells.json");
    for g in f["geometry"].as_array().unwrap() {
        let geom = SheetGeom::new(
            g["w"].as_u64().unwrap() as u32,
            g["h"].as_u64().unwrap() as u32,
            g["fw"].as_u64().unwrap() as u32,
            g["fh"].as_u64().unwrap() as u32,
        );
        assert_eq!(
            (u64::from(geom.cols), u64::from(geom.rows)),
            (g["cols"].as_u64().unwrap(), g["rows"].as_u64().unwrap()),
            "{}",
            g["name"]
        );
    }
    let geoms: HashMap<&str, SheetGeom> = f["geometry"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            (
                g["name"].as_str().unwrap(),
                SheetGeom::new(
                    g["w"].as_u64().unwrap() as u32,
                    g["h"].as_u64().unwrap() as u32,
                    g["fw"].as_u64().unwrap() as u32,
                    g["fh"].as_u64().unwrap() as u32,
                ),
            )
        })
        .collect();
    let (mut checked, mut skipped) = (0, 0);
    for r in f["cell"].as_array().unwrap() {
        // A fractional direction cannot come from the wire (the schema field is a uint8).
        let Some(dir) = r["dir"]
            .as_i64()
            .filter(|_| r["dir"].is_i64() || r["dir"].as_f64().is_some_and(|d| d.fract() == 0.0))
        else {
            skipped += 1;
            continue;
        };
        let g = &geoms[r["g"].as_str().unwrap()];
        let c = g.cell(
            dir as i32,
            r["col"].as_i64().unwrap(),
            r["seated"].as_bool().unwrap(),
        );
        let want = (
            r["x"].as_u64().unwrap() as u32,
            r["y"].as_u64().unwrap() as u32,
            r["w"].as_u64().unwrap() as u32,
            r["h"].as_u64().unwrap() as u32,
        );
        assert_eq!(c.src, want, "{r}");
        assert_eq!(c.mirror, r["mirror"].as_bool().unwrap(), "{r}");
        assert_eq!(u64::from(c.shift_y), r["shiftY"].as_u64().unwrap(), "{r}");
        checked += 1;
    }
    assert!(checked > 3000, "{checked} cell rows checked");
    let fractional = f["cell"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["dir"].as_f64().is_some_and(|d| d.fract() != 0.0))
        .count();
    assert_eq!(
        skipped, fractional,
        "only the fractional directions are skipped"
    );
    for r in f["layer"].as_array().unwrap() {
        let g = &geoms[r["g"].as_str().unwrap()];
        let c = g.layer(r["row"].as_i64().unwrap(), r["col"].as_i64().unwrap());
        assert_eq!(
            c.src,
            (
                r["x"].as_u64().unwrap() as u32,
                r["y"].as_u64().unwrap() as u32,
                r["w"].as_u64().unwrap() as u32,
                r["h"].as_u64().unwrap() as u32
            ),
            "{r}"
        );
        assert!(!c.mirror && c.shift_y == 0);
    }
}

// ---- render.md 8.1: sheetFrame ---------------------------------------------------------------------------

#[test]
fn render_09_tileset_cell_rects_equal_the_typescript() {
    let f = load("sheet_frame.json");
    let mut grids: HashMap<&str, (SheetGrid, u32, u32)> = HashMap::new();
    for c in f["configs"].as_array().unwrap() {
        let n = |k: &str| c[k].as_u64().unwrap() as u32;
        grids.insert(
            c["name"].as_str().unwrap(),
            (
                SheetGrid {
                    columns: n("cols"),
                    rows: n("rows"),
                    tile_w: n("tileW"),
                    tile_h: n("tileH"),
                    spacing: n("spacing"),
                    margin: n("margin"),
                },
                n("w"),
                n("h"),
            ),
        );
    }
    let mut some = 0;
    for r in f["rows"].as_array().unwrap() {
        let (g, w, h) = grids[r["sheet"].as_str().unwrap()];
        let got = g.frame(
            r["row"].as_u64().unwrap() as u32,
            r["col"].as_u64().unwrap() as u32,
            w,
            h,
        );
        let want = r["rect"].as_object().map(|o| {
            let n = |k: &str| o[k].as_u64().unwrap() as u32;
            (n("x"), n("y"), n("w"), n("h"))
        });
        assert_eq!(got, want, "{r}");
        some += usize::from(want.is_some());
    }
    assert!(
        some > 1000,
        "{some} drawable cells compared, the rest are the None cases"
    );
}

#[test]
fn render_09_grids_of_the_served_sheets_equal_the_recorded_rows() {
    let sets = parse_sets_json(&input("sets.json"));
    let want = SheetGrids::from_json(&input("sheetGrids.json"));
    let mut got = SheetGrids::default();
    for e in &sets.entries {
        let img = png(&format!("tiled/{}", e.img));
        got.merge([(e.name.clone(), e.grid(img.height))]);
    }
    assert_eq!(got.by_sheet.len(), 11);
    for (name, w) in &want.by_sheet {
        let g = got.get(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(
            (g.columns, g.rows, g.tile_w, g.tile_h),
            (w.columns, w.rows, w.tile_w, w.tile_h),
            "{name}"
        );
    }
    assert_eq!(sets.atlas_manifest_path(), "png/baked/atlas-furniture.json");
}

// ---- http.md 3.10a / render.md 3.17: what the loading phase asks for -------------------------------------------

#[test]
fn http_39_the_ids_images_and_sets_a_map_asks_for_equal_the_typescript() {
    let f = load("prefetch.json");
    let assets = input("furnitureAssets.json");
    let catalog = Catalog::from_message(&assets).unwrap();
    let store = ArtStore::new();
    store.on_asset_msg(&pa_wire::ServerMsg::FurnitureAssetsLoaded(assets));
    for zone in ["uponu", "raceway", "monza"] {
        let want = &f["maps"][zone];
        let layout = accept_layout(&input(&format!("layout-{zone}.json"))).unwrap();
        let ids = ids_to_prefetch(&layout, &catalog);
        let want_ids: Vec<&str> = want["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            ids.iter().map(String::as_str).collect::<Vec<_>>(),
            want_ids,
            "{zone} ids"
        );
        let images = store.ref_images_wanted(ids.iter().map(String::as_str));
        let want_images: Vec<&str> = want["images"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            images.iter().map(String::as_str).collect::<Vec<_>>(),
            want_images,
            "{zone} images"
        );
        let sets = named_sets(&layout);
        let want_sets: Vec<&str> = want["namedSets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            sets.iter().map(String::as_str).collect::<Vec<_>>(),
            want_sets,
            "{zone} sets"
        );
    }
}

// ---- the packer, on real art -----------------------------------------------------------------------------------

fn register_char(store: &ArtStore, id: &str, rows: Option<u32>) -> RgbaImage {
    let mut img = png(&format!("art/character/{id}.png"));
    if let Some(r) = rows {
        img.height = r * 32;
        img.pixels.truncate((img.width * img.height * 4) as usize);
    }
    store.register_sheet(id, img.clone(), 16, 32, None);
    img
}

#[test]
fn render_12_every_served_character_and_pet_cell_is_packed_as_it_is_in_the_sheet() {
    let store = ArtStore::new();
    let mut pages = Pages::default();
    let mut imgs = Vec::new();
    for i in 0..7 {
        let id = format!("char_{i}");
        imgs.push((id.clone(), register_char(&store, &id, None), 16u32, 32u32));
    }
    for (kind, n) in [("dog", 2), ("cat", 2), ("bird", 2)] {
        for i in 0..n {
            let id = format!("{kind}_{i}");
            let img = png(&format!("art/pet/{id}.png"));
            store.register_sheet(&id, img.clone(), 16, 16, None);
            imgs.push((id, img, 16, 16));
        }
    }
    // Direction numbers: DOWN 0, LEFT 1, RIGHT 2, UP 3 -> rows 0, 3, 2, 1
    let row_of = [0u32, 3, 2, 1];
    let mut cells = 0;
    for (id, img, fw, fh) in &imgs {
        let cols = img.width / fw;
        for dir in 0..4i32 {
            for col in 0..cols {
                let c = store.cell(id, dir, col, false).unwrap();
                assert!(!c.mirror && c.shift_y == 0);
                pages.apply(&store.take_uploads());
                let want = region(img, col * fw, row_of[dir as usize] * fh, *fw, *fh);
                assert_eq!(pages.frame(c.frame), want, "{id} dir {dir} col {col}");
                cells += 1;
            }
        }
    }
    assert!(cells >= 7 * 4 * 7 + 6 * 4 * 8, "{cells} cells");
}

#[test]
fn render_15_a_three_row_sheet_draws_left_as_right_mirrored() {
    let store = ArtStore::new();
    let mut pages = Pages::default();
    let img = register_char(&store, "char_0", Some(3));
    assert_eq!(store.sheet_info("char_0").unwrap().rows, 3);
    for col in 0..7 {
        let left = store.cell("char_0", 1, col, false).unwrap();
        assert!(left.mirror);
        pages.apply(&store.take_uploads());
        let mut want = region(&img, col * 16, 2 * 32, 16, 32);
        for row in want.chunks_mut(16) {
            row.reverse();
        }
        assert_eq!(pages.frame(left.frame), want, "col {col}");
        let right = store.cell("char_0", 2, col, false).unwrap();
        assert!(!right.mirror);
        pages.apply(&store.take_uploads());
        assert_eq!(
            pages.frame(right.frame),
            region(&img, col * 16, 2 * 32, 16, 32)
        );
    }
    // a four-row sheet reads the left row itself
    let store = ArtStore::new();
    let img = register_char(&store, "char_1", None);
    let left = store.cell("char_1", 1, 3, false).unwrap();
    assert!(!left.mirror);
    let mut pages = Pages::default();
    pages.apply(&store.take_uploads());
    assert_eq!(
        pages.frame(left.frame),
        region(&img, 3 * 16, 3 * 32, 16, 32)
    );
}

#[test]
fn render_15_the_seated_placeholder_is_shifted_down_28_percent_and_clipped() {
    let store = ArtStore::new();
    let mut pages = Pages::default();
    let img = register_char(&store, "char_2", None);
    for dir in 0..4 {
        let s = store.cell("char_2", dir, 1, true).unwrap();
        assert_eq!(s.shift_y, 9);
        pages.apply(&store.take_uploads());
        let row = [0u32, 3, 2, 1][dir as usize];
        let src = region(&img, 16, row * 32, 16, 32);
        let got = pages.frame(s.frame);
        for y in 0..32usize {
            for x in 0..16usize {
                let g = got[y * 16 + x];
                if y < 9 {
                    assert_eq!(g, [0, 0, 0, 0], "opened row {y}");
                } else {
                    assert_eq!(g, src[(y - 9) * 16 + x], "{dir} {x},{y}");
                }
            }
        }
        let standing = store.cell("char_2", dir, 1, false).unwrap();
        assert_ne!(standing.frame, s.frame, "the placeholder is its own frame");
    }
    // a pet: 28 % of 16 is 4
    let store = ArtStore::new();
    store.register_sheet("dog_0", png("art/pet/dog_0.png"), 16, 16, None);
    assert_eq!(store.cell("dog_0", 0, 0, true).unwrap().shift_y, 4);
}

#[test]
fn render_14_the_same_pixels_resolve_to_the_same_frame_and_the_atlas_stays_flat() {
    let store = ArtStore::new();
    register_char(&store, "char_3", None);
    let all = |s: &ArtStore| -> Vec<AtlasRef> {
        let mut v = Vec::new();
        for dir in 0..4 {
            for col in 0..7 {
                for seated in [false, true] {
                    v.push(s.cell("char_3", dir, col, seated).unwrap().frame);
                }
            }
        }
        v
    };
    let first = all(&store);
    let up1 = store.take_uploads().len();
    let (frames1, pages1) = (store.stats().frames, store.stats().pages);
    assert!(up1 > 0);
    // asking again is a cache hit
    assert_eq!(all(&store), first);
    assert!(store.take_uploads().is_empty());
    // the same art ARRIVES again (a re-broadcast): every cached frame is dropped with the old
    // sheet, and the same pixels still land on the same frames
    register_char(&store, "char_3", None);
    assert_eq!(all(&store), first);
    assert!(store.take_uploads().is_empty(), "no pixel is written twice");
    assert_eq!(
        (store.stats().frames, store.stats().pages),
        (frames1, pages1)
    );
    // another store packs in the same places: the packing is deterministic
    let other = ArtStore::new();
    register_char(&other, "char_3", None);
    assert_eq!(all(&other), first);
}

#[test]
fn render_14_a_replaced_sheet_draws_the_new_art_and_forget_removes_it() {
    let store = ArtStore::new();
    register_char(&store, "char_4", None);
    let a = store.cell("char_4", 0, 0, false).unwrap().frame;
    register_char(&store, "char_5", None);
    store.register_sheet("char_4", png("art/character/char_5.png"), 16, 32, None);
    let b = store.cell("char_4", 0, 0, false).unwrap().frame;
    let c5 = store.cell("char_5", 0, 0, false).unwrap().frame;
    assert_ne!(a, b, "char_4 now has char_5's art");
    assert_eq!(b, c5, "and so shares its frame");
    store.forget_sheet("char_4");
    assert!(!store.sheet("char_4") && store.cell("char_4", 0, 0, false).is_none());
}

#[test]
fn render_13_effect_and_vehicle_sheets_are_cut_by_the_constants_of_the_build() {
    let store = ArtStore::new();
    let mut pages = Pages::default();
    for s in pa_shared::warp::EFFECT_SHEETS {
        let img = png(&format!("art/effect/{}.png", s.id));
        store.register_sheet(
            &pa_assets::effect_sheet_id(s.id),
            img.clone(),
            s.frame_w,
            s.frame_h,
            None,
        );
        let info = store.sheet_info(&format!("fx:{}", s.id)).unwrap();
        assert_eq!(info.cols, s.frames, "{}", s.id);
        let last = store
            .cell_row(&format!("fx:{}", s.id), 0, s.frames - 1)
            .unwrap();
        pages.apply(&store.take_uploads());
        assert_eq!(
            pages.frame(last),
            region(&img, (s.frames - 1) * s.frame_w, 0, s.frame_w, s.frame_h),
            "{}",
            s.id
        );
    }
    // the rain and the beam are whole images for a REPEAT texture of their own
    assert_eq!(store.sheet_image("fx:matrix-rain").unwrap().width, 32);
    for v in pa_shared::race::VEHICLE_ART {
        let img = png(&format!("art/vehicle/{}.png", v.id));
        store.register_sheet(
            &pa_assets::vehicle_sheet_id(v.id),
            img.clone(),
            v.w,
            v.h,
            None,
        );
        let id = format!("veh:{}", v.id);
        let (back, front) = (
            store.cell_row(&id, 0, 0).unwrap(),
            store.cell_row(&id, 1, 0).unwrap(),
        );
        pages.apply(&store.take_uploads());
        assert_eq!(pages.frame(back), region(&img, 0, 0, v.w, v.h));
        assert_eq!(
            pages.frame(front),
            region(&img, 0, v.h, v.w, v.h),
            "{}",
            v.id
        );
    }
}

fn tilesets(store: &ArtStore, names: &[&str]) {
    let sets = parse_sets_json(&input("sets.json"));
    let loaded = sets
        .entries
        .iter()
        .filter(|e| names.contains(&e.name.as_str()))
        .map(|e| {
            let image = png(&format!("tiled/{}", e.img));
            LoadedTileset {
                name: e.name.clone(),
                path: e.img.clone(),
                grid: e.grid(image.height),
                image,
            }
        })
        .collect();
    store.register_tilesets(loaded);
}

#[test]
fn render_09_a_tileset_cell_is_packed_with_the_sheets_own_extruded_edge() {
    let store = ArtStore::new();
    tilesets(&store, &["floor-endesga", "scenery", "wall-metro-endesga"]);
    assert!(store.has_tilesets() && store.has_tileset("scenery"));
    assert!(!store.has_tileset("track"));
    let mut pages = Pages::default();
    for (set, spacing, margin, tw, th, cells) in [
        (
            "floor-endesga",
            2u32,
            0u32,
            16u32,
            16u32,
            vec![(0, 0), (0, 64), (10, 5)],
        ),
        ("scenery", 2, 1, 16, 16, vec![(0, 0), (0, 11), (0, 5)]),
        (
            "wall-metro-endesga",
            6,
            0,
            16,
            32,
            vec![(0, 0), (35, 64), (7, 3)],
        ),
    ] {
        let rel = parse_sets_json(&input("sets.json"))
            .entries
            .into_iter()
            .find(|e| e.name == set)
            .unwrap()
            .img;
        let img = png(&format!("tiled/{rel}"));
        for (row, col) in cells {
            let f = store
                .tileset(&SheetCellRef {
                    sheet: set.into(),
                    row,
                    col,
                })
                .unwrap_or_else(|| panic!("{set} {row},{col}"));
            pages.apply(&store.take_uploads());
            let (x, y) = (margin + col * (tw + spacing), margin + row * (th + spacing));
            assert_eq!((f.w, f.h), (tw, th));
            assert_eq!(
                pages.frame(f),
                region(&img, x, y, tw, th),
                "{set} {row},{col}"
            );
            // the gutter is the sheet's own pixels round the cell (the bake extrudes one pixel)
            for (dx, dy) in [
                (-1i64, 0i64),
                (tw as i64, 3),
                (4, -1),
                (5, th as i64),
                (-1, -1),
            ] {
                let (sx, sy) = (i64::from(x) + dx, i64::from(y) + dy);
                let want =
                    if sx >= 0 && sy >= 0 && (sx as u32) < img.width && (sy as u32) < img.height {
                        img.get(sx as u32, sy as u32)
                    } else {
                        [0; 4]
                    };
                assert_eq!(
                    pages.px(f, dx, dy),
                    want,
                    "{set} {row},{col} gutter ({dx},{dy})"
                );
            }
        }
    }
    // outside the sheet: no frame; a sheet that is not registered: none
    assert!(
        store
            .tileset(&SheetCellRef {
                sheet: "scenery".into(),
                row: 0,
                col: 99
            })
            .is_none()
    );
    assert!(
        store
            .tileset(&SheetCellRef {
                sheet: "track".into(),
                row: 0,
                col: 0
            })
            .is_none()
    );
    // a tileset registered once is never replaced within a visit
    let before = store.tileset(&SheetCellRef {
        sheet: "scenery".into(),
        row: 0,
        col: 1,
    });
    let junk = RgbaImage::new(216, 18);
    assert_eq!(
        store.register_tilesets(vec![LoadedTileset {
            name: "scenery".into(),
            path: "png/src/scenery.png".into(),
            image: junk,
            grid: SheetGrid {
                columns: 12,
                rows: 1,
                tile_w: 16,
                tile_h: 16,
                spacing: 2,
                margin: 1
            },
        }]),
        0
    );
    assert_eq!(
        store.tileset(&SheetCellRef {
            sheet: "scenery".into(),
            row: 0,
            col: 1
        }),
        before
    );
}

#[test]
fn render_10_the_atlas_wins_and_a_ref_image_is_the_fallback() {
    let store = ArtStore::new();
    let manifest_json: Value =
        serde_json::from_slice(&served("tiled/png/baked/atlas-furniture.json")).unwrap();
    let manifest = parse_manifest(&manifest_json).unwrap();
    let atlas = png("tiled/png/baked/atlas-furniture.png");
    assert_eq!(
        (atlas.width, atlas.height),
        (manifest.width, manifest.height)
    );
    let tv = manifest.frames["CRT_TV"];
    store.register_atlas(atlas.clone(), manifest.clone());
    assert!(store.has_atlas());
    let assets = input("furnitureAssets.json");
    store.on_asset_msg(&pa_wire::ServerMsg::FurnitureAssetsLoaded(assets));
    let FrameLookup::Ready(f) = store.furniture_frame("CRT_TV") else {
        panic!("the atlas has CRT_TV");
    };
    let mut pages = Pages::default();
    pages.apply(&store.take_uploads());
    assert_eq!((f.w, f.h), (tv.w, tv.h));
    assert_eq!(pages.frame(f), region(&atlas, tv.x, tv.y, tv.w, tv.h));
    // a decal from a sheet nobody fetched: pending without a network, never a wrong picture
    assert_eq!(store.furniture_frame("OW_0_0"), FrameLookup::Pending);
    store.insert_ref_image(
        "png/src/sheets/decal-overworld.png",
        png("tiled/png/src/sheets/decal-overworld.png"),
    );
    let FrameLookup::Ready(d) = store.furniture_frame("OW_0_0") else {
        panic!("held now");
    };
    pages.apply(&store.take_uploads());
    let ow = png("tiled/png/src/sheets/decal-overworld.png");
    assert_eq!(pages.frame(d), region(&ow, 0, 0, 16, 16));
    // an id nobody knows is Missing, and so is a catalog id with no image anywhere
    assert_eq!(store.furniture_frame("NO_SUCH_ID"), FrameLookup::Missing);
    // an id the baked atlas has is one that uses the ATLAS even though a ref names the same file
    assert!(
        store
            .sprite_ref("CRT_TV")
            .is_some_and(|r| r.img == manifest.image)
    );
    // the placeholder
    let m = store.missing_frame().unwrap();
    assert_eq!((m.w, m.h), (32, 32));
}

#[test]
fn render_43_a_ref_that_names_the_atlas_image_does_not_fetch_it_again() {
    let store = ArtStore::new();
    let manifest = parse_manifest(
        &serde_json::from_slice::<Value>(&served("tiled/png/baked/atlas-furniture.json")).unwrap(),
    )
    .unwrap();
    let image = manifest.image.clone();
    let wanted_before = {
        store.on_asset_msg(&pa_wire::ServerMsg::FurnitureAssetsLoaded(input(
            "furnitureAssets.json",
        )));
        store.ref_images_wanted(["CRT_TV"])
    };
    assert_eq!(
        wanted_before,
        [image],
        "without the atlas the image is wanted as a ref image"
    );
    store.register_atlas(png("tiled/png/baked/atlas-furniture.png"), manifest);
    assert!(
        store.ref_images_wanted(["CRT_TV"]).is_empty(),
        "with it, it is held already"
    );
}

#[test]
fn render_14_an_oversized_or_empty_frame_is_refused_not_wrongly_drawn() {
    let store = ArtStore::new();
    store.register_sheet("big", RgbaImage::new(2048, 64), 2048, 64, None);
    assert!(
        store.cell("big", 0, 0, false).is_none(),
        "wider than a page"
    );
    store.register_sheet("tiny", RgbaImage::new(1, 1), 16, 32, None);
    assert!(
        store.cell("tiny", 0, 0, false).is_none(),
        "a sheet smaller than one frame has no cell"
    );
    assert!(store.cell("nope", 0, 0, false).is_none());
    assert_eq!(store.sheet_columns("nope"), 0);
}
