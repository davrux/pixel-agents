//! `ArtStore::release_decoded`: the decoded pixels go back, the packed frames stay valid, and what
//! was not packed yet is decoded again on demand (small: in the call; large: on the blocking pool,
//! "on its way" until the event says it landed).
#![allow(missing_docs)]

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Events, fixtures, http_for, net_for, served};
use pa_assets::sets::{parse_manifest, parse_sets_json};
use pa_assets::{
    ArtEvent, ArtStore, AtlasManifest, AtlasRef, FetchConfig, FrameLookup, LoadedTileset,
    PageUpload,
};
use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};
use pa_shared::layout::SheetCellRef;
use pa_shared::layout::SpriteRef;
use serde_json::Value;

fn bytes(rel: &str) -> Arc<[u8]> {
    Arc::from(served(rel))
}

fn decode(b: &[u8]) -> RgbaImage {
    decode_png(b, DecodeOpts::default()).unwrap()
}

fn manifest() -> AtlasManifest {
    parse_manifest(
        &serde_json::from_slice::<Value>(&served("tiled/png/baked/atlas-furniture.json")).unwrap(),
    )
    .unwrap()
}

/// An atlas id other than the one the other tests look at, to show a frame nobody packed.
fn another_atlas_id(m: &AtlasManifest) -> String {
    let mut ids: Vec<&String> = m.frames.keys().filter(|k| *k != "CRT_TV").collect();
    ids.sort();
    ids[0].clone()
}

#[derive(Default)]
struct Pages(HashMap<u32, Vec<u8>>);

impl Pages {
    fn apply(&mut self, ups: &[PageUpload]) {
        for u in ups {
            let page = self
                .0
                .entry(u.page)
                .or_insert_with(|| vec![0; 1024 * 1024 * 4]);
            for y in 0..u.rect.h {
                let dst = (((u.rect.y + y) * 1024 + u.rect.x) * 4) as usize;
                let src = (y * u.rect.w * 4) as usize;
                page[dst..dst + (u.rect.w * 4) as usize]
                    .copy_from_slice(&u.rgba[src..src + (u.rect.w * 4) as usize]);
            }
        }
    }
    fn frame(&self, f: AtlasRef) -> Vec<u8> {
        let p = &self.0[&f.page];
        let mut v = Vec::new();
        for y in 0..f.h {
            let i = (((f.y + y) * 1024 + f.x) * 4) as usize;
            v.extend_from_slice(&p[i..i + f.w as usize * 4]);
        }
        v
    }
}

struct Rig {
    store: ArtStore,
    events: Events,
    manifest: AtlasManifest,
    char0: Arc<[u8]>,
    atlas: Arc<[u8]>,
    scenery: Arc<[u8]>,
    decal: Arc<[u8]>,
}

/// A store holding one character sheet, the baked atlas, one tileset and one ref image, all with
/// their PNG kept, and a network attached (no request is ever made) so a decode has a runtime.
fn rig() -> Rig {
    let store = ArtStore::new();
    let events = Events::default();
    let http = http_for("http://127.0.0.1:1", None);
    store.attach(net_for(&http, &events, FetchConfig::default()));
    store.set_loading_done(true);
    let char0 = bytes("art/character/char_0.png");
    store.register_sheet_png("char_0", decode(&char0), 16, 32, None, char0.clone());
    let manifest = manifest();
    let atlas = bytes("tiled/png/baked/atlas-furniture.png");
    store.register_atlas_png(decode(&atlas), manifest.clone(), atlas.clone());
    let sets = parse_sets_json(
        &serde_json::from_slice::<Value>(
            &std::fs::read(fixtures().join("inputs/sets.json")).unwrap(),
        )
        .unwrap(),
    );
    let e = sets.entries.iter().find(|e| e.name == "scenery").unwrap();
    let scenery = bytes(&format!("tiled/{}", e.img));
    let image = decode(&scenery);
    store.register_tilesets_png(vec![(
        LoadedTileset {
            name: e.name.clone(),
            path: e.img.clone(),
            grid: e.grid(image.height),
            image,
        },
        scenery.clone(),
    )]);
    let decal = bytes("tiled/png/src/sheets/decal-overworld.png");
    store.insert_ref_image_png(
        "png/src/sheets/decal-overworld.png",
        decode(&decal),
        decal.clone(),
    );
    store.set_sprite_refs(HashMap::from([(
        "OW_0_0".to_owned(),
        SpriteRef {
            img: "png/src/sheets/decal-overworld.png".into(),
            x: 0,
            y: 0,
            w: 16,
            h: 16,
        },
    )]));
    Rig {
        store,
        events,
        manifest,
        char0,
        atlas,
        scenery,
        decal,
    }
}

fn scenery_cell() -> SheetCellRef {
    SheetCellRef {
        sheet: "scenery".into(),
        row: 0,
        col: 0,
    }
}

fn decoded_size(b: &[u8]) -> usize {
    let i = decode(b);
    i.width as usize * i.height as usize * 4
}

async fn wait_for(events: &Events, ev: ArtEvent, what: &str) {
    let until = Instant::now() + Duration::from_secs(10);
    while events.count(ev) == 0 {
        assert!(Instant::now() < until, "{what}: {ev:?} never fired");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_frame_packed_before_the_release_is_the_same_frame_after_it() {
    let r = rig();
    let cell = r.store.cell("char_0", 0, 2, false).unwrap();
    let tile = r.store.tileset(&scenery_cell()).unwrap();
    let FrameLookup::Ready(crt) = r.store.furniture_frame("CRT_TV") else {
        panic!("atlas frame");
    };
    let FrameLookup::Ready(decal) = r.store.furniture_frame("OW_0_0") else {
        panic!("ref frame");
    };
    assert!(r.store.release_decoded() > 0);
    assert_eq!(r.store.cell("char_0", 0, 2, false).unwrap(), cell);
    assert_eq!(r.store.tileset(&scenery_cell()), Some(tile));
    assert_eq!(r.store.furniture_frame("CRT_TV"), FrameLookup::Ready(crt));
    assert_eq!(r.store.furniture_frame("OW_0_0"), FrameLookup::Ready(decal));
    assert_eq!(
        r.store.decoded_again(),
        0,
        "all four answered from the cache"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_small_sheet_is_decoded_in_the_call_and_cuts_the_same_pixels() {
    let r = rig();
    // the pixels as cut with nothing released, from a store of its own
    let reference = ArtStore::new();
    reference.register_sheet("char_0", decode(&r.char0), 16, 32, None);
    let want = reference.cell("char_0", 3, 4, true).unwrap();
    let mut ref_pages = Pages::default();
    ref_pages.apply(&reference.take_uploads());

    r.store.release_decoded();
    r.store.take_uploads();
    // every non-seated cell was packed by the release: no decode for those
    for dir in 0..4 {
        for col in 0..7 {
            assert!(r.store.cell("char_0", dir, col, false).is_some());
        }
    }
    assert_eq!(
        r.store.decoded_again(),
        0,
        "pre-packed cells need no pixels"
    );
    // a seated pose nobody drew is not: it decodes in the call
    let got = r
        .store
        .cell("char_0", 3, 4, true)
        .expect("answered at once");
    assert_eq!(r.store.decoded_again(), 1);
    let mut pages = Pages::default();
    pages.apply(&r.store.take_uploads());
    assert_eq!(got.mirror, want.mirror);
    assert_eq!(got.shift_y, want.shift_y);
    assert_eq!(pages.frame(got.frame), ref_pages.frame(want.frame));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_image_answers_on_its_way_then_lands_with_the_same_pixels() {
    let r = rig();
    let id = another_atlas_id(&r.manifest);
    let rect = r.manifest.frames[&id];
    r.store.release_decoded();
    assert_eq!(r.events.count(ArtEvent::StaticsStale), 0);
    assert_eq!(r.store.furniture_frame(&id), FrameLookup::Pending);
    wait_for(&r.events, ArtEvent::StaticsStale, "the atlas decode").await;
    let FrameLookup::Ready(f) = r.store.furniture_frame(&id) else {
        panic!("decoded by now");
    };
    assert_eq!(r.store.decoded_again(), 1);
    let mut pages = Pages::default();
    pages.apply(&r.store.take_uploads());
    let atlas = decode(&r.atlas);
    let mut want = Vec::new();
    for y in rect.y..rect.y + rect.h {
        for x in rect.x..rect.x + rect.w {
            want.extend_from_slice(&atlas.get(x, y));
        }
    }
    // the gutter is cut round the cell too: compare the cell's own pixels only
    assert_eq!((f.w, f.h), (rect.w, rect.h));
    assert_eq!(pages.frame(f), want);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_tileset_waits_for_its_decode_like_the_atlas() {
    let r = rig();
    r.store.release_decoded();
    // asking twice while it decodes starts one decode
    let first = r.store.tileset(&scenery_cell());
    let second = r.store.tileset(&scenery_cell());
    assert!(first.is_none() && second.is_none() || decoded_size(&r.scenery) <= 256 * 1024);
    if first.is_none() {
        wait_for(&r.events, ArtEvent::StaticsStale, "the tileset decode").await;
        assert!(r.store.tileset(&scenery_cell()).is_some());
        assert_eq!(r.store.decoded_again(), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sheet_image_after_the_release_equals_the_original() {
    let r = rig();
    let before = r.store.sheet_image("char_0").unwrap();
    r.store.release_decoded();
    let after = r.store.sheet_image("char_0").unwrap();
    assert_eq!(*before, *after);
    assert_eq!(r.store.decoded_again(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_release_reports_the_decoded_bytes_and_a_second_one_nothing() {
    let r = rig();
    let want = decoded_size(&r.char0)
        + decoded_size(&r.atlas)
        + decoded_size(&r.scenery)
        + decoded_size(&r.decal);
    assert_eq!(r.store.release_decoded(), want);
    assert_eq!(r.store.release_decoded(), 0);
    // an image registered without its bytes has nothing to come back from and is never released
    let s = ArtStore::new();
    s.register_sheet("plain", RgbaImage::new(16, 32), 16, 32, None);
    assert_eq!(s.release_decoded(), 0);
    assert!(s.sheet_image("plain").is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn decoded_again_counts_and_a_new_release_gives_the_pixels_back_again() {
    let r = rig();
    assert_eq!(r.store.stats().decoded_again, 0);
    let size = decoded_size(&r.char0);
    r.store.release_decoded();
    r.store.sheet_image("char_0").unwrap();
    r.store.sheet_image("char_0").unwrap();
    assert_eq!(
        r.store.decoded_again(),
        1,
        "held again after the first decode"
    );
    assert_eq!(r.store.release_decoded(), size);
    r.store.sheet_image("char_0").unwrap();
    assert_eq!(r.store.stats().decoded_again, 2);
}

/// Anonymous memory before and after a release, read from `/proc/self/smaps_rollup`. Numbers, not
/// a gate: run it alone, `cargo test -p pa-assets --test release -- --ignored --nocapture
/// --test-threads=1`, ideally with `MALLOC_MMAP_THRESHOLD_=262144` (what pa-app sets), because
/// glibc's threshold otherwise climbs to the size of the first big buffer freed and later ones
/// are kept in the heap.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a measurement, needs to run alone"]
async fn measure_what_the_release_gives_back() {
    fn anon_kb() -> u64 {
        std::fs::read_to_string("/proc/self/smaps_rollup")
            .unwrap()
            .lines()
            .find_map(|l| l.strip_prefix("Anonymous:"))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
            .unwrap()
    }
    let base = anon_kb();
    let r = rig();
    for e in std::fs::read_dir(fixtures().join("art/served/tiled/png/baked")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "png") && !p.to_string_lossy().contains("atlas") {
            let b: Arc<[u8]> = Arc::from(std::fs::read(&p).unwrap());
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            let image = decode(&b);
            r.store.register_tilesets_png(vec![(
                LoadedTileset {
                    name: name.clone(),
                    path: format!("png/baked/{name}.png"),
                    grid: pa_shared::layout::SheetGrid {
                        columns: 1,
                        rows: 1,
                        tile_w: 16,
                        tile_h: 16,
                        spacing: 0,
                        margin: 0,
                    },
                    image,
                },
                b,
            )]);
        }
    }
    let held = anon_kb();
    let freed = r.store.release_decoded();
    let after = anon_kb();
    println!(
        "anonymous: before the store {base} kB, held {held} kB, after release {after} kB; \
         release_decoded returned {} kB; smaps delta {} kB",
        freed / 1024,
        held as i64 - after as i64
    );
}
