//! The loading phase against a mock HTTP server: the 24 orderings of the four channels (render.md
//! 8.2 trace 6), the deadline, the per-fetch timeout, all-or-nothing tilesets, ref-image retries
//! and the 50 ms repaint, the asset messages, the disk cache and its 304 path, television pictures.

mod common;

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use pa_assets::loader::{load_sheets_for, load_tilesets};
use pa_assets::{
    ArtCache, ArtEvent, ArtStore, AssetBridge, FetchConfig, FrameLookup, LoadOutcome, LoadStep,
    Loader, LoaderConfig, SharedWaits, TvLayer,
};
use pa_shared::layout::accept_layout;
use pa_wire::{ServerMsg, TvScreenSync};
use serde_json::{Value, json};

fn input(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(fixtures().join("inputs").join(name)).unwrap()).unwrap()
}

/// What the server serves for `path`, from the recorded art.
fn route(path: &str) -> Option<Reply> {
    let (path, query) = path.split_once('?').map_or((path, ""), |(p, q)| (p, q));
    let _ = query;
    if path == "/assets/tiled/sets.json" {
        return Some(Reply::json(&input("sets.json").to_string()));
    }
    if let Some(rest) = path.strip_prefix("/assets/tiled/") {
        let p = fixtures().join("art/served/tiled").join(rest);
        let body = std::fs::read(p).ok()?;
        return Some(if rest.ends_with(".json") {
            Reply::ok(body).header("content-type", "application/json")
        } else {
            Reply::png(body)
        });
    }
    for kind in ["effect", "vehicle", "character", "pet"] {
        if let Some(id) = path.strip_prefix(&format!("/art/{kind}/")) {
            let p = fixtures().join(format!("art/served/art/{kind}/{id}.png"));
            return std::fs::read(p).ok().map(Reply::png);
        }
    }
    None
}

fn layout_msg(zone: &str) -> ServerMsg {
    ServerMsg::LayoutLoaded(
        json!({"type": "layoutLoaded", "layout": input(&format!("layout-{zone}.json"))}),
    )
}
fn catalog_msg() -> ServerMsg {
    ServerMsg::FurnitureAssetsLoaded(input("furnitureAssets.json"))
}
fn skins_msg() -> ServerMsg {
    ServerMsg::CharacterSpritesLoaded(input("characterSpritesLoaded.json"))
}
fn pets_msg() -> ServerMsg {
    ServerMsg::PetSpritesLoaded(input("petSpritesLoaded.json"))
}

fn fast(deadline_ms: u64, timeout_ms: u64) -> LoaderConfig {
    LoaderConfig {
        deadline: Duration::from_millis(deadline_ms),
        fetch: FetchConfig {
            timeout: Duration::from_millis(timeout_ms),
            cache: None,
        },
        progress: None,
    }
}

/// A config that records the overlay's steps.
fn recording(deadline_ms: u64) -> (LoaderConfig, Arc<Mutex<Vec<LoadStep>>>) {
    let steps: Arc<Mutex<Vec<LoadStep>>> = Arc::default();
    let sink = steps.clone();
    let mut cfg = fast(deadline_ms, 5000);
    cfg.progress = Some(Arc::new(move |s| sink.lock().unwrap().push(s)));
    (cfg, steps)
}

fn is_tileset(path: &str, names: &[&str]) -> bool {
    names.iter().any(|n| path.contains(&format!("/{n}.png")))
}

/// The tilesets uponu names: `floorSets` and `wallSets` (decal-overworld and decal-roads are ground there).
const UPONU_SETS: [&str; 5] = [
    "decal-overworld",
    "decal-roads",
    "floor-endesga",
    "floor-metro-endesga",
    "wall-metro-endesga",
];

/// One ordering of (catalog, layout, skins, atlas): the channel at position k completes at
/// `step * (k + 1)`.
async fn one_ordering(perm: [usize; 4]) {
    let step = Duration::from_millis(200);
    let t_of = move |ch: usize| step * (perm[ch] as u32 + 1);
    let atlas_delay = t_of(3);
    let srv = MockHttp::start(move |req| {
        let mut r = route(&req.path).unwrap_or_else(|| Reply::status(404));
        if req.path.ends_with("atlas-furniture.png") {
            r = r.after(atlas_delay);
        } else if req.path.starts_with("/art/character/") {
            r = r.after(Duration::from_millis(30));
        }
        r
    })
    .await;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let store = ArtStore::new();
    let waits = SharedWaits::new();
    let bridge = AssetBridge::new(
        store.clone(),
        waits.clone(),
        net_for(&http, &events, fast(5000, 5000).fetch),
    );
    // when each message was actually given to the bridge
    let told: Arc<Mutex<Vec<(usize, Instant)>>> = Arc::default();
    let t0_cell: Arc<Mutex<Option<Instant>>> = Arc::default();
    let driver = tokio::spawn({
        let (bridge, told, t0_cell, requests) = (
            bridge.clone(),
            told.clone(),
            t0_cell.clone(),
            srv.requests.clone(),
        );
        async move {
            // No message is delivered before the loader has been SEEN to start the requests that do
            // not wait for the world (sets.json, 7 effects, 8 vehicles): if it did not start them at
            // once they would never show up and this would time out. A loaded machine cannot then
            // reorder what the test is about.
            let want =
                1 + pa_shared::warp::EFFECT_SHEETS.len() + pa_shared::race::VEHICLE_ART.len();
            let until = Instant::now() + Duration::from_secs(10);
            while requests.lock().unwrap().len() < want {
                assert!(
                    Instant::now() < until,
                    "the loader did not start its requests"
                );
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            let t0 = Instant::now();
            *t0_cell.lock().unwrap() = Some(t0);
            // skins: the message precedes the done time by the sheets' 30 ms
            let plan: [(usize, Duration, ServerMsg); 3] = [
                (0, t_of(0), catalog_msg()),
                (1, t_of(1), layout_msg("uponu")),
                (
                    2,
                    t_of(2).saturating_sub(Duration::from_millis(30)),
                    skins_msg(),
                ),
            ];
            let mut order = plan.to_vec();
            order.sort_by_key(|(_, t, _)| *t);
            for (ch, t, msg) in order {
                tokio::time::sleep_until((t0 + t).into()).await;
                told.lock().unwrap().push((ch, Instant::now()));
                bridge.on_message(&msg);
            }
        }
    });
    let outcome = Loader::run_with(&http, &store, waits, fast(5000, 5000)).await;
    driver.await.unwrap();
    assert_eq!(outcome, LoadOutcome::Complete, "{perm:?}");
    let t0 = t0_cell.lock().unwrap().expect("the schedule started");
    let told = told.lock().unwrap().clone();
    let first_told = told.iter().map(|(_, t)| *t).min().unwrap();
    let skins_told = told.iter().find(|(c, _)| *c == 2).unwrap().1;
    let others_done = told
        .iter()
        .filter(|(c, _)| *c != 2)
        .map(|(_, t)| *t)
        .max()
        .unwrap();

    let reqs = srv.requests();
    let paths = srv.paths();
    let arrival = |p: &str| reqs.iter().find(|r| r.path == p).map(|r| r.at);
    // started before the join: sets.json (the head of the atlas chain), the effects, the vehicles.
    // The manifest and the atlas image follow sets.json's answer, so they are only checked to exist.
    let early_end = first_told;
    let mut early = vec!["/assets/tiled/sets.json".to_owned()];
    early.extend(
        pa_shared::warp::EFFECT_SHEETS
            .iter()
            .map(|s| format!("/art/effect/{}", s.id)),
    );
    early.extend(
        pa_shared::race::VEHICLE_ART
            .iter()
            .map(|v| format!("/art/vehicle/{}", v.id)),
    );
    for p in &early {
        let at = arrival(p).unwrap_or_else(|| panic!("{perm:?}: {p} was never requested"));
        assert!(
            at < early_end,
            "{perm:?}: {p} started after the first message ({:?})",
            at.checked_duration_since(t0)
        );
    }
    let atlas_at = arrival("/assets/tiled/png/baked/atlas-furniture.png").expect("atlas image");
    early.push("/assets/tiled/png/baked/atlas-furniture.json".to_owned());
    // the last channel to finish
    // the skins are done when their sheets (30 ms) have been fetched
    let messages_done = others_done.max(skins_told + Duration::from_millis(30));
    let atlas_done = atlas_at + atlas_delay;
    let slack = Duration::from_millis(8);
    let phase2: Vec<_> = reqs
        .iter()
        .filter(|r| is_tileset(&r.path, &UPONU_SETS))
        .collect();
    assert_eq!(phase2.len(), 5, "{perm:?}: {:?}", paths);
    for r in &phase2 {
        assert!(
            r.at + slack >= messages_done,
            "{perm:?}: {} before the world had arrived",
            r.path
        );
        assert!(
            r.at + slack >= atlas_done,
            "{perm:?}: {} before the atlas had settled",
            r.path
        );
    }
    // each loading request exactly once; sets.json shared by the two loaders
    for p in early.iter().chain(phase2.iter().map(|r| &r.path)) {
        assert_eq!(srv.count(p), 1, "{perm:?}: {p}");
    }
    assert_eq!(
        srv.count("/assets/tiled/png/baked/atlas-furniture.png"),
        1,
        "{perm:?}: the atlas image is not fetched again as a ref image"
    );
    // nothing else was asked for: the sets the layout does NOT name stay home
    let allowed: BTreeSet<String> = early
        .iter()
        .cloned()
        .chain(phase2.iter().map(|r| r.path.clone()))
        .chain(["/assets/tiled/png/baked/atlas-furniture.png".to_owned()])
        .chain((0..7).map(|i| {
            paths
                .iter()
                .find(|p| p.starts_with(&format!("/art/character/char_{i}")))
                .cloned()
                .unwrap_or_default()
        }))
        .collect();
    for p in &paths {
        assert!(
            allowed.contains(p) || p.starts_with("/art/character/"),
            "{perm:?}: unexpected request {p}"
        );
    }
    assert!(
        !paths
            .iter()
            .any(|p| p.contains("wall-metro-resurrect") || p.contains("floor-resurrect")),
        "{perm:?}"
    );

    // the world the phase built
    assert!(store.has_atlas() && store.loading_done(), "{perm:?}");
    for i in 0..7 {
        assert!(store.sheet(&format!("char_{i}")), "{perm:?}: char_{i}");
    }
    for s in pa_shared::warp::EFFECT_SHEETS {
        assert!(store.sheet(&format!("fx:{}", s.id)));
    }
    for v in pa_shared::race::VEHICLE_ART {
        assert!(store.sheet(&format!("veh:{}", v.id)));
    }
    for s in UPONU_SETS {
        assert!(store.has_tileset(s), "{perm:?}: {s}");
    }
    // every image the map's decals and furniture draw from is the atlas or a tileset, held already:
    // nothing is fetched a second time as a ref image (the TS asked for both again, DEV-ASSETS-5)
    assert_eq!(store.stats().ref_images, 0, "{perm:?}");
}

fn permutations() -> Vec<[usize; 4]> {
    let mut out = Vec::new();
    for a in 0..4 {
        for b in 0..4 {
            for c in 0..4 {
                for d in 0..4 {
                    let set: BTreeSet<_> = [a, b, c, d].into_iter().collect();
                    if set.len() == 4 {
                        out.push([a, b, c, d]);
                    }
                }
            }
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scene_01_loading_phase_in_all_24_orderings_of_catalog_layout_skins_atlas() {
    let perms = permutations();
    assert_eq!(perms.len(), 24);
    // four at a time: the assertions are about ORDER, and a starved machine reorders everything
    for chunk in perms.chunks(4) {
        let tasks: Vec<_> = chunk
            .iter()
            .map(|p| tokio::spawn(one_ordering(*p)))
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ui_23_the_deadline_ends_the_waits_skips_the_ref_images_and_a_late_map_still_loads() {
    let srv = MockHttp::start(|req| route(&req.path).unwrap_or_else(|| Reply::status(404))).await;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let store = ArtStore::new();
    let waits = SharedWaits::new();
    let (cfg, steps) = recording(300);
    let bridge = AssetBridge::new(
        store.clone(),
        waits.clone(),
        net_for(&http, &events, cfg.fetch.clone()),
    );
    bridge.on_message(&catalog_msg());
    bridge.on_message(&skins_msg());
    let t0 = Instant::now();
    let outcome = Loader::run_with(&http, &store, waits.clone(), cfg).await;
    let steps = steps.lock().unwrap().clone();
    assert!(steps.contains(&LoadStep::Tilesets), "{steps:?}");
    assert!(
        !steps.contains(&LoadStep::Map),
        "the map never arrived: {steps:?}"
    );
    assert!(
        !steps.contains(&LoadStep::FetchingMapArt),
        "a timed-out run skips the prefetch: {steps:?}"
    );
    let took = t0.elapsed();
    assert_eq!(outcome, LoadOutcome::Deadline(vec!["map"]));
    assert!(
        took >= Duration::from_millis(290) && took < Duration::from_secs(3),
        "{took:?}"
    );
    assert!(store.loading_done());
    // atlas, effects and vehicles are awaited after the deadline: the world has them
    assert!(store.has_atlas());
    assert!(store.sheet("fx:scuffle") && store.sheet("veh:car-red"));
    // no map: the default layout names no tileset and no ref image is asked for
    let paths = srv.paths();
    assert!(
        !paths.iter().any(|p| is_tileset(p, &UPONU_SETS)),
        "{paths:?}"
    );
    assert!(
        !paths
            .iter()
            .any(|p| p.contains("floor-") || p.contains("decal-") || p.contains("wall-"))
    );
    assert!(!store.has_tilesets());

    // the live path: a map pushed later names its sets, which are fetched as one batch
    bridge.on_message(&layout_msg("uponu"));
    let until = Instant::now() + Duration::from_secs(5);
    while events.count(ArtEvent::TilesetsAdded) == 0 && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(events.count(ArtEvent::TilesetsAdded), 1);
    for s in UPONU_SETS {
        assert!(store.has_tileset(s), "{s}");
    }
    assert_eq!(
        srv.count("/assets/tiled/sets.json"),
        1,
        "sets.json is fetched once per visit"
    );
    // the same map again fetches nothing new
    let n = srv.requests().len();
    bridge.on_message(&layout_msg("uponu"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(srv.requests().len(), n);
    assert_eq!(events.count(ArtEvent::TilesetsAdded), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn render_08_a_stalled_fetch_times_out_instead_of_holding_the_phase_for_ever() {
    // DEV-03: the TS awaits the atlas with no timeout at all
    let srv = MockHttp::start(|req| {
        let r = route(&req.path).unwrap_or_else(|| Reply::status(404));
        if req.path.ends_with("atlas-furniture.png") {
            r.after(Duration::from_secs(60))
        } else {
            r
        }
    })
    .await;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let store = ArtStore::new();
    let waits = SharedWaits::new();
    let cfg = fast(5000, 250);
    let bridge = AssetBridge::new(
        store.clone(),
        waits.clone(),
        net_for(&http, &events, cfg.fetch.clone()),
    );
    bridge.on_message(&catalog_msg());
    bridge.on_message(&skins_msg());
    bridge.on_message(&layout_msg("uponu"));
    let t0 = Instant::now();
    let outcome = Loader::run_with(&http, &store, waits, cfg).await;
    assert!(t0.elapsed() < Duration::from_secs(4), "{:?}", t0.elapsed());
    assert_eq!(outcome, LoadOutcome::Complete);
    assert!(
        !store.has_atlas(),
        "the atlas failed, the world is shown without its fast path"
    );
    // the rest of the world arrived, and the atlas image was tried once more as a ref image
    assert!(store.has_tileset("floor-endesga"));
    assert_eq!(store.ref_attempts("png/baked/atlas-furniture.png"), 1);
    assert_eq!(srv.count("/assets/tiled/png/baked/atlas-furniture.png"), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_44_a_tileset_batch_is_all_or_nothing_and_sets_json_is_not_cached_on_failure() {
    let fail_sheet = Arc::new(AtomicBool::new(true));
    let sets_calls = Arc::new(AtomicUsize::new(0));
    let (f2, s2) = (fail_sheet.clone(), sets_calls.clone());
    let srv = MockHttp::start(move |req| {
        if req.path == "/assets/tiled/sets.json" && s2.fetch_add(1, Ordering::SeqCst) == 0 {
            return Reply::status(500);
        }
        if req.path.contains("wall-metro-endesga") && f2.load(Ordering::SeqCst) {
            return Reply::ok(b"this is not a picture".to_vec());
        }
        route(&req.path).unwrap_or_else(|| Reply::status(404))
    })
    .await;
    let http = http_for(&srv.origin(), Some("tok"));
    let store = ArtStore::new();
    let cfg = FetchConfig::default();
    let layout = accept_layout(&input("layout-uponu.json")).unwrap();
    // sets.json fails the first time: nothing registers, nothing is remembered
    assert!(!load_sheets_for(&http, &store, &layout, &cfg).await);
    assert!(!store.has_tilesets());
    assert_eq!(srv.count("/assets/tiled/sets.json"), 1);
    // now sets.json answers but the wall sheet is a non-image: the batch registers NONE of it
    assert!(!load_sheets_for(&http, &store, &layout, &cfg).await);
    assert_eq!(
        srv.count("/assets/tiled/sets.json"),
        2,
        "a failed sets.json was retried; a good one is kept"
    );
    assert!(
        !store.has_tilesets(),
        "one failed sheet takes the whole batch with it"
    );
    for s in UPONU_SETS {
        assert!(!store.has_tileset(s), "{s}");
    }
    let floor_requests = srv.count("/assets/tiled/png/baked/floor-endesga.png");
    assert_eq!(floor_requests, 1);
    // the next layout asks again, and everything that failed together arrives together
    fail_sheet.store(false, Ordering::SeqCst);
    assert!(load_sheets_for(&http, &store, &layout, &cfg).await);
    assert_eq!(srv.count("/assets/tiled/png/baked/floor-endesga.png"), 2);
    assert_eq!(srv.count("/assets/tiled/sets.json"), 2);
    assert!(store.has_tileset("wall-metro-endesga") && store.has_tileset("floor-endesga"));
    // and a set that is registered is never asked for again
    assert!(!load_sheets_for(&http, &store, &layout, &cfg).await);
    assert_eq!(srv.count("/assets/tiled/png/baked/floor-endesga.png"), 2);
    // a name sets.json does not have is skipped, not an error
    let got = load_tilesets(&http, &store.sets(), &["no-such-set".to_owned()], &cfg).await;
    assert!(got.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn render_11_ref_images_retry_three_times_and_the_repaint_is_coalesced_to_50_ms() {
    let assets = input("furnitureAssets.json");
    let refs = assets["spriteRefs"].as_object().unwrap();
    let id_of = |img: &str| {
        refs.iter()
            .find(|(_, r)| r["img"] == img)
            .map(|(k, _)| k.clone())
            .unwrap()
    };
    let ids = [
        id_of("png/src/sheets/decal-overworld.png"),
        id_of("png/src/sheets/decal-roads.png"),
        id_of("png/src/track.png"),
    ];
    let srv = MockHttp::start(|req| {
        if req.path.starts_with("/assets/tiled/png/src/") {
            return Reply::status(500);
        }
        route(&req.path).unwrap_or_else(|| Reply::status(404))
    })
    .await;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let store = ArtStore::new();
    store.attach(net_for(&http, &events, FetchConfig::default()));
    store.on_asset_msg(&ServerMsg::FurnitureAssetsLoaded(assets));
    store.set_loading_done(true);
    let paths: Vec<String> = [
        "png/src/sheets/decal-overworld.png",
        "png/src/sheets/decal-roads.png",
        "png/src/track.png",
    ]
    .iter()
    .map(|p| format!("/assets/tiled/{p}"))
    .collect();
    let wait_events = |n: usize| {
        let events = events.clone();
        async move {
            let until = Instant::now() + Duration::from_secs(3);
            while events.count(ArtEvent::StaticsStale) < n && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(events.count(ArtEvent::StaticsStale) >= n);
        }
    };
    // draw 1: the first miss starts three fetches
    for id in &ids {
        assert_eq!(store.furniture_frame(id), FrameLookup::Pending);
    }
    let started = Instant::now();
    wait_events(1).await;
    let first = events.all()[0].0;
    assert!(
        first - started >= Duration::from_millis(45),
        "the repaint waits 50 ms: {:?}",
        first - started
    );
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        events.count(ArtEvent::StaticsStale),
        1,
        "three failures inside one window are ONE repaint"
    );
    for p in &paths {
        assert_eq!(srv.count(p), 1);
    }
    // draw 2 and draw 3 retry; the failure's repaint is what makes the draw happen
    for round in 2..=3 {
        for id in &ids {
            assert_eq!(
                store.furniture_frame(id),
                FrameLookup::Pending,
                "attempt {round}"
            );
        }
        wait_events(round).await;
        tokio::time::sleep(Duration::from_millis(120)).await;
        for p in &paths {
            assert_eq!(srv.count(p), round, "{p}");
        }
    }
    // draw 4: the attempts are spent; the art is missing for the visit
    for id in &ids {
        assert_eq!(store.furniture_frame(id), FrameLookup::Missing);
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    for p in &paths {
        assert_eq!(srv.count(p), 3, "exactly three attempts: {p}");
    }
    assert_eq!(events.count(ArtEvent::StaticsStale), 3);
    assert_eq!(store.ref_attempts("png/src/track.png"), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn render_44_a_late_ref_image_wakes_the_loop_and_is_drawn_after_the_repaint() {
    // DEV-05: the TS never woke a sleeping loop for it
    let srv = MockHttp::start(|req| route(&req.path).unwrap_or_else(|| Reply::status(404))).await;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let store = ArtStore::new();
    store.attach(net_for(&http, &events, FetchConfig::default()));
    store.on_asset_msg(&catalog_msg_only());
    store.set_loading_done(true);
    assert_eq!(store.furniture_frame("OW_0_0"), FrameLookup::Pending);
    assert_eq!(
        store.furniture_frame("OW_0_0"),
        FrameLookup::Pending,
        "in flight: not asked twice"
    );
    let until = Instant::now() + Duration::from_secs(3);
    while events.count(ArtEvent::StaticsStale) == 0 && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(events.count(ArtEvent::StaticsStale), 1);
    assert!(matches!(
        store.furniture_frame("OW_0_0"),
        FrameLookup::Ready(_)
    ));
    assert_eq!(
        srv.count("/assets/tiled/png/src/sheets/decal-overworld.png"),
        1
    );
    // another id from the same image needs no second request
    assert!(matches!(
        store.furniture_frame("OW_0_1"),
        FrameLookup::Ready(_) | FrameLookup::Missing
    ));
    assert_eq!(
        srv.count("/assets/tiled/png/src/sheets/decal-overworld.png"),
        1
    );
}

fn catalog_msg_only() -> ServerMsg {
    catalog_msg()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn editors_52_asset_messages_register_replace_and_forget_sheets() {
    let version = Arc::new(Mutex::new(String::from("v1")));
    let srv = MockHttp::start(|req| route(&req.path).unwrap_or_else(|| Reply::status(404))).await;
    let _ = version;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let store = ArtStore::new();
    let waits = SharedWaits::new();
    let bridge = AssetBridge::new(
        store.clone(),
        waits.clone(),
        net_for(&http, &events, FetchConfig::default()),
    );
    let settle = |n: usize| {
        let events = events.clone();
        async move {
            let until = Instant::now() + Duration::from_secs(3);
            while events.count(ArtEvent::SheetsChanged) < n && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(events.count(ArtEvent::SheetsChanged) >= n);
        }
    };
    // characterSpritesLoaded: seven sheets, then the characters wait resolves
    assert!(!waits.with(|w| w.characters));
    bridge.on_message(&skins_msg());
    settle(1).await;
    assert!(waits.with(|w| w.characters));
    let info = store.sheet_info("char_0").unwrap();
    assert_eq!(
        (info.frame_w, info.frame_h, info.cols, info.rows),
        (16, 32, 7, 4)
    );
    assert!(
        info.url
            .as_deref()
            .is_some_and(|u| u.starts_with("/art/character/char_0?v="))
    );
    assert_eq!(
        srv.requests()
            .iter()
            .filter(|r| r.path.starts_with("/art/character/"))
            .count(),
        7
    );
    // a re-broadcast with the same ?v= hashes costs no request: the hash IS the content
    bridge.on_message(&skins_msg());
    settle(2).await;
    assert_eq!(
        srv.requests()
            .iter()
            .filter(|r| r.path.starts_with("/art/character/"))
            .count(),
        7
    );
    // a new hash replaces the sheet
    let mut changed = input("characterSpritesLoaded.json");
    let url = changed["characters"][1]["data"]["url"]
        .as_str()
        .unwrap()
        .replace("v=", "v=x");
    changed["characters"][1]["data"]["url"] = json!(url);
    bridge.on_message(&ServerMsg::CharacterSpritesLoaded(changed));
    settle(3).await;
    assert_eq!(
        srv.requests()
            .iter()
            .filter(|r| r.path.starts_with("/art/character/"))
            .count(),
        8
    );
    assert_eq!(
        store.sheet_info("char_1").unwrap().url.as_deref(),
        Some(url.as_str())
    );
    // pets: dog_<i>, cat_<i>, bird_<i>; not awaited by the loading phase
    bridge.on_message(&pets_msg());
    settle(4).await;
    for id in ["dog_0", "dog_1", "cat_0", "cat_1", "bird_0", "bird_1"] {
        let i = store.sheet_info(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(
            (i.frame_w, i.frame_h, i.cols, i.rows),
            (16, 16, 8, 4),
            "{id}"
        );
    }
    // an avatar: the message IS the entry; Gone forgets it
    let avatar = json!({"type": "playerAvatar", "id": "pa:alice", "name": "alice",
        "url": "/art/character/char_3?v=1111", "artFrame": {"w": 16, "h": 32}});
    bridge.on_message(&ServerMsg::PlayerAvatar(avatar));
    settle(5).await;
    assert!(store.sheet("pa:alice"));
    bridge.on_message(&ServerMsg::PlayerAvatarGone("pa:alice".into()));
    assert!(!store.sheet("pa:alice"));
    // a legacy entry with pixels and no URL has no art here, and nothing is fetched for it
    let n = srv.requests().len();
    bridge.on_message(&ServerMsg::PlayerAvatar(
        json!({"id": "pa:bob", "data": {"down": []}}),
    ));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!store.sheet("pa:bob"));
    assert_eq!(srv.requests().len(), n);
    // a URL that is not a path on the server is not fetched at all (DEV-ASSETS-1)
    bridge.on_message(&ServerMsg::PlayerAvatar(
        json!({"id": "pa:eve", "url": "http://evil.example/x.png"}),
    ));
    bridge.on_message(&ServerMsg::PlayerAvatar(
        json!({"id": "pa:eve", "url": "//evil.example/x.png"}),
    ));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!store.sheet("pa:eve"));
    assert_eq!(srv.requests().len(), n);
    // a failed sheet leaves the entry without art and is not retried on its own
    let gone =
        json!({"type": "playerAvatar", "id": "pa:carol", "url": "/art/character/nobody?v=1"});
    bridge.on_message(&ServerMsg::PlayerAvatar(gone));
    settle(6).await;
    assert!(!store.sheet("pa:carol"));
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(srv.count("/art/character/nobody?v=1"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_23_revalidated_art_is_asked_again_with_its_etag_and_immutable_art_is_not_asked() {
    let statuses: Arc<Mutex<Vec<(String, u16)>>> = Arc::default();
    let st = statuses.clone();
    let srv = MockHttp::start(move |req| {
        let Some(r) = route(&req.path) else {
            return Reply::status(404);
        };
        let etag = format!("\"e{}\"", r.body.len());
        if req.header("if-none-match") == Some(etag.as_str()) {
            st.lock().unwrap().push((req.path.clone(), 304));
            return Reply::status(304).header("etag", &etag);
        }
        st.lock().unwrap().push((req.path.clone(), 200));
        r.header("etag", &etag)
    })
    .await;
    let dir = std::env::temp_dir().join(format!("pa-assets-304-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Arc::new(ArtCache::open(&dir, &srv.origin(), "alice").unwrap());
    let cfg = LoaderConfig {
        deadline: Duration::from_secs(5),
        fetch: FetchConfig {
            timeout: Duration::from_secs(5),
            cache: Some(cache),
        },
        progress: None,
    };
    let run = |label: &'static str| {
        let srv_origin = srv.origin();
        let cfg = cfg.clone();
        async move {
            let http = http_for(&srv_origin, Some("tok"));
            let events = Events::default();
            let store = ArtStore::new();
            let waits = SharedWaits::new();
            let bridge = AssetBridge::new(
                store.clone(),
                waits.clone(),
                net_for(&http, &events, cfg.fetch.clone()),
            );
            bridge.on_message(&catalog_msg());
            bridge.on_message(&layout_msg("uponu"));
            bridge.on_message(&skins_msg());
            let outcome = Loader::run_with(&http, &store, waits, cfg).await;
            assert_eq!(outcome, LoadOutcome::Complete, "{label}");
            store
        }
    };
    let first = run("first").await;
    let n1 = srv.requests().len();
    assert!(
        statuses.lock().unwrap().iter().all(|(_, s)| *s == 200),
        "a cold cache revalidates nothing"
    );
    let second = run("second").await;
    let log = statuses.lock().unwrap().clone();
    let second_log = &log[n1..];
    // tilesets, the atlas, effects and vehicles: asked again, answered 304
    let revalidated = |needle: &str| {
        second_log
            .iter()
            .filter(|(p, s)| p.contains(needle) && *s == 304)
            .count()
    };
    assert_eq!(revalidated("floor-endesga.png"), 1, "{second_log:?}");
    assert_eq!(revalidated("wall-metro-endesga.png"), 1);
    assert_eq!(revalidated("atlas-furniture.png"), 1);
    assert_eq!(revalidated("/art/effect/scuffle"), 1);
    assert_eq!(revalidated("/art/vehicle/car-red"), 1);
    assert!(
        second_log
            .iter()
            .filter(|(p, _)| p.contains("/assets/tiled/png")
                || p.starts_with("/art/effect")
                || p.starts_with("/art/vehicle"))
            .all(|(_, s)| *s == 304),
        "{second_log:?}"
    );
    // an immutable ?v= URL is not asked at all the second time
    assert!(
        !second_log
            .iter()
            .any(|(p, _)| p.starts_with("/art/character/")),
        "{second_log:?}"
    );
    assert!(
        log[..n1]
            .iter()
            .any(|(p, _)| p.starts_with("/art/character/"))
    );
    // sets.json carries no validator the cache keeps: it is simply fetched
    assert!(
        second_log
            .iter()
            .any(|(p, s)| p == "/assets/tiled/sets.json" && *s == 200)
    );
    // and the world is the same either way
    let cell = |s: &ArtStore| s.cell("char_0", 1, 2, false).unwrap().frame;
    assert_eq!(cell(&first), cell(&second));
    let ts = |s: &ArtStore| {
        s.tileset(&pa_shared::layout::SheetCellRef {
            sheet: "floor-endesga".into(),
            row: 1,
            col: 3,
        })
        .unwrap()
    };
    assert_eq!(ts(&first), ts(&second));
    assert_eq!(first.stats().sheets, second.stats().sheets);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_26_a_television_picture_is_fetched_once_with_the_bearer_and_freed_when_unwanted() {
    let picture = served("art/character/char_0.png");
    let srv = MockHttp::start(move |req| {
        if let Some(rest) = req.path.strip_prefix("/tv/uponu/1,1/") {
            if req.header("authorization").is_none() {
                return Reply::status(401);
            }
            if rest == "aaaaaaaaaaaaaaaaaaaaaaaa" {
                return Reply::png(picture.clone());
            }
        }
        Reply::status(404)
    })
    .await;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let layer = TvLayer::new(net_for(&http, &events, FetchConfig::default()));
    let src = "/tv/uponu/1,1/aaaaaaaaaaaaaaaaaaaaaaaa";
    let show = TvScreenSync {
        src: src.into(),
        frame_w: 16,
        frame_h: 32,
        delays: vec![100, 100],
    };
    let screens: std::collections::BTreeMap<_, _> = [("1,1".to_owned(), show.clone())].into();
    for _ in 0..5 {
        let (up, free) = layer.reconcile(&screens, |_| true);
        assert!(up.is_empty() && free.is_empty());
    }
    let until = Instant::now() + Duration::from_secs(3);
    while events.count(ArtEvent::TvPicture) == 0 && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(events.count(ArtEvent::TvPicture), 1);
    assert_eq!(
        srv.count(src),
        1,
        "one request per picture however often it reconciles"
    );
    assert!(
        srv.requests()[0]
            .header("authorization")
            .is_some_and(|h| h.starts_with("Bearer "))
    );
    let (up, free) = layer.reconcile(&screens, |_| true);
    assert_eq!(up.len(), 1);
    assert_eq!((up[0].image.width, up[0].image.height), (112, 128));
    assert!(free.is_empty());
    assert_eq!(layer.picture(src).map(|p| (p.cols, p.frames)), Some((7, 2)));
    assert_eq!(layer.frame(&show, 150.0).map(|f| f.0), Some(1));
    // a picture nobody wants any more is freed
    let (up, free) = layer.reconcile(&Default::default(), |_| true);
    assert!(up.is_empty());
    assert_eq!(free, [src]);
    // a stale URL (404): logged, the television stays blank, the NEXT reconcile asks again
    let stale = TvScreenSync {
        src: "/tv/uponu/1,1/bbbbbbbbbbbbbbbbbbbbbbbb".into(),
        ..show
    };
    let screens: std::collections::BTreeMap<_, _> = [("1,1".to_owned(), stale.clone())].into();
    layer.reconcile(&screens, |_| true);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(srv.count(&stale.src), 1);
    assert_eq!(
        events.count(ArtEvent::TvPicture),
        1,
        "a failure wakes nobody"
    );
    let (up, _) = layer.reconcile(&screens, |_| true);
    assert!(up.is_empty());
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(srv.count(&stale.src), 2);
    let _ = HashMap::<(), ()>::new();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scene_01_the_overlay_steps_follow_the_phase() {
    let srv = MockHttp::start(|req| route(&req.path).unwrap_or_else(|| Reply::status(404))).await;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let store = ArtStore::new();
    let waits = SharedWaits::new();
    let (cfg, steps) = recording(5000);
    let bridge = AssetBridge::new(
        store.clone(),
        waits.clone(),
        net_for(&http, &events, cfg.fetch.clone()),
    );
    // the channels arrive in the order map, characters, catalog
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        bridge.on_message(&layout_msg("uponu"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        bridge.on_message(&skins_msg());
        tokio::time::sleep(Duration::from_millis(150)).await;
        bridge.on_message(&catalog_msg());
    });
    let outcome = Loader::run_with(&http, &store, waits, cfg).await;
    assert_eq!(outcome, LoadOutcome::Complete);
    let steps = steps.lock().unwrap().clone();
    let pos = |s: &LoadStep| {
        steps
            .iter()
            .position(|x| x == s)
            .unwrap_or_else(|| panic!("{s:?} missing from {steps:?}"))
    };
    assert_eq!(steps[0], LoadStep::FetchingArt);
    assert_eq!(steps[1], LoadStep::WaitingForTheWorld);
    assert!(
        pos(&LoadStep::Map) < pos(&LoadStep::Characters)
            && pos(&LoadStep::Characters) < pos(&LoadStep::Catalog),
        "arrival order: {steps:?}"
    );
    for before in [
        LoadStep::Atlas,
        LoadStep::Catalog,
        LoadStep::Map,
        LoadStep::Characters,
    ] {
        assert!(
            pos(&before) < pos(&LoadStep::Tilesets),
            "{before:?} before tilesets: {steps:?}"
        );
    }
    assert_eq!(
        &steps[steps.len() - 3..],
        [
            LoadStep::Tilesets,
            LoadStep::FetchingMapArt,
            LoadStep::Images(0)
        ]
    );
    assert_eq!(steps.iter().filter(|s| **s == LoadStep::Atlas).count(), 1);
    assert_eq!(LoadStep::Images(0).text(), "nothing left to fetch");
    assert_eq!(LoadStep::Images(1).text(), "1 image");
    assert_eq!(LoadStep::Images(3).text(), "3 images");
    assert_eq!(
        LoadStep::FetchingMapArt.text(),
        "fetching the art this map uses"
    );
    assert!(LoadStep::FetchingArt.is_status() && !LoadStep::Map.is_status());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn render_10_render_13_and_wire_19_failures_are_not_fatal() {
    // a manifest and an image from different bakes; one effect and one vehicle missing; every
    // character sheet refused
    let srv = MockHttp::start(|req| {
        if req.path.ends_with("atlas-furniture.json") {
            let mut m: Value = serde_json::from_slice(
                &std::fs::read(fixtures().join("art/served/tiled/png/baked/atlas-furniture.json"))
                    .unwrap(),
            )
            .unwrap();
            m["width"] = json!(1025);
            return Reply::json(&m.to_string());
        }
        if req.path == "/art/effect/scuffle" || req.path == "/art/vehicle/car-red" {
            return Reply::status(404);
        }
        if req.path.starts_with("/art/character/") {
            return Reply::status(500);
        }
        route(&req.path).unwrap_or_else(|| Reply::status(404))
    })
    .await;
    let http = http_for(&srv.origin(), Some("tok"));
    let events = Events::default();
    let store = ArtStore::new();
    let waits = SharedWaits::new();
    let bridge = AssetBridge::new(
        store.clone(),
        waits.clone(),
        net_for(&http, &events, fast(5000, 5000).fetch),
    );
    // a layout of another version never resolves the map wait
    bridge.on_message(&ServerMsg::LayoutLoaded(
        json!({"layout": {"version": 2, "cols": 3, "rows": 3}}),
    ));
    assert_eq!(waits.missing(), ["catalog", "map", "characters"]);
    bridge.on_message(&layout_msg("uponu"));
    bridge.on_message(&catalog_msg());
    bridge.on_message(&skins_msg());
    let outcome = Loader::run_with(&http, &store, waits.clone(), fast(5000, 5000)).await;
    assert_eq!(
        outcome,
        LoadOutcome::Complete,
        "a failed fetch never aborts the phase"
    );
    assert!(
        !store.has_atlas(),
        "an atlas that is not the manifest's size is rejected"
    );
    assert!(!store.sheet("fx:scuffle") && store.sheet("fx:beam") && store.sheet("fx:smoke"));
    assert!(
        !store.sheet("veh:car-red") && store.sheet("veh:car-blue") && store.sheet("veh:car-pink")
    );
    assert!(
        waits.with(|w| w.characters),
        "the characters wait resolves although their sheets failed"
    );
    assert!(
        !store.sheet("char_0"),
        "the entry stays without art, and its pawn is not drawn"
    );
    assert!(store.has_tileset("floor-endesga"));
    // not retried on a timer: a failed effect, vehicle or character sheet stays failed
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(srv.count("/art/effect/scuffle"), 1);
    assert_eq!(srv.count("/art/vehicle/car-red"), 1);
    assert_eq!(
        srv.requests()
            .iter()
            .filter(|r| r.path.starts_with("/art/character/"))
            .count(),
        7
    );
}
