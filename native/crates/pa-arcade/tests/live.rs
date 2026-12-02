#![allow(clippy::print_stderr)]
//! Headless sessions against an isolated server (MOCK=8, port 2723, `ARCADE_CONTENT_DIR` pointing
//! at a scratch directory with a two-game catalog): the catalog, the allow-list, the authenticated
//! content download, the save protocol with its size limits, and the lobby flows of ARCADE-32..38,
//! 56 and 57 with two real sessions driving two `Arcade` controllers.
//!
//! One test, because the server is one process and its phases depend on each other.

mod common;

use common::*;
use pa_arcade::ipc::HostMsg;
use pa_arcade::{
    Arcade, ContentError, ContentResult, Intent, SAVE_MAX_BYTES, download_content, fetch_allowed,
    fetch_catalog, fetch_content,
};
use pa_net::auth::{self, SignInResult};
use pa_net::{
    Http, JoinOptions, NetError, Origin, RoomSession, SessionConfig, SessionEvent, SessionHandle,
    SharedToken, tls,
};
use pa_wire::{ClientMsg, ServerMsg};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PORT: u16 = 2723;
const ADMIN_TOKEN: &str = "nativetest12";
const PASSWORD: &str = "nativepass-12345";

fn repo() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

struct Server {
    child: Option<std::process::Child>,
}

impl Server {
    async fn start(content: &std::path::Path) -> Option<Server> {
        let repo = repo();
        if !repo.join("server/node_modules").exists() {
            eprintln!("skipped: server/node_modules is missing");
            return None;
        }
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
            .env("ARCADE_CONTENT_DIR", content)
            .env("MOCK", "8")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let mut s = Server { child: Some(child) };
        for _ in 0..600 {
            if let Ok(mut c) = tokio::net::TcpStream::connect(("127.0.0.1", PORT)).await {
                let _ = c
                    .write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                    .await;
                let mut buf = Vec::new();
                let _ = c.read_to_end(&mut buf).await;
                if String::from_utf8_lossy(&buf).starts_with("HTTP/1.1 200") {
                    return Some(s);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        s.kill();
        panic!("the isolated server did not come up on {PORT}");
    }

    /// Kills the child that owns the port.
    fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
    }
}

fn http(token: Option<&str>) -> Http {
    let t = SharedToken::new();
    t.set(token.map(str::to_owned));
    Http::new(
        Origin::parse(&format!("http://127.0.0.1:{PORT}")).unwrap(),
        tls::tofu_client_config(&tls::TrustStore::default()),
        std::sync::Arc::new(t),
    )
}

struct Client {
    http: Http,
    handle: SessionHandle,
    rx: pa_net::EventRx<SessionEvent>,
    refused: usize,
}

impl Client {
    async fn join(name: &str) -> Client {
        let anon = http(None);
        let token = match auth::register(&anon, name, PASSWORD, ADMIN_TOKEN)
            .await
            .unwrap()
        {
            SignInResult::Token(t) => t,
            other => panic!("{other:?}"),
        };
        let http = http(Some(&token));
        let (handle, mut rx) = RoomSession::connect_with(
            &http,
            JoinOptions {
                zone: "uponu".into(),
                arrive: false,
                password: None,
            },
            SessionConfig::default(),
        );
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let e = tokio::time::timeout(end - Instant::now(), rx.recv())
                .await
                .expect("joined in time")
                .expect("stream");
            if e == SessionEvent::Joined {
                break;
            }
        }
        Client {
            http,
            handle,
            rx,
            refused: 0,
        }
    }

    /// Room messages that arrived so far.
    fn drain(&mut self) -> Vec<ServerMsg> {
        let mut out = Vec::new();
        while let Ok(e) = self.rx.try_recv() {
            match e {
                SessionEvent::Message(m) => out.push(m),
                SessionEvent::SendRefused { .. } => self.refused += 1,
                _ => {}
            }
        }
        out
    }

    /// Waits for a message satisfying `pred` (others are returned too, in order).
    async fn wait(
        &mut self,
        secs: u64,
        pred: impl Fn(&ServerMsg) -> bool,
    ) -> Option<Vec<ServerMsg>> {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut seen = Vec::new();
        while Instant::now() < end {
            for m in self.drain() {
                let hit = pred(&m);
                seen.push(m);
                if hit {
                    return Some(seen);
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        None
    }

    fn send_all(&self, intents: &[Intent]) {
        for i in intents {
            if let Intent::Send(m) = i {
                self.handle.send(m.clone());
            }
        }
    }
}

fn is_save(game: &str) -> impl Fn(&ServerMsg) -> bool + '_ {
    move |m| matches!(m, ServerMsg::ArcadeSaveData { game: g, .. } if g == game)
}

fn save_data(msgs: &[ServerMsg]) -> Option<Option<Vec<u8>>> {
    msgs.iter().rev().find_map(|m| match m {
        ServerMsg::ArcadeSaveData { data, .. } => Some(data.clone()),
        _ => None,
    })
}

/// Forwards what a client's session said to its arcade and sends what the arcade asks for.
fn pump(c: &mut Client, h: &mut egui_kittest::Harness<'static, App>) {
    for m in c.drain() {
        let out = h.state_mut().a.on_server_msg(&m);
        c.send_all(&out);
    }
    settle(h);
    let out = take(h);
    c.send_all(&out);
}

async fn settle_all(cs: &mut [(&mut Client, &mut egui_kittest::Harness<'static, App>)]) {
    for _ in 0..25 {
        tokio::time::sleep(Duration::from_millis(40)).await;
        for (c, h) in cs.iter_mut() {
            pump(c, h);
        }
    }
}

fn app_with_helpers(fleet: &Fleet) -> egui_kittest::Harness<'static, App> {
    let mut a = Arcade::with_launcher(fleet.launcher());
    a.set_zone("uponu");
    app(a)
}

/// `open` -> the real catalog and allow-list -> the picker, for one client.
async fn open_picker_live(
    c: &Client,
    h: &mut egui_kittest::Harness<'static, App>,
    col: i32,
    row: i32,
) {
    let out = h.state_mut().a.open(col, row);
    let mut next = Vec::new();
    for i in &out {
        match i {
            Intent::FetchCatalog { ticket } => {
                let games = fetch_catalog(&c.http).await;
                next.extend(h.state_mut().a.on_catalog(*ticket, games));
            }
            Intent::FetchAllowed { .. } => next.push(i.clone()),
            _ => {}
        }
    }
    for i in next {
        if let Intent::FetchAllowed {
            ticket,
            zone,
            cabinet,
        } = i
        {
            let allowed = fetch_allowed(&c.http, &zone, &cabinet).await;
            h.state_mut().a.on_allowed(ticket, allowed);
        }
    }
    h.run();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn arcade_against_a_live_server() {
    let content = repo().join("native/target/test-data/arcade-content-2723");
    let _ = std::fs::remove_dir_all(&content);
    std::fs::create_dir_all(&content).unwrap();
    std::fs::write(
        content.join("catalog.json"),
        r#"[{"id":"dos","title":"Dos Game","blurb":"A <b>DOS</b> game","emulator":"jsdos","file":"dos game.jsdos","version":"abc","multiplayer":true,"maxPlayers":4},
            {"id":"solo","title":"Solo","emulator":"jsdos","file":"solo.jsdos"},
            {"id":"fake","title":"Fake","emulator":"jsdos","file":"fake.jsdos"},
            {"id":"nova","title":"Nova","emulator":"emulatorjs","file":"nova.nes","core":"nes"}]"#,
    )
    .unwrap();
    std::fs::write(content.join("dos game.jsdos"), b"PK\x03\x04dos-bundle").unwrap();
    std::fs::write(content.join("solo.jsdos"), b"PK\x03\x04solo").unwrap();
    std::fs::write(content.join("fake.jsdos"), b"<html>login</html>").unwrap();
    std::fs::write(content.join("nova.nes"), b"NES\x1a").unwrap();
    let Some(_server) = Server::start(&content).await else {
        return;
    };

    // ---- catalog and allow-list (ARCADE-03, 04, 43) ----------------------------------------------------------
    let mut a = Client::join("arcA").await;
    let games = fetch_catalog(&a.http).await;
    assert_eq!(
        games.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["dos", "solo", "fake", "nova"]
    );
    assert!(
        games[0].multiplayer
            && games[0].max_players == 4
            && games[0].version.as_deref() == Some("abc")
    );
    assert_eq!(games[1].blurb, "");
    let allowed = fetch_allowed(&a.http, "uponu", "3,4").await.unwrap();
    assert_eq!(
        allowed,
        ["dos", "solo", "fake", "nova"],
        "no override, no default: every catalog game"
    );
    assert!(
        fetch_allowed(&http(None), "uponu", "-3,4").await.is_some(),
        "public: no bearer needed"
    );

    // ---- authenticated content with the ZIP check (ARCADE-17..20) -------------------------------------------
    let path = pa_arcade::game_content_path(&games[0]);
    assert_eq!(path, "/arcade/content/dos%20game.jsdos?v=abc");
    assert_eq!(
        download_content(&a.http, &path).await.unwrap(),
        b"PK\x03\x04dos-bundle"
    );
    assert!(matches!(
        download_content(&http(None), &path).await,
        Err(ContentError::Net(NetError::Unauthorized))
    ));
    assert!(matches!(
        download_content(&a.http, "/arcade/content/fake.jsdos").await,
        Err(ContentError::NotZip)
    ));
    assert_eq!(
        download_content(&a.http, "/arcade/content/nova.nes")
            .await
            .unwrap(),
        b"NES\x1a"
    );
    assert!(matches!(
        download_content(&a.http, "/arcade/content/missing.jsdos").await,
        Err(ContentError::Net(NetError::Status { .. }))
    ));
    // What the helper is told for each of those.
    assert_eq!(
        fetch_content(&http(None), &path).await,
        ContentResult::status(401)
    );
    assert_eq!(
        fetch_content(&a.http, &path).await,
        ContentResult::ok(b"PK\x03\x04dos-bundle".to_vec())
    );
    let r = fetch_content(&a.http, "/arcade/content/fake.jsdos").await;
    assert_eq!(r.status, 200);
    assert!(
        !r.body.starts_with(b"PK"),
        "passed on so the helper says 'server outdated'"
    );
    assert_eq!(
        fetch_content(&a.http, "/arcade/content/missing.jsdos")
            .await
            .status,
        404
    );

    // ---- saves (ARCADE-28..31, 54, WIRE-46) ------------------------------------------------------------------------
    a.handle.send(ClientMsg::ArcadeSaveGet("solo".into()));
    let m = a.wait(10, is_save("solo")).await.expect("a reply");
    assert_eq!(save_data(&m), Some(None), "a fresh account has no save");
    a.handle.send(ClientMsg::ArcadeSavePut {
        game: "solo".into(),
        data: vec![1, 2, 3],
    });
    a.handle.send(ClientMsg::ArcadeSaveGet("solo".into()));
    let m = a.wait(10, is_save("solo")).await.unwrap();
    assert_eq!(
        save_data(&m),
        Some(Some(vec![1, 2, 3])),
        "put, then get, in order on one socket"
    );
    // A game the catalog does not have: no reply at all.
    a.handle.send(ClientMsg::ArcadeSaveGet("nothere".into()));
    assert!(a.wait(2, is_save("nothere")).await.is_none());
    // Exactly 4 MiB is stored; one byte more is silently dropped and the old save stays.
    let big = vec![7u8; SAVE_MAX_BYTES];
    a.handle.send(ClientMsg::ArcadeSavePut {
        game: "solo".into(),
        data: big.clone(),
    });
    a.handle.send(ClientMsg::ArcadeSaveGet("solo".into()));
    let m = a.wait(20, is_save("solo")).await.unwrap();
    assert_eq!(
        save_data(&m).flatten().map(|d| d.len()),
        Some(SAVE_MAX_BYTES)
    );
    a.handle.send(ClientMsg::ArcadeSavePut {
        game: "solo".into(),
        data: vec![9u8; SAVE_MAX_BYTES + 1],
    });
    a.handle.send(ClientMsg::ArcadeSaveGet("solo".into()));
    let m = a.wait(20, is_save("solo")).await.unwrap();
    assert_eq!(
        save_data(&m).flatten().map(|d| d[0]),
        Some(7),
        "the oversized put was ignored"
    );
    assert!(
        pa_arcade::put_message("solo", vec![9u8; SAVE_MAX_BYTES + 1]).is_none(),
        "and this client never sends it"
    );
    // Over the 12 MiB frame limit the session refuses to send (the server would close with 1009).
    a.handle.send(ClientMsg::ArcadeSavePut {
        game: "solo".into(),
        data: vec![1u8; 13 * 1024 * 1024],
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    a.drain();
    assert_eq!(a.refused, 1, "refused locally, the socket stays up");
    a.handle.send(ClientMsg::ArcadeSaveReset("solo".into()));
    a.handle.send(ClientMsg::ArcadeSaveGet("solo".into()));
    let m = a
        .wait(10, is_save("solo"))
        .await
        .expect("still connected after the refusal");
    assert_eq!(save_data(&m), Some(None), "reset deletes the row");
    // Saves are per account.
    let mut other = Client::join("arcOther").await;
    a.handle.send(ClientMsg::ArcadeSavePut {
        game: "solo".into(),
        data: vec![4, 4],
    });
    other.handle.send(ClientMsg::ArcadeSaveGet("solo".into()));
    let m = other.wait(10, is_save("solo")).await.unwrap();
    assert_eq!(save_data(&m), Some(None));
    drop(other);

    // ---- the lobby, two sessions driving two controllers (ARCADE-32..38, 56, 57) ---------------------------------
    let (fa, fb) = (Fleet::default(), Fleet::default());
    let mut ha = app_with_helpers(&fa);
    let mut b = Client::join("arcB").await;
    let mut hb = app_with_helpers(&fb);
    a.drain();
    open_picker_live(&a, &mut ha, 3, 4).await;
    open_picker_live(&b, &mut hb, 3, 4).await;
    assert!(has(&ha, "Title dos") || has(&ha, "Dos Game"));
    assert!(has(&ha, "A <b>DOS</b> game · up to 4P"), "markup is text");
    click(&mut ha, "Multiplayer — up to 4 players");
    pump(&mut a, &mut ha);
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(40)).await;
        pump(&mut a, &mut ha);
        if has(&ha, "Players (1/4):") {
            break;
        }
    }
    assert!(has(&ha, "👥 Dos Game — Multiplayer"));
    assert!(
        has(&ha, "Players (1/4):") && has(&ha, "• arca"),
        "member names are the lower-cased login id"
    );
    assert!(has(&ha, "Waiting for players…"));
    click(&mut hb, "Multiplayer — up to 4 players");
    pump(&mut b, &mut hb);
    settle_all(&mut [(&mut a, &mut ha), (&mut b, &mut hb)]).await;
    assert!(has(&ha, "Players (2/4):") && has(&ha, "• arcb") && has(&ha, "Start (2P)"));
    assert!(
        has(&hb, "Players (2/4):") && has(&hb, "Mode: Deathmatch — waiting for the host to start…")
    );
    assert!(!has(&hb, "Start (2P)"));
    // The host switches the mode: the member sees it.
    click(&mut ha, "Co-op");
    pump(&mut a, &mut ha);
    settle_all(&mut [(&mut a, &mut ha), (&mut b, &mut hb)]).await;
    assert!(has(&hb, "Mode: Co-op — waiting for the host to start…"));
    // A third session at the same cabinet is told it is busy only once the match has started; before
    // that it simply joins. Start first.
    click(&mut ha, "Start (2P)");
    pump(&mut a, &mut ha);
    settle_all(&mut [(&mut a, &mut ha), (&mut b, &mut hb)]).await;
    assert_eq!((fa.count(), fb.count()), (1, 1), "both launched a cabinet");
    for (f, host) in [(&fa, true), (&fb, false)] {
        let sent = f.sent(0);
        let HostMsg::Launch { launch } = &sent[0] else {
            panic!("{sent:?}")
        };
        assert_eq!(launch["host"], host);
        assert_eq!(launch["mode"], "coop");
        assert_eq!(launch["nodes"], 2);
        assert_eq!(launch["cabinet"], "3,4");
        assert!(
            launch["alias"]
                .as_str()
                .is_some_and(|s| s.starts_with("ar-") && s.len() == 15)
        );
        assert!(
            matches!(sent[1], HostMsg::Open { .. }),
            "Launch precedes Open"
        );
    }
    assert!(!ha.state().a.dialog_open() && ha.state().a.cabinet_open());
    // ARCADE-57: a join by a member of a started match echoes `started:true`; launched clients ignore it.
    a.handle.send(ClientMsg::ArcadeLobbyJoin {
        game: "dos".into(),
        cabinet: "3,4".into(),
    });
    settle_all(&mut [(&mut a, &mut ha), (&mut b, &mut hb)]).await;
    assert!(!ha.state().a.dialog_open() && !hb.state().a.dialog_open());
    assert_eq!((fa.count(), fb.count()), (1, 1));
    // A third session is busy (running).
    let mut c = Client::join("arcC").await;
    let fc = Fleet::default();
    let mut hc = app_with_helpers(&fc);
    open_picker_live(&c, &mut hc, 3, 4).await;
    click(&mut hc, "Multiplayer — up to 4 players");
    pump(&mut c, &mut hc);
    settle_all(&mut [(&mut c, &mut hc)]).await;
    assert!(has(&hc, "A match is already running at this cabinet."));
    assert!(has(&hc, "Wait for it to finish, then try again."));
    take(&mut hc);
    click_wide_close(&mut hc);
    assert!(!hc.state().a.dialog_open() && !hc.state().a.keyboard_blocked());
    // Leave, per session: A's helper closes, then B's; the emptied match is gone and C can host.
    fa.tell(0, pa_arcade::ipc::HelperMsg::Closed);
    fb.tell(0, pa_arcade::ipc::HelperMsg::Closed);
    for (cl, h) in [(&a, &mut ha), (&b, &mut hb)] {
        let out = h.state_mut().a.poll(1.0);
        assert_eq!(sends(&out), vec![ClientMsg::ArcadeLobbyLeave("3,4".into())]);
        assert_eq!(kb(&out), [true]);
        cl.send_all(&out);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    open_picker_live(&c, &mut hc, 3, 4).await;
    click(&mut hc, "Multiplayer — up to 4 players");
    pump(&mut c, &mut hc);
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(40)).await;
        pump(&mut c, &mut hc);
        if has(&hc, "Players (1/4):") {
            break;
        }
    }
    assert!(has(&hc, "Players (1/4):") && has(&hc, "• arcc") && has(&hc, "Waiting for players…"));
    // Closed (ARCADE-36): the host leaves before the start; a member's dialog closes and its keyboard returns.
    open_picker_live(&b, &mut hb, 3, 4).await;
    click(&mut hb, "Multiplayer — up to 4 players");
    pump(&mut b, &mut hb);
    settle_all(&mut [(&mut c, &mut hc), (&mut b, &mut hb)]).await;
    assert!(has(&hb, "Players (2/4):"));
    click(&mut hc, "Cancel"); // the host dismisses: Leave
    pump(&mut c, &mut hc);
    settle_all(&mut [(&mut c, &mut hc), (&mut b, &mut hb)]).await;
    assert!(
        !hb.state().a.dialog_open(),
        "the dissolved lobby closed on the member"
    );
    assert!(
        !hb.state().a.keyboard_blocked(),
        "and the keyboard came back (ARCADE-52b)"
    );
    assert!(!hc.state().a.dialog_open());

    // ---- ARCADE-56: Leave is per session, whatever cabinet it names ------------------------------------------------
    let mut d = Client::join("arcD").await;
    let mut e = Client::join("arcE").await;
    d.handle.send(ClientMsg::ArcadeLobbyJoin {
        game: "dos".into(),
        cabinet: "1,1".into(),
    });
    d.wait(10, |m| matches!(m, ServerMsg::ArcadeLobby(_)))
        .await
        .expect("hosting 1,1");
    e.handle.send(ClientMsg::ArcadeLobbyJoin {
        game: "dos".into(),
        cabinet: "1,1".into(),
    });
    e.wait(10, |m| matches!(m, ServerMsg::ArcadeLobby(_)))
        .await
        .expect("joined 1,1");
    d.handle.send(ClientMsg::ArcadeLobbyJoin {
        game: "dos".into(),
        cabinet: "2,2".into(),
    });
    d.wait(
        10,
        |m| matches!(m, ServerMsg::ArcadeLobby(v) if v["cabinet"] == "2,2"),
    )
    .await
    .expect("also hosting 2,2");
    d.handle.send(ClientMsg::ArcadeLobbyLeave("2,2".into()));
    let m = e
        .wait(
            10,
            |m| matches!(m, ServerMsg::ArcadeLobby(v) if v["closed"] == true),
        )
        .await
        .expect("the FIRST match was dissolved, not the one named");
    assert!(m.iter().any(
        |x| matches!(x, ServerMsg::ArcadeLobby(v) if v["cabinet"] == "1,1" && v["closed"] == true)
    ));
    // Which is why this client is never in two lobbies: the controller refuses a second open while one is up.
}
