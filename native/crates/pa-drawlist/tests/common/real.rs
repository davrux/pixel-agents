//! The real maps as the server serves them: tilesets, atlas, ref images, catalog and layout loaded
//! from `native/fixtures` into an art store and a scene view.
#![allow(dead_code, missing_docs, clippy::print_stderr)]

use std::collections::HashSet;

use pa_assets::{ArtStore, LoadedTileset, parse_manifest};
use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};
use pa_shared::layout::{Catalog, SpriteRef, accept_layout, rebuild_furniture, sets_json_entries};
use serde_json::Value;

use super::{fixtures_dir, view};

pub fn json(rel: &str) -> Value {
    let p = fixtures_dir().join(rel);
    serde_json::from_str(
        &std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
    )
    .unwrap()
}

pub fn png(rel: &str) -> RgbaImage {
    let p = fixtures_dir().join(rel);
    decode_png(
        &std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
        DecodeOpts {
            premultiply_quantise: std::env::var("PA_QUANT").is_ok(),
        },
    )
    .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The art store the loading phase would have filled for one map, and the scene view over it.
pub struct World {
    pub art: ArtStore,
    pub view: pa_scene::SceneView,
}

pub fn load_world(layout_file: &str) -> World {
    let art = ArtStore::new();
    let layout = accept_layout(&json(layout_file)).expect("a version 3 layout");
    let catalog = Catalog::from_message(&json("inputs/furnitureAssets.json")).unwrap();
    // The tilesets the layout names.
    let sets = sets_json_entries(&json("inputs/sets.json"));
    let wanted: HashSet<&str> = layout
        .floor_sets
        .iter()
        .chain(layout.wall_sets.iter())
        .flatten()
        .map(String::as_str)
        .collect();
    let tilesets: Vec<LoadedTileset> = sets
        .iter()
        .filter(|e| wanted.contains(e.name.as_str()))
        .map(|e| {
            let image = png(&format!("art/served/tiled/{}", e.img));
            LoadedTileset {
                name: e.name.clone(),
                path: e.img.clone(),
                grid: e.grid(image.height),
                image,
            }
        })
        .collect();
    assert_eq!(tilesets.len(), wanted.len());
    art.register_tilesets(tilesets);
    // The furniture atlas and the ref images the catalog names.
    let manifest =
        parse_manifest(&json("art/served/tiled/png/baked/atlas-furniture.json")).unwrap();
    let atlas = png(&format!("art/served/tiled/{}", manifest.image));
    assert_eq!(
        (atlas.width, atlas.height),
        (manifest.width, manifest.height)
    );
    art.register_atlas(atlas, manifest);
    let refs: std::collections::HashMap<String, SpriteRef> = catalog
        .animation_groups()
        .flat_map(|(_, f)| f.iter().map(|x| x.id.clone()).collect::<Vec<_>>())
        .chain(layout.furniture.iter().map(|f| f.id.clone()))
        .chain(layout.decals.iter().flatten().map(|d| d.id.clone()))
        .filter_map(|id| catalog.sprite_ref(&id).map(|r| (id, r.clone())))
        .collect();
    let images: HashSet<String> = refs.values().map(|r| r.img.clone()).collect();
    for img in images {
        if let Ok(bytes) = std::fs::read(fixtures_dir().join("art/served/tiled").join(&img)) {
            art.insert_ref_image(
                &img,
                decode_png(
                    &bytes,
                    DecodeOpts {
                        premultiply_quantise: std::env::var("PA_QUANT").is_ok(),
                    },
                )
                .unwrap(),
            );
        }
    }
    art.set_sprite_refs(refs);
    // Placed images: the files the layout names, copied beside the tests (they are art of the repo, not served
    // as fixtures by the generators).
    for pi in layout.images.iter().flatten() {
        let name = std::path::Path::new(&pi.src).file_name().unwrap();
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/images")
            .join(name);
        if let Ok(bytes) = std::fs::read(&p) {
            art.insert_placed_image(
                &pi.src,
                decode_png(
                    &bytes,
                    DecodeOpts {
                        premultiply_quantise: std::env::var("PA_QUANT").is_ok(),
                    },
                )
                .unwrap(),
            );
        }
    }
    let build = rebuild_furniture(&layout, &catalog, &HashSet::new()).expect("furniture");
    let mut view = view();
    view.layout = Some(layout);
    view.catalog = Some(catalog);
    view.placements = build.placements;
    view.furniture = build.instances;
    World { art, view }
}

/// A PNG at an absolute path.
pub fn png_at(p: &std::path::Path) -> RgbaImage {
    decode_png(
        &std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
        DecodeOpts {
            premultiply_quantise: false,
        },
    )
    .unwrap()
}
