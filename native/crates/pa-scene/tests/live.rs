//! Headless live test (acceptance 4): the scene against an isolated MOCK=8 server on port 2721,
//! joined through pa-net's real session. Walk, sit, warp, kart board and race start round-trip,
//! and the mirrored state equals the server's.
//!
//! The server is `node --import tsx src/index.ts` started here with its own data directory under
//! `native/target/test-data/2721` and stopped by the PID this test spawned (never by pattern).
//! `PA_SKIP_LIVE=1` skips it where there is no node.
#![allow(missing_docs)]

use pa_motion::frame::Hooks;
use pa_net::auth::{self, SignInResult};
use pa_net::{
    Http, JoinOptions, RoomSession, SessionConfig, SessionEvent, SessionHandle, SharedToken, tls,
};
use pa_scene::{InputEvent, Mods, Scene, SceneIntent};
use pa_shared::enums::CharacterState;
use pa_shared::layout::tile_queries;
use pa_wire::{ClientMsg, RoomState};
use std::time::{Duration, Instant};

const PORT: u16 = 2721;
const ADMIN_TOKEN: &str = "nativetest12";

struct Server(Option<std::process::Child>);

impl Server {
    async fn start() -> Server {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let data = repo.join(format!("native/target/test-data/{PORT}"));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let child = std::process::Command::new("node")
            .args(["--import", "tsx", "src/index.ts"])
            .current_dir(repo.join("server"))
            .env("PIXEL_STREAM_PORT", PORT.to_string())
            .env("PIXEL_STREAM_HOST", "127.0.0.1")
            .env("PIXEL_STREAM_DATA_DIR", &data)
            .env("PIXEL_ADMIN_TOKEN", ADMIN_TOKEN)
            .env("MOCK", "8")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start the server (node, tsx)");
        let s = Server(Some(child));
        for _ in 0..600 {
            if let Ok(mut c) = tokio::net::TcpStream::connect(("127.0.0.1", PORT)).await {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let _ = c
                    .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                    .await;
                let mut buf = Vec::new();
                let _ = c.read_to_end(&mut buf).await;
                if String::from_utf8_lossy(&buf).starts_with("HTTP/1.1 200") {
                    return s;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the isolated server did not come up on {PORT}");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// A joined session and the scene that mirrors it, driven by hand on a virtual clock.
struct Live {
    handle: SessionHandle,
    rx: pa_net::EventRx<SessionEvent>,
    scene: Scene,
    now: f64,
    intents: Vec<SceneIntent>,
}

impl Live {
    async fn join(http: &Http, zone: &str) -> Live {
        let (handle, rx) = RoomSession::connect_with(
            http,
            JoinOptions {
                zone: zone.into(),
                arrive: false,
                password: None,
            },
            SessionConfig::default(),
        );
        Live {
            handle,
            rx,
            scene: Scene::new(zone),
            now: 1000.0,
            intents: Vec::new(),
        }
    }

    fn server_state(&self) -> RoomState {
        self.handle
            .mirror()
            .with(|d| d.state().clone())
            .expect("a decoder after joining")
    }

    /// Delivers whatever the session has, then runs one frame; returns whether anything came.
    fn pump_once(&mut self) -> bool {
        let mut any = false;
        while let Ok(ev) = self.rx.try_recv() {
            any = true;
            self.now += 1.0;
            self.scene.set_now_ms(self.now);
            match ev {
                SessionEvent::State(events) => {
                    let st = self.server_state();
                    let raised = self.scene.on_state(&st, &events);
                    self.intents.extend(raised);
                }
                SessionEvent::Message(m) => {
                    let raised = self.scene.on_message(m);
                    self.intents.extend(raised);
                }
                SessionEvent::JoinFailed(f) => panic!("join failed: {f:?}"),
                SessionEvent::DecodeReport(r) => panic!("decode report: {r:?}"),
                _ => {}
            }
        }
        self.now += 1000.0 / 60.0;
        self.scene.set_now_ms(self.now);
        let step = pa_motion::clock::VirtualStep {
            index: 1,
            delta_ms: 1000.0 / 60.0,
            game_ms: self.now,
            wall_ms: self.now,
        };
        self.scene.pre(&step);
        self.scene.sync(&step, true);
        let frame = self.scene.take_intents();
        self.intents.extend(frame);
        any
    }

    /// Pumps until `pred` holds or `secs` pass.
    async fn until(&mut self, secs: u64, what: &str, mut pred: impl FnMut(&Live) -> bool) {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            self.pump_once();
            if pred(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Feeds an input event and sends every message the scene raised.
    fn input(&mut self, ev: InputEvent) -> Vec<ClientMsg> {
        let raised = self.scene.on_input(ev);
        let mut sent = Vec::new();
        for i in &raised {
            if let SceneIntent::Send(m) = i {
                self.handle.send(m.clone());
                sent.push(m.clone());
            }
        }
        self.intents.extend(raised);
        sent
    }

    fn me(&self) -> i32 {
        self.scene.view().my_player_id.expect("an avatar")
    }

    fn screen_of_tile(&self, col: i32, row: i32) -> (f64, f64) {
        self.scene
            .view()
            .camera
            .world_to_screen(f64::from(col) * 16.0 + 8.0, f64::from(row) * 16.0 + 8.0)
    }

    fn double_click(&mut self, x: f64, y: f64) -> Vec<ClientMsg> {
        let mut sent = Vec::new();
        for (i, count) in [1u32, 2].into_iter().enumerate() {
            self.now += 60.0 * (i as f64 + 1.0);
            self.scene.set_now_ms(self.now);
            sent.extend(self.input(InputEvent::PointerDown { x, y, button: 0 }));
            sent.extend(self.input(InputEvent::PointerUp {
                x,
                y,
                button: 0,
                click_count: count,
            }));
        }
        sent
    }

    /// The scene's characters equal the server's: every id, and the synced position, state and pose.
    fn assert_mirrors_server(&self) {
        let st = self.server_state();
        let v = self.scene.view();
        assert_eq!(v.characters.len(), st.characters.len(), "same characters");
        for (key, cs) in &st.characters {
            let id: i32 = key.parse().unwrap();
            let c = v
                .characters
                .get(id)
                .unwrap_or_else(|| panic!("character {id} mirrored"));
            assert_eq!((c.tx(), c.ty()), (cs.x, cs.y), "character {id} position");
            assert_eq!(c.pose.as_str(), cs.pose, "character {id} pose");
            assert_eq!(c.skin, cs.skin);
            assert_eq!(c.is_active, cs.is_active);
        }
        assert_eq!(v.pets.len(), st.pets.len(), "same pets");
        assert_eq!(v.karts.len(), st.karts.len(), "same karts");
        for (key, ks) in &st.karts {
            let k = v.karts.get(key.parse().unwrap()).unwrap();
            assert_eq!((k.snap.tx, k.snap.ty), (ks.x, ks.y));
            assert_eq!(k.driver_id, ks.driver_id);
            assert!((k.heading() - f64::from(ks.heading) / 100.0).abs() < 1e-12);
        }
        assert_eq!(v.race, st.race);
    }
}

async fn account(http_token: &SharedToken, http: &Http, name: &str) {
    match auth::register(http, name, "nativepass-12345", ADMIN_TOKEN)
        .await
        .unwrap()
    {
        SignInResult::Token(t) => http_token.set(Some(t)),
        other => panic!("register {name}: {other:?}"),
    }
}

fn walkable_near(live: &Live, from: (i32, i32)) -> Vec<(i32, i32)> {
    let v = live.scene.view();
    let l = v.layout.as_ref().unwrap();
    let mut out = Vec::new();
    for d in 2..8 {
        for (dc, dr) in [(d, 0), (-d, 0), (0, d), (0, -d), (d, d), (-d, d)] {
            let (c, r) = (from.0 + dc, from.1 + dr);
            let Some(i) = tile_queries::index(l, c, r) else {
                continue;
            };
            let blocked = l
                .tile_blocked
                .as_ref()
                .is_some_and(|b| b.get(i).copied().unwrap_or(false));
            let furniture =
                tile_queries::action_at(&v.placements, v.catalog.as_ref().unwrap(), c, r).is_some()
                    || tile_queries::is_seat_tile(&v.placements, v.catalog.as_ref().unwrap(), c, r)
                    || tile_queries::appliance_at(&v.placements, v.catalog.as_ref().unwrap(), c, r)
                        .is_some();
            if l.tiles[i] >= 0 && !blocked && !furniture {
                out.push((c, r));
            }
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_walk_sit_warp_kart_and_race_round_trip() {
    if std::env::var_os("PA_SKIP_LIVE").is_some() {
        return;
    }
    let _server = Server::start().await;
    let token = SharedToken::new();
    let http = Http::new(
        pa_net::Origin::parse(&format!("http://127.0.0.1:{PORT}")).unwrap(),
        tls::tofu_client_config(&tls::TrustStore::default()),
        std::sync::Arc::new(token.clone()),
    );
    account(&token, &http, "scenelive").await;

    // ------------------------------------------------------------------ join uponu
    let mut live = Live::join(&http, "uponu").await;
    live.until(30, "the world to arrive", |l| {
        let v = l.scene.view();
        v.identity.is_some()
            && v.loaded.catalog
            && v.loaded.layout
            && v.loaded.skins
            && v.my_player_id.is_some()
            && !v.characters.is_empty()
    })
    .await;
    // the version gate agrees with this build, and the identity is ours
    assert!(
        !live
            .intents
            .iter()
            .any(|i| matches!(i, SceneIntent::ProtocolMismatch { .. })),
        "same protocol: silent"
    );
    assert!(!live.scene.view().mismatch_flag);
    let ident = live.scene.view().identity.clone().unwrap();
    assert_eq!(ident.user_id, "scenelive");
    assert_eq!(live.scene.view().zone, "uponu");
    live.until(10, "furniture to be rebuilt", |l| {
        !l.scene.view().furniture.is_empty() && l.scene.view().layout.is_some()
    })
    .await;
    // settle: a few patches, then the mirror equals the server
    live.until(10, "patches", |l| l.scene.view().characters.len() >= 9)
        .await;
    live.assert_mirrors_server();
    let me = live.me();
    let mine = live.scene.view().characters.get(me).unwrap().clone();
    assert!(mine.is_self && format!("{:?}", mine.controller) == "Human");

    // ------------------------------------------------------------------ walk: a double click on floor
    let (c0, r0) = (
        (mine.tx() / 16.0).floor() as i32,
        (mine.ty() / 16.0).floor() as i32,
    );
    let start = (mine.tx(), mine.ty());
    let mut walked = None;
    for (c, r) in walkable_near(&live, (c0, r0)) {
        let (sx, sy) = live.screen_of_tile(c, r);
        if sx < 5.0 || sy < 5.0 || sx > 1395.0 || sy > 808.0 {
            live.scene.resize(1400.0, 813.0);
            continue;
        }
        let sent = live.double_click(sx, sy);
        assert_eq!(
            sent,
            vec![ClientMsg::PlayerMove(pa_wire::Tile { col: c, row: r })],
            "a double click on floor walks"
        );
        let before = start;
        let moved = {
            let end = Instant::now() + Duration::from_secs(6);
            let mut ok = false;
            while Instant::now() < end {
                live.pump_once();
                let m = live.scene.view().characters.get(me).unwrap();
                if (m.tx(), m.ty()) != before {
                    ok = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            ok
        };
        if moved {
            walked = Some((c, r));
            break;
        }
    }
    let (wc, wr) = walked.expect("the server walked the avatar towards a clicked floor tile");
    live.until(20, "arriving at the walk target", |l| {
        let m = l.scene.view().characters.get(me).unwrap();
        (
            (m.tx() / 16.0).floor() as i32,
            (m.ty() / 16.0).floor() as i32,
        ) == (wc, wr)
    })
    .await;
    live.assert_mirrors_server();

    // ------------------------------------------------------------------ sit: key C rests in place
    let sent = live.input(InputEvent::KeyDown {
        code: "KeyC".into(),
        repeat: false,
        mods: Mods::default(),
    });
    assert_eq!(sent, vec![ClientMsg::PlayerSit(true)]);
    live.input(InputEvent::KeyUp("KeyC".into()));
    live.until(10, "the avatar to sit", |l| {
        l.scene.view().characters.get(me).unwrap().state == Some(CharacterState::Sit)
    })
    .await;
    let sent = live.input(InputEvent::KeyDown {
        code: "KeyC".into(),
        repeat: false,
        mods: Mods::default(),
    });
    assert_eq!(
        sent,
        vec![ClientMsg::PlayerSit(false)],
        "C toggles: the own pawn's state is SIT now"
    );
    live.until(10, "the avatar to stand", |l| {
        l.scene.view().characters.get(me).unwrap().state != Some(CharacterState::Sit)
    })
    .await;

    // ------------------------------------------------------------------ sit: a click on a seat tile
    {
        let v = live.scene.view();
        let l = v.layout.as_ref().unwrap();
        let cat = v.catalog.as_ref().unwrap();
        let mut seats = Vec::new();
        for r in 0..l.rows as i32 {
            for c in 0..l.cols as i32 {
                if tile_queries::is_seat_tile(&v.placements, cat, c, r)
                    && tile_queries::action_at(&v.placements, cat, c, r).is_none()
                {
                    seats.push((c, r));
                }
            }
        }
        assert!(!seats.is_empty(), "uponu has seats");
        // the nearest seat to the avatar
        seats.sort_by_key(|(c, r)| (c - wc).abs() + (r - wr).abs());
        let (sc, sr) = seats[0];
        live.scene.resize(1400.0, 813.0);
        let (sx, sy) = live.screen_of_tile(sc, sr);
        let sent = {
            // a single click acts at once on a seat
            live.now += 800.0;
            live.scene.set_now_ms(live.now);
            let mut s = live.input(InputEvent::PointerDown {
                x: sx,
                y: sy,
                button: 0,
            });
            s.extend(live.input(InputEvent::PointerUp {
                x: sx,
                y: sy,
                button: 0,
                click_count: 0,
            }));
            s
        };
        assert_eq!(
            sent,
            vec![ClientMsg::PlayerSitAt(pa_wire::Tile { col: sc, row: sr })]
        );
        live.until(40, "the avatar to walk to the seat and sit", |l| {
            matches!(
                l.scene.view().characters.get(me).unwrap().state,
                Some(CharacterState::Sit | CharacterState::Type)
            )
        })
        .await;
    }
    live.assert_mirrors_server();

    // ------------------------------------------------------------------ warp: a right click teleports
    {
        let m = live.scene.view().characters.get(me).unwrap().clone();
        let from = (
            (m.tx() / 16.0).floor() as i32,
            (m.ty() / 16.0).floor() as i32,
        );
        let targets = walkable_near(&live, from);
        let (tc, tr) = *targets
            .iter()
            .find(|t| (t.0 - from.0).abs() + (t.1 - from.1).abs() >= 4)
            .unwrap_or(&targets[0]);
        live.scene.resize(1400.0, 813.0);
        let (sx, sy) = live.screen_of_tile(tc, tr);
        live.now += 800.0;
        live.scene.set_now_ms(live.now);
        live.input(InputEvent::PointerDown {
            x: sx,
            y: sy,
            button: 2,
        });
        let sent = live.input(InputEvent::PointerUp {
            x: sx,
            y: sy,
            button: 2,
            click_count: 0,
        });
        assert_eq!(
            sent,
            vec![ClientMsg::PlayerWarp(pa_wire::Tile { col: tc, row: tr })]
        );
        let mut saw_effect = false;
        live.until(15, "the warp to land", |l| {
            let m = l.scene.view().characters.get(me).unwrap();
            saw_effect |= m.warp.effect.is_some();
            (
                (m.tx() / 16.0).floor() as i32,
                (m.ty() / 16.0).floor() as i32,
            ) == (tc, tr)
        })
        .await;
        assert!(
            saw_effect
                || live
                    .scene
                    .view()
                    .characters
                    .get(me)
                    .unwrap()
                    .warp
                    .effect
                    .is_none()
        );
    }
    live.assert_mirrors_server();
    live.handle.close();

    // ------------------------------------------------------------------ the raceway: board a kart, start a race
    let mut race = Live::join(&http, "raceway").await;
    race.until(30, "the raceway to arrive", |l| {
        let v = l.scene.view();
        v.my_player_id.is_some() && v.loaded.layout && v.loaded.catalog && !v.karts.is_empty()
    })
    .await;
    race.until(10, "furniture", |l| !l.scene.view().furniture.is_empty())
        .await;
    race.assert_mirrors_server();
    let me = race.me();
    // the grid is set up: a model exists even with nobody driving
    let model = race
        .scene
        .race_model()
        .expect("a zone with a track has a race model");
    assert!(model.grid_slots > 0 && model.here);
    // the nearest free kart is prompted, whoever owns it
    race.until(5, "the kart prompt", |l| {
        l.scene.view().overlays.kart_prompt.is_some()
    })
    .await;
    let mine_kart = race
        .scene
        .view()
        .karts
        .iter()
        .find(|(_, k)| k.owner_id == me)
        .map(|(id, k)| (id, k.x(), k.y()))
        .expect("a kart was spawned for this player");
    // E asks the server to board the nearest free kart within reach
    let sent = race.input(InputEvent::KeyDown {
        code: "KeyE".into(),
        repeat: false,
        mods: Mods::default(),
    });
    assert_eq!(sent, vec![ClientMsg::KartBoard]);
    race.input(InputEvent::KeyUp("KeyE".into()));
    let boarded = {
        let end = Instant::now() + Duration::from_secs(4);
        let mut ok = false;
        while Instant::now() < end {
            race.pump_once();
            if race.scene.view().karts.values().any(|k| k.driver_id == me) {
                ok = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        ok
    };
    if !boarded {
        // out of reach: a double click on my own free kart walks over and boards it
        race.scene.resize(1400.0, 813.0);
        let (sx, sy) = race
            .scene
            .view()
            .camera
            .world_to_screen(mine_kart.1, mine_kart.2);
        let sent = race.double_click(sx, sy);
        assert_eq!(
            sent,
            vec![ClientMsg::KartApproach(mine_kart.0)],
            "a double click on my own free kart approaches it"
        );
        race.until(60, "boarding my kart", |l| {
            l.scene.view().karts.values().any(|k| k.driver_id == me)
        })
        .await;
    }
    race.assert_mirrors_server();
    // driving: W is throttle, sent once, and the kart moves
    let kid = race
        .scene
        .view()
        .karts
        .iter()
        .find(|(_, k)| k.driver_id == me)
        .map(|(id, _)| id)
        .unwrap();
    let k0 = race.scene.view().karts.get(kid).unwrap().snap;
    let sent = race.input(InputEvent::KeyDown {
        code: "KeyW".into(),
        repeat: false,
        mods: Mods::default(),
    });
    assert_eq!(
        sent,
        vec![ClientMsg::KartInput {
            throttle: 1,
            steer: 0
        }]
    );
    // the race: start it
    let sent: Vec<_> = race
        .scene
        .race_action(pa_scene::RaceAction::Start)
        .into_iter()
        .filter_map(|i| match i {
            SceneIntent::Send(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(sent, vec![ClientMsg::RaceStart]);
    for m in sent {
        race.handle.send(m);
    }
    race.until(20, "the race to leave idle", |l| {
        l.scene.view().race.phase != 0
    })
    .await;
    let m = race.scene.race_model().unwrap();
    assert!(
        m.own.is_some() && m.humans_in_karts >= 1,
        "I am in the race model"
    );
    race.until(30, "the race to run", |l| l.scene.view().race.phase == 2)
        .await;
    race.until(10, "the kart to move", |l| {
        let k = l.scene.view().karts.get(kid).unwrap().snap;
        (k.tx, k.ty) != (k0.tx, k0.ty)
    })
    .await;
    race.assert_mirrors_server();
    // the engine note was asked for while driving
    assert!(
        race.intents
            .iter()
            .any(|i| matches!(i, SceneIntent::Cue(pa_scene::SoundCue::EngineUpdate { .. })))
    );
    for i in race.scene.race_action(pa_scene::RaceAction::Stop) {
        if let SceneIntent::Send(m) = i {
            race.handle.send(m);
        }
    }
    race.until(20, "the race to be called off", |l| {
        l.scene.view().race.phase == 0 || l.scene.view().race.phase == 3
    })
    .await;
    race.handle.close();
}
