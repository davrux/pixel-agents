//! The static layer: ground, orientation, decals, placed images, walls, text labels, the fallback
//! world (RENDER-16..21, RENDER-55) and when the layer is rebuilt.
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use std::collections::HashMap;

use common::*;
use pa_assets::LoadedTileset;
use pa_media::RgbaImage;
use pa_render::SpriteKind;
use pa_shared::layout::{
    Catalog, OfficeLayout, PlacedDecal, PlacedImage, PlacedText, SheetGrid, SpriteRef,
    empty_zone_map,
};
use serde_json::json;

fn grid(cols: u32, rows: u32, tw: u32, th: u32) -> SheetGrid {
    SheetGrid {
        columns: cols,
        rows,
        tile_w: tw,
        tile_h: th,
        spacing: 0,
        margin: 0,
    }
}

fn tileset(name: &str, cols: u32, rows: u32, tw: u32, th: u32, tag: u8) -> LoadedTileset {
    LoadedTileset {
        name: name.into(),
        path: format!("png/{name}.png"),
        image: sheet(cols, rows, tw, th, tag),
        grid: grid(cols, rows, tw, th),
    }
}

fn layout_3x2(floor: &str) -> OfficeLayout {
    let mut l = empty_zone_map(3, 2);
    l.floor_sets = Some(vec![floor.into()]);
    l.walls = None;
    l
}

#[test]
fn render_55_the_fallback_world_is_a_flat_grey_field() {
    let mut rig = Rig::new();
    let v = view(); // the scene's own default 20x11 layout, no sheets, no catalog
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(list.statics.len(), 20 * 11);
    assert!(next.statics_changed);
    for s in &list.statics {
        assert_eq!(s.depth, -100_000.0);
        assert_eq!(s.kind, SpriteKind::Ground);
        assert_eq!(s.tint, [128.0 / 255.0; 3]);
        assert_eq!(
            (s.quad[2][0] - s.quad[0][0], s.quad[2][1] - s.quad[0][1]),
            (16.0, 16.0)
        );
    }
    // No layout at all draws the same field.
    let mut none = v.clone();
    none.layout = None;
    let mut rig2 = Rig::new();
    let (list2, _) = rig2.build(&none, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(list2.statics.len(), 220);
}

#[test]
fn render_16_ground_cells_come_from_their_sheet_and_unknown_art_is_magenta() {
    let mut rig = Rig::new();
    rig.art
        .register_tilesets(vec![tileset("floorA", 4, 2, 16, 16, 1)]);
    let mut l = layout_3x2("floorA");
    l.tiles = vec![0, 5, -1, 99, 3, 4];
    let mut v = view();
    v.layout = Some(l);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    // VOID draws nothing: 5 of 6 cells.
    assert_eq!(list.statics.len(), 5);
    let by_pos = |x: f32, y: f32| {
        list.statics
            .iter()
            .find(|s| s.quad[0] == [x, y])
            .unwrap_or_else(|| panic!("no cell at {x},{y}"))
    };
    assert_eq!(rig.atlas.cell(by_pos(0.0, 0.0)), (0, 0, 1)); // id 0
    assert_eq!(rig.atlas.cell(by_pos(16.0, 0.0)), (1, 1, 1)); // id 5 = row 1, col 1
    assert_eq!(rig.atlas.cell(by_pos(16.0, 16.0)), (3, 0, 1)); // id 3
    assert_eq!(rig.atlas.cell(by_pos(32.0, 16.0)), (0, 1, 1)); // id 4 = row 1, col 0
    // id 99 is past the sheet: the error tile, a magenta fill, drawn where the cell is.
    let err = list
        .statics
        .iter()
        .find(|s| s.tint == [1.0, 0.0, 1.0])
        .expect("the error tile");
    assert_eq!(err.quad[0], [0.0, 16.0]);
    assert!(list.statics.iter().all(|s| s.depth == -100_000.0));
}

#[test]
fn render_16_an_unknown_set_is_never_replaced_by_another_sheet() {
    let mut rig = Rig::new();
    rig.art
        .register_tilesets(vec![tileset("floorA", 4, 2, 16, 16, 1)]);
    let mut l = layout_3x2("not-a-set");
    l.tiles = vec![0; 6];
    let mut v = view();
    v.layout = Some(l);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert_eq!(list.statics.len(), 6);
    assert!(list.statics.iter().all(|s| s.tint == [1.0, 0.0, 1.0]));
}

#[test]
fn render_17_a_turned_cell_rotates_about_its_centre() {
    let mut rig = Rig::new();
    rig.art
        .register_tilesets(vec![tileset("floorA", 4, 2, 16, 16, 1)]);
    let mut l = layout_3x2("floorA");
    // mask 1 = H, 4 = D (flipY + 90), 6 = D+V (270), 7 = D+H+V (flipX + 90)
    l.tile_flip = Some(vec![
        Some(1.0),
        Some(4.0),
        Some(6.0),
        Some(7.0),
        None,
        Some(0.0),
    ]);
    let mut v = view();
    v.layout = Some(l);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let at = |i: usize| {
        let (c, r) = (i % 3, i / 3);
        list.statics
            .iter()
            .find(|s| {
                let cx = (s.quad[0][0] + s.quad[2][0]) / 2.0;
                let cy = (s.quad[0][1] + s.quad[2][1]) / 2.0;
                (cx - (c as f32 * 16.0 + 8.0)).abs() < 1e-3
                    && (cy - (r as f32 * 16.0 + 8.0)).abs() < 1e-3
            })
            .unwrap()
    };
    assert!(at(0).flags.flip_x && !at(0).flags.flip_y);
    assert_eq!(at(0).quad[0], [0.0, 0.0], "a mirror does not move the box");
    // D: flipY and a quarter turn about the cell centre (24, 8): the TL corner (-8,-8) goes to (+8,-8).
    let s = at(1);
    assert!(s.flags.flip_y && !s.flags.flip_x);
    assert!((s.quad[0][0] - 32.0).abs() < 1e-4 && (s.quad[0][1] - 0.0).abs() < 1e-4);
    // D+V is the three-quarter turn, no mirror.
    let s = at(2);
    assert!(!s.flags.flip_x && !s.flags.flip_y);
    assert!((s.quad[0][0] - 32.0).abs() < 1e-4 && (s.quad[0][1] - 16.0).abs() < 1e-4);
    let s = at(3);
    assert!(s.flags.flip_x && !s.flags.flip_y);
}

fn ref_catalog() -> (Catalog, HashMap<String, SpriteRef>) {
    let cat = Catalog::from_message(&json!({
        "catalog": [
            {"id": "D", "width": 16, "height": 16, "footprintW": 1, "footprintH": 1, "decal": true},
            {"id": "T", "width": 16, "height": 32, "footprintW": 1, "footprintH": 2, "decal": true},
        ],
        "spriteRefs": {
            "D": {"img": "png/sheet.png", "x": 0, "y": 0, "w": 16, "h": 16},
            "T": {"img": "png/sheet.png", "x": 16, "y": 0, "w": 16, "h": 32},
        }
    }))
    .unwrap();
    let refs = ["D", "T"]
        .iter()
        .map(|i| ((*i).to_owned(), cat.sprite_ref(i).unwrap().clone()))
        .collect();
    (cat, refs)
}

fn decal(id: &str, col: i32, row: i32, occludes: bool) -> PlacedDecal {
    PlacedDecal {
        id: id.into(),
        col,
        row,
        occludes: Some(occludes),
        ..PlacedDecal::default()
    }
}

#[test]
fn render_18_flat_decals_lie_under_standing_ones_sort_by_their_foot() {
    let mut rig = Rig::new();
    let (cat, refs) = ref_catalog();
    rig.art.set_sprite_refs(refs);
    rig.art
        .insert_ref_image("png/sheet.png", sheet(2, 1, 16, 32, 5));
    let mut l = empty_zone_map(4, 4);
    l.walls = None;
    l.decals = Some(vec![
        decal("D", 0, 0, false),
        decal("D", 1, 0, false),
        decal("T", 2, 1, true),
        PlacedDecal {
            flipped_horizontally: Some(true),
            ..decal("D", 3, 3, false)
        },
        decal("T", 0, 0, true).clone(),
    ]);
    let mut v = view();
    v.layout = Some(l);
    v.catalog = Some(cat);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let decals: Vec<_> = list
        .statics
        .iter()
        .filter(|s| s.kind == SpriteKind::Decal)
        .collect();
    assert_eq!(decals.len(), 5);
    // Paint order is the creation order: ids ascend.
    assert!(decals.windows(2).all(|w| w[0].id < w[1].id));
    assert_eq!(decals[0].depth, -99_998.5);
    assert_eq!(decals[1].depth, -99_998.5);
    // A standing decal sorts by `y + height`: row 1 (y 16) of a 32-high piece.
    assert_eq!(decals[2].depth, 16.0 + 32.0);
    assert!(decals[3].flags.flip_x);
    // The art is drawn at its own size: the tall piece is 16 x 32.
    assert_eq!(
        (
            decals[2].quad[2][0] - decals[2].quad[0][0],
            decals[2].quad[2][1] - decals[2].quad[0][1]
        ),
        (16.0, 32.0)
    );
}

#[test]
fn dev_07_a_decal_whose_image_is_in_flight_draws_nothing() {
    let mut rig = Rig::new();
    let (cat, refs) = ref_catalog();
    rig.art.set_sprite_refs(refs); // the image itself has not arrived
    let mut l = empty_zone_map(2, 2);
    l.walls = None;
    l.decals = Some(vec![decal("D", 0, 0, false)]);
    let mut v = view();
    v.layout = Some(l);
    v.catalog = Some(cat);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!(list.statics.iter().all(|s| s.kind != SpriteKind::Decal));
    // The image lands: the static layer is rebuilt by itself and the decal appears.
    rig.art
        .insert_ref_image("png/sheet.png", sheet(2, 1, 16, 32, 5));
    let (list, next) = rig.build(&v, &camera(1.0, 0.0, 0.0), 16.0);
    assert!(next.statics_changed);
    assert_eq!(
        list.statics
            .iter()
            .filter(|s| s.kind == SpriteKind::Decal)
            .count(),
        1
    );
}

fn image_layout(angle: Option<f64>) -> OfficeLayout {
    let mut l = empty_zone_map(8, 8);
    l.walls = None;
    l.images = Some(vec![PlacedImage {
        uid: "i".into(),
        x: 20.0,
        y: 30.0,
        width: 64.0,
        height: 16.0,
        image_id: "pic".into(),
        src: "png/src/images/pic.png".into(),
        flipped_horizontally: Some(true),
        angle,
        opacity: Some(0.5),
        ..PlacedImage::default()
    }]);
    l
}

#[test]
fn render_19_a_placed_image_is_stretched_flipped_faded_and_never_culled() {
    let mut rig = Rig::new();
    rig.art
        .insert_placed_image("png/src/images/pic.png", RgbaImage::new(8, 4));
    let mut v = view();
    v.layout = Some(image_layout(None));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let img = list
        .statics
        .iter()
        .find(|s| s.kind == SpriteKind::Image)
        .unwrap();
    assert_eq!(img.depth, -99_999.0);
    assert!(img.flags.no_cull && img.flags.flip_x);
    assert_eq!(img.alpha, 0.5);
    assert_eq!(img.src, [0.0, 0.0, 8.0, 4.0]);
    // Stretched from 8x4 to 64x16 at (20, 30).
    assert_eq!(img.quad[0], [20.0, 30.0]);
    assert_eq!(img.quad[2], [84.0, 46.0]);
    let log = rig.host.0.lock().unwrap();
    assert_eq!(log.live(), 1);
    assert_eq!(log.created[0].3, pa_render::Sampling::Nearest);
}

#[test]
fn render_19_a_turned_image_swings_about_its_bottom_left_corner() {
    let mut rig = Rig::new();
    rig.art
        .insert_placed_image("png/src/images/pic.png", RgbaImage::new(8, 4));
    let mut v = view();
    v.layout = Some(image_layout(Some(90.0)));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let img = list
        .statics
        .iter()
        .find(|s| s.kind == SpriteKind::Image)
        .unwrap();
    // Origin (0, 1) at (x, y + height) = (20, 46); the box's TL (0, -16) turns to (+16, 0).
    assert!((img.quad[0][0] - 36.0).abs() < 1e-4 && (img.quad[0][1] - 46.0).abs() < 1e-4);
}

#[test]
fn render_19_an_image_that_has_not_arrived_is_invisible_and_a_removed_one_frees_its_texture() {
    let mut rig = Rig::new();
    let mut v = view();
    v.layout = Some(image_layout(None));
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!(list.statics.iter().all(|s| s.kind != SpriteKind::Image));
    rig.art
        .insert_placed_image("png/src/images/pic.png", RgbaImage::new(8, 4));
    rig.build(&v, &camera(1.0, 0.0, 0.0), 1.0);
    assert_eq!(rig.draw.owned_textures(), 1);
    // The map no longer places it.
    v.layout.as_mut().unwrap().images = None;
    v.layout_generation += 1;
    rig.build(&v, &camera(1.0, 0.0, 0.0), 2.0);
    assert_eq!(rig.draw.owned_textures(), 0);
    assert_eq!(rig.host.0.lock().unwrap().live(), 0);
}

#[test]
fn render_19_without_a_texture_host_images_draw_nothing_and_the_rest_still_draws() {
    let art = pa_assets::ArtStore::new();
    let mut text = text_system();
    let mut draw = pa_drawlist::DrawBuilder::new(&art, &text);
    art.insert_placed_image("png/src/images/pic.png", RgbaImage::new(8, 4));
    let mut v = view();
    v.layout = Some(image_layout(None));
    let (list, _) = draw.build(&v, &art, &mut text, &camera(1.0, 0.0, 0.0), &clocks(0.0));
    assert!(list.statics.iter().all(|s| s.kind != SpriteKind::Image));
    assert_eq!(list.statics.len(), 64);
}

#[test]
fn render_20_wall_pieces_sort_half_a_unit_behind_furniture_of_the_same_foot() {
    let mut rig = Rig::new();
    rig.art.register_tilesets(vec![
        tileset("floorA", 4, 2, 16, 16, 1),
        tileset("wallA", 1, 16, 16, 32, 2),
    ]);
    let mut l = empty_zone_map(2, 2);
    l.floor_sets = Some(vec!["floorA".into()]);
    l.wall_sets = Some(vec!["wallA".into()]);
    let mut v = view();
    v.layout = Some(l);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let walls: Vec<_> = list
        .statics
        .iter()
        .filter(|s| s.kind == SpriteKind::Wall)
        .collect();
    assert_eq!(walls.len(), 8);
    // The first lattice point: x = c*16 - 8, y = r*16 - 8 + (16 - tileH), zY = r*16.
    let first = walls[0];
    assert_eq!(first.quad[0], [-8.0, -24.0]);
    assert_eq!(first.depth, -0.5);
    assert_eq!(first.quad[2][1] - first.quad[0][1], 32.0);
    // A map with no wall tileset draws no walls at all.
    let mut rig2 = Rig::new();
    let (list2, _) = rig2.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    assert!(list2.statics.iter().all(|s| s.kind != SpriteKind::Wall));
}

#[test]
fn render_21_a_text_label_hangs_from_its_anchor_and_turns_about_it() {
    let mut rig = Rig::new();
    let mut l = empty_zone_map(8, 8);
    l.walls = None;
    l.texts = Some(vec![
        PlacedText {
            uid: "a".into(),
            x: 64.0,
            y: 40.0,
            text: "Hello".into(),
            font_size: Some(16.0),
            color: Some("#ff8800".into()),
            ..PlacedText::default()
        },
        PlacedText {
            uid: "b".into(),
            x: 64.0,
            y: 80.0,
            text: "Turned".into(),
            angle: Some(90.0),
            ..PlacedText::default()
        },
        PlacedText {
            uid: "c".into(),
            x: 0.0,
            y: 0.0,
            text: String::new(),
            ..PlacedText::default()
        },
    ]);
    let mut v = view();
    v.layout = Some(l);
    let (list, _) = rig.build(&v, &camera(1.0, 0.0, 0.0), 0.0);
    let labels: Vec<_> = list
        .statics
        .iter()
        .filter(|s| s.kind == SpriteKind::Label)
        .collect();
    assert_eq!(labels.len(), 2, "an empty label draws nothing");
    let a = labels[0];
    assert_eq!(a.depth, 40.0);
    assert!(a.flags.no_cull);
    let (w, h) = (a.quad[2][0] - a.quad[0][0], a.quad[2][1] - a.quad[0][1]);
    assert!(w > 8.0 && h > 8.0);
    assert!(
        ((a.quad[0][0] + a.quad[2][0]) / 2.0 - 64.0).abs() < 1e-4,
        "centred on x"
    );
    assert!((a.quad[2][1] - 40.0).abs() < 1e-4, "bottom on y");
    // The turned one: its bottom-centre stays on the anchor, the box swings a quarter turn.
    let b = labels[1];
    let (bw, bh) = (b.src[2], b.src[3]);
    let mid_bottom = [
        (b.quad[2][0] + b.quad[3][0]) / 2.0,
        (b.quad[2][1] + b.quad[3][1]) / 2.0,
    ];
    assert!((mid_bottom[0] - 64.0).abs() < 1e-3 && (mid_bottom[1] - 80.0).abs() < 1e-3);
    assert!(((b.quad[1][0] - b.quad[0][0]).abs() - 0.0).abs() < 1e-3);
    assert!(bw > 0.0 && bh > 0.0);
}

#[test]
fn the_static_layer_is_rebuilt_only_when_its_inputs_change() {
    let mut rig = Rig::new();
    let mut v = view();
    let mut l = empty_zone_map(4, 4);
    l.walls = None;
    v.layout = Some(l);
    let cam = camera(1.0, 0.0, 0.0);
    let mut out = pa_render::DisplayList::default();
    let c = clocks(0.0);
    let n1 = rig
        .draw
        .build_into(&v, &rig.art, &mut rig.text, &cam, &c, &mut out);
    assert!(n1.statics_changed);
    let gen1 = out.statics_generation;
    assert_eq!(out.statics.len(), 16);
    // Same inputs: same generation, and `out.statics` is not even touched.
    out.statics.truncate(16);
    let ptr = out.statics.as_ptr();
    let n2 = rig
        .draw
        .build_into(&v, &rig.art, &mut rig.text, &cam, &c, &mut out);
    assert!(!n2.statics_changed);
    assert_eq!(out.statics_generation, gen1);
    assert_eq!(out.statics.as_ptr(), ptr);
    // The camera moving is not a static change.
    rig.draw.build_into(
        &v,
        &rig.art,
        &mut rig.text,
        &camera(2.0, 50.0, 50.0),
        &c,
        &mut out,
    );
    assert_eq!(out.statics_generation, gen1);
    // A pushed map: rebuilt.
    let mut l2 = empty_zone_map(4, 4);
    l2.walls = None;
    l2.tiles[3] = -1;
    v.layout = Some(l2);
    v.layout_generation += 1;
    let n3 = rig
        .draw
        .build_into(&v, &rig.art, &mut rig.text, &cam, &c, &mut out);
    assert!(n3.statics_changed);
    assert_eq!(out.statics.len(), 15);
    assert!(out.statics_generation > gen1);
    // A tileset arriving after the first draw (a pushed map named it): rebuilt.
    let gen3 = out.statics_generation;
    rig.art
        .register_tilesets(vec![tileset("floorA", 4, 2, 16, 16, 1)]);
    let n4 = rig
        .draw
        .build_into(&v, &rig.art, &mut rig.text, &cam, &c, &mut out);
    assert!(n4.statics_changed && out.statics_generation > gen3);
    // A reset drops everything and a fresh list sees the new generation.
    rig.draw.reset();
    let (list, _) = rig.build(&v, &cam, 0.0);
    assert_eq!(list.statics.len(), 15);
}

/// A host that, when it creates its first texture, hands the art store a second placed image: the
/// shape of a fetch that lands on another thread while the static layer is being built.
struct LandingHost {
    art: pa_assets::ArtStore,
    inner: MockHost,
}

impl pa_drawlist::TextureHost for LandingHost {
    fn create(
        &mut self,
        w: u32,
        h: u32,
        rgba: &[u8],
        s: pa_render::Sampling,
    ) -> Option<pa_render::TextureId> {
        self.art
            .insert_placed_image("png/src/images/late.png", RgbaImage::new(8, 4));
        pa_drawlist::TextureHost::create(&mut self.inner, w, h, rgba, s)
    }
    fn remove(&mut self, id: pa_render::TextureId) {
        pa_drawlist::TextureHost::remove(&mut self.inner, id);
    }
}

#[test]
fn render_19_an_image_that_lands_while_the_layer_is_built_is_drawn_by_the_next_frame() {
    let mut rig = Rig::new();
    let mut l = image_layout(None);
    // The late image is asked for first (still absent), the early one's texture then lets it land.
    let mut late = l.images.as_ref().unwrap()[0].clone();
    late.uid = "late".into();
    late.src = "png/src/images/late.png".into();
    l.images.as_mut().unwrap().insert(0, late);
    rig.art
        .insert_placed_image("png/src/images/pic.png", RgbaImage::new(8, 4));
    rig.draw.set_texture_host(Box::new(LandingHost {
        art: rig.art.clone(),
        inner: rig.host.clone(),
    }));
    let mut v = view();
    v.layout = Some(l);
    let cam = camera(1.0, 0.0, 0.0);
    let images = |list: &pa_render::DisplayList| {
        list.statics
            .iter()
            .filter(|s| s.kind == SpriteKind::Image)
            .count()
    };
    let (first, _) = rig.build(&v, &cam, 0.0);
    assert_eq!(
        images(&first),
        1,
        "only the early image existed at the first build"
    );
    let (second, next) = rig.build(&v, &cam, 1.0);
    assert!(
        next.statics_changed,
        "the image that landed mid-build must make the layer stale"
    );
    assert_eq!(images(&second), 2);
}
