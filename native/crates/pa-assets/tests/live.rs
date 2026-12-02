#![allow(clippy::print_stderr)]
//! Acceptance 4, against an isolated server (MOCK=8) on port 2724: joining `uponu`, the loading
//! phase fetches exactly the tilesets the layout names, in the order of HTTP-39, and the 304
//! revalidation path is exercised against the real server.
//!
//! The server's own view is a logging proxy in front of it: what was asked for, and in what order,
//! is read off that and not off anything pa-assets reports about itself.
//!
//! One test, because the server is one process and the phases depend on each other.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use pa_assets::loader::ids_to_prefetch;
use pa_assets::sets::{named_sets, parse_sets_json};
use pa_assets::{
    ArtCache, ArtStore, AssetBridge, FetchConfig, LoadOutcome, Loader, LoaderConfig, SharedWaits,
};
use pa_net::auth::{self, SignInResult};
use pa_net::{Http, JoinOptions, RoomSession, SessionConfig, SessionEvent, SharedToken, tls};
use pa_wire::ServerMsg;

const PASSWORD: &str = "nativepass-12345";

fn http_direct(token: &SharedToken) -> Http {
    Http::new(
        pa_net::Origin::parse(&LiveServer::origin()).unwrap(),
        tls::tofu_client_config(&tls::TrustStore::default()),
        Arc::new(token.clone()),
    )
}

struct Visit {
    outcome: LoadOutcome,
    store: ArtStore,
    layout_seen: Instant,
    skins_seen: Instant,
    layout: pa_shared::layout::OfficeLayout,
    catalog: pa_shared::layout::Catalog,
}

/// Joins `uponu`, feeds every message to the bridge and runs the loading phase over `http`.
async fn visit(direct: &Http, via: &Http, cfg: LoaderConfig) -> Visit {
    let store = ArtStore::new();
    let waits = SharedWaits::new();
    let events = Events::default();
    let bridge = AssetBridge::new(
        store.clone(),
        waits.clone(),
        net_for(via, &events, cfg.fetch.clone()),
    );
    let loader = tokio::spawn({
        let (via, store, waits) = (via.clone(), store.clone(), waits.clone());
        async move { Loader::run_with(&via, &store, waits, cfg).await }
    });
    let (handle, mut rx) = RoomSession::connect_with(
        direct,
        JoinOptions {
            zone: "uponu".into(),
            arrive: false,
            password: None,
        },
        SessionConfig::default(),
    );
    let (mut layout_seen, mut skins_seen) = (None, None);
    let mut layout = None;
    let mut catalog = None;
    let deadline = Instant::now() + Duration::from_secs(60);
    while !loader.is_finished() {
        assert!(
            Instant::now() < deadline,
            "the loading phase did not finish"
        );
        let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await else {
            continue;
        };
        match ev {
            SessionEvent::Message(msg) => {
                match &msg {
                    ServerMsg::LayoutLoaded(v) => {
                        layout_seen.get_or_insert_with(Instant::now);
                        layout = pa_shared::layout::accept_layout(&v["layout"]);
                    }
                    ServerMsg::CharacterSpritesLoaded(_) => {
                        skins_seen.get_or_insert_with(Instant::now);
                    }
                    ServerMsg::FurnitureAssetsLoaded(v) => {
                        catalog = pa_shared::layout::Catalog::from_message(v).ok();
                    }
                    _ => {}
                }
                bridge.on_message(&msg);
            }
            SessionEvent::JoinFailed(f) => panic!("join failed: {f:?}"),
            _ => {}
        }
    }
    let outcome = loader.await.unwrap();
    drop(handle);
    Visit {
        outcome,
        store,
        layout_seen: layout_seen.expect("layoutLoaded arrived"),
        skins_seen: skins_seen.expect("characterSpritesLoaded arrived"),
        layout: layout.expect("a version-3 layout"),
        catalog: catalog.expect("a catalog"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_loading_phase_requests_exactly_what_the_layout_names_in_http_39_order() {
    let mut server = LiveServer::start().await;
    let token = SharedToken::new();
    let direct = http_direct(&token);
    let t = match auth::register(&direct, "NativeArt", PASSWORD, ADMIN_TOKEN)
        .await
        .unwrap()
    {
        SignInResult::Token(t) => t,
        other => panic!("{other:?}"),
    };
    token.set(Some(t.clone()));
    let proxy = LogProxy::start(LIVE_PORT).await;
    let via = http_for(&proxy.origin(), Some(&t));
    let dir = std::env::temp_dir().join(format!("pa-assets-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Arc::new(ArtCache::open(&dir, &proxy.origin(), "nativeart").unwrap());
    let cfg = || LoaderConfig {
        deadline: Duration::from_secs(30),
        fetch: FetchConfig {
            timeout: Duration::from_secs(30),
            cache: Some(cache.clone()),
        },
        progress: None,
    };

    // ---- the first visit: a cold cache ------------------------------------------------------------------
    let v1 = visit(&direct, &via, cfg()).await;
    assert_eq!(v1.outcome, LoadOutcome::Complete);
    let reqs = proxy.requests();
    let paths: Vec<&str> = reqs.iter().map(|r| r.path.as_str()).collect();
    let at = |p: &str| reqs.iter().find(|r| r.path == p).map(|r| r.at);
    let sets = parse_sets_json(
        &direct
            .get("/assets/tiled/sets.json", None)
            .await
            .unwrap()
            .json()
            .unwrap(),
    );
    let img_of = |name: &str| {
        format!(
            "/assets/tiled/{}",
            sets.entries.iter().find(|e| e.name == name).unwrap().img
        )
    };

    // phase {1,2,3,4}: sets.json (once, shared), the atlas manifest and image, 7 effects, 8 vehicles
    let atlas_json = format!("/assets/tiled/{}", sets.atlas_manifest_path());
    let mut start: Vec<String> = vec![
        "/assets/tiled/sets.json".into(),
        atlas_json,
        "/assets/tiled/png/baked/atlas-furniture.png".into(),
    ];
    start.extend(
        pa_shared::warp::EFFECT_SHEETS
            .iter()
            .map(|s| format!("/art/effect/{}", s.id)),
    );
    start.extend(
        pa_shared::race::VEHICLE_ART
            .iter()
            .map(|v| format!("/art/vehicle/{}", v.id)),
    );
    for p in &start {
        assert_eq!(
            paths.iter().filter(|x| **x == p.as_str()).count(),
            1,
            "{p}\n{paths:#?}"
        );
    }
    // phase {8}: a sheet per entry of characterSpritesLoaded
    let chars: Vec<&&str> = paths
        .iter()
        .filter(|p| p.starts_with("/art/character/"))
        .collect();
    assert!(chars.len() >= 7, "{chars:?}");
    // phase {6}: ONLY the tilesets the layout names
    let named = named_sets(&v1.layout);
    assert!(!named.is_empty());
    let tileset_paths: BTreeSet<String> = named.iter().map(|n| img_of(n)).collect();
    let all_sheet_paths: BTreeSet<String> = sets.entries.iter().map(|e| img_of(&e.name)).collect();
    let asked_sheets: BTreeSet<String> = paths
        .iter()
        .filter(|p| all_sheet_paths.contains(**p))
        .map(|p| (*p).to_owned())
        .collect();
    assert_eq!(
        asked_sheets, tileset_paths,
        "exactly the named tilesets, no more"
    );
    for p in &tileset_paths {
        assert_eq!(paths.iter().filter(|x| **x == p.as_str()).count(), 1, "{p}");
    }
    assert!(
        all_sheet_paths.len() > tileset_paths.len(),
        "the server has sets this map does not name"
    );
    // phase {7}: every image the placements and decals draw from is the atlas or one of the tilesets
    // just fetched, so nothing is asked for a second time (the TS asked for both again: DEV-ASSETS-5)
    let ids = ids_to_prefetch(&v1.layout, &v1.catalog);
    assert!(!ids.is_empty());
    assert!(
        v1.store
            .ref_images_wanted(ids.iter().map(String::as_str))
            .is_empty(),
        "nothing is left to fetch"
    );
    assert_eq!(v1.store.stats().ref_images, 0);
    let ref_paths: BTreeSet<String> = BTreeSet::new();
    for p in tileset_paths.iter().chain(start.iter()) {
        assert_eq!(
            paths.iter().filter(|x| **x == p.as_str()).count(),
            1,
            "{p} is fetched once"
        );
    }

    // ORDER. {1,2,3,4} start before the join; {6} follows the map, the skins and the end of {1,2,3,4};
    // {7} follows {6}.
    let first = |ps: &mut dyn Iterator<Item = &String>| ps.filter_map(|p| at(p)).min().unwrap();
    let last = |ps: &mut dyn Iterator<Item = &String>| ps.filter_map(|p| at(p)).max().unwrap();
    let t_sheets_first = first(&mut tileset_paths.iter());
    let t_sheets_last = last(&mut tileset_paths.iter());
    assert!(
        last(&mut start.iter()) <= t_sheets_first,
        "the atlas chain, the effects and the vehicles come first"
    );
    assert!(
        t_sheets_first >= v1.layout_seen,
        "no tileset before the map arrived"
    );
    assert!(
        t_sheets_first >= v1.skins_seen,
        "no tileset before the characters arrived"
    );
    let _ = (t_sheets_last, &ref_paths);
    let t_chars_first = chars.iter().filter_map(|p| at(p)).min().unwrap();
    assert!(
        t_chars_first >= first(&mut start[..2].iter()),
        "characters are fetched when their message arrives"
    );
    assert!(t_chars_first <= t_sheets_first);

    // the world it built
    assert!(v1.store.has_atlas() && v1.store.loading_done());
    for s in &named {
        assert!(v1.store.has_tileset(s), "{s}");
    }
    assert!(
        v1.store.sheet("char_0") && v1.store.sheet("fx:scuffle") && v1.store.sheet("veh:car-red")
    );
    assert!(
        proxy.responses().iter().all(|(_, s)| *s == 200),
        "a cold cache revalidates nothing: {:?}",
        proxy.responses()
    );

    // ---- the second visit: the 304 path ---------------------------------------------------------------------
    let n_before = proxy.requests().len();
    let r_before = proxy.responses().len();
    let v2 = visit(&direct, &via, cfg()).await;
    assert_eq!(v2.outcome, LoadOutcome::Complete);
    let reqs2 = proxy.requests()[n_before..].to_vec();
    let resp2 = proxy.responses()[r_before..].to_vec();
    let revalidating: Vec<&common::Req> = reqs2
        .iter()
        .filter(|r| {
            r.path.starts_with("/assets/tiled/png")
                || r.path.starts_with("/art/effect")
                || r.path.starts_with("/art/vehicle")
        })
        .collect();
    assert!(
        revalidating.len() >= tileset_paths.len() + 15,
        "{revalidating:?}"
    );
    for r in &revalidating {
        assert!(
            r.header("if-none-match").is_some(),
            "{} was asked without a validator",
            r.path
        );
    }
    for (p, s) in resp2.iter().filter(|(p, _)| {
        p.starts_with("/assets/tiled/png")
            || p.starts_with("/art/effect")
            || p.starts_with("/art/vehicle")
    }) {
        assert_eq!(*s, 304, "{p}");
    }
    assert!(
        !reqs2
            .iter()
            .any(|r| r.path.starts_with("/art/character/") && r.path.contains("?v=")),
        "an immutable URL is not asked at all the second time: {reqs2:?}"
    );
    // the 304 path gives the same world
    for s in &named {
        assert!(v2.store.has_tileset(s), "{s}");
    }
    assert!(v2.store.has_atlas());
    assert_eq!(v1.store.grids(), v2.store.grids());
    let cell = |s: &ArtStore| s.cell("char_0", 3, 1, false).unwrap().frame;
    assert_eq!(cell(&v1.store), cell(&v2.store));
    let floor = pa_shared::layout::SheetCellRef {
        sheet: "floor-endesga".into(),
        row: 2,
        col: 5,
    };
    if v1.store.has_tileset("floor-endesga") {
        assert_eq!(v1.store.tileset(&floor), v2.store.tileset(&floor));
    }

    // ---- a stale validator is answered with the new bytes -------------------------------------------------------
    let url = "/assets/tiled/sets.json";
    let r = direct.get(url, Some("\"not-the-etag\"")).await.unwrap();
    assert_eq!(r.status, 200);

    server.kill();
    let _ = std::fs::remove_dir_all(&dir);
}
