//! Headless live test: two sessions against an isolated MOCK=8 server on port 2735 (acceptance 2):
//! the owner makes a zone private, opens its settings, invites the second session, which answers
//! the prompt through the real menus and gets the travel intent. WIRE-52: the zone list refreshes
//! on join, on `requestZones` (the Space popover) and on the broadcast after an in-room zone
//! message, and nowhere else (a REST-side owner change stays invisible until one of those).
//!
//! The server is `node --import tsx src/index.ts` started here with its own data directory under
//! `native/target/test-data/2735` and stopped by the PID this test spawned (never by pattern).
//! `PA_SKIP_LIVE=1` skips it where there is no node. Both accounts are admins (an account is made
//! with the admin token: that is the only way to create a local one), so privacy does not stop
//! either of them; the invite flow is what is under test, not the gate.
#![allow(missing_docs)]

use std::time::{Duration, Instant};

use egui_kittest::kittest::Queryable;
use pa_kit::testing::harness_state;
use pa_net::auth::{self, SignInResult};
use pa_net::{
    Http, JoinOptions, RoomSession, SessionConfig, SessionEvent, SessionHandle, SharedToken, tls,
};
use pa_scene::{Scene, SceneIntent};
use pa_ui_menus::{Intent, MenuState, Popover, TopBar};
use pa_wire::ClientMsg;
use serde_json::json;

const PORT: u16 = 2735;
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

/// A joined session, the scene that mirrors its messages and the menus over it.
struct Live {
    handle: SessionHandle,
    rx: pa_net::EventRx<SessionEvent>,
    scene: Scene,
    menus: MenuState,
    /// What the menus asked for and the app has not run yet.
    out: Vec<Intent>,
    /// Every scene intent seen.
    seen: Vec<SceneIntent>,
}

impl Live {
    fn join(http: &Http, zone: &str) -> Live {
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
            menus: MenuState::default(),
            out: Vec::new(),
            seen: Vec::new(),
        }
    }

    /// Delivers what the session has: messages go through the scene, whose intents go through the
    /// menus.
    fn pump(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                SessionEvent::Message(m) => {
                    let raised = self.scene.on_message(m);
                    for i in raised {
                        let view = self.scene.view().clone();
                        if let Some(v) = self.menus.on_scene_intent(&i, &view) {
                            self.out.extend(v);
                        }
                        self.seen.push(i);
                    }
                }
                SessionEvent::JoinFailed(f) => panic!("join failed: {f:?}"),
                SessionEvent::DecodeReport(r) => panic!("decode report: {r:?}"),
                _ => {}
            }
        }
    }

    /// Runs what the menus asked: room messages are sent, the rest is returned.
    fn run_intents(&mut self) -> Vec<Intent> {
        let mut rest = Vec::new();
        for i in std::mem::take(&mut self.out) {
            match i {
                Intent::Send(m) => self.handle.send(m),
                other => rest.push(other),
            }
        }
        rest
    }
}

async fn until<T>(secs: u64, what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn http_for(name: &str) -> Http {
    let token = SharedToken::new();
    let http = Http::new(
        pa_net::Origin::parse(&format!("http://127.0.0.1:{PORT}")).unwrap(),
        tls::tofu_client_config(&tls::TrustStore::default()),
        std::sync::Arc::new(token.clone()),
    );
    match auth::register(&http, name, "nativepass-12345", ADMIN_TOKEN)
        .await
        .unwrap()
    {
        SignInResult::Token(t) => token.set(Some(t)),
        other => panic!("register {name}: {other:?}"),
    }
    http
}

fn zone<'a>(l: &'a Live, id: &str) -> Option<&'a pa_shared::zones::ZoneConfig> {
    l.scene.view().zones.iter().find(|z| z.id == id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_private_zone_invite_accept_travels_and_the_zone_list_refreshes_where_it_should() {
    if std::env::var_os("PA_SKIP_LIVE").is_some() {
        return;
    }
    let _server = Server::start().await;
    let http_a = http_for("menusa").await;
    let http_b = http_for("menusb").await;

    // ------------------------------------------------------------------ both join uponu
    let mut a = Live::join(&http_a, "uponu");
    // B is in ANOTHER zone: each zone is its own room, so the in-room broadcast cannot reach it.
    let b = Live::join(&http_b, "raceway");
    // B lives inside a harness so its menus are DRAWN and answered by a click.
    let mut hb = harness_state((1400.0, 900.0), b, |ui, l: &mut Live| {
        let view = l.scene.view().clone();
        let out = TopBar::show(ui.ctx(), &view, &mut l.menus);
        l.out.extend(out);
    });
    until(30, "A's world", || {
        a.pump();
        (a.scene.view().identity.is_some() && !a.scene.view().zones.is_empty()).then_some(())
    })
    .await;
    until(30, "B's world", || {
        hb.state_mut().pump();
        let l = hb.state();
        (l.scene.view().identity.is_some() && !l.scene.view().zones.is_empty()).then_some(())
    })
    .await;
    // WIRE-52, point 1: the list arrived on join. `monza` has no owner yet.
    assert_eq!(zone(&a, "monza").expect("monza is listed").owner_id, None);
    assert!(!zone(&a, "monza").unwrap().private);

    // ------------------------------------------------------------------ a REST-side change
    // A is admin: take `monza` over the REST route. Nothing refreshes A's list.
    let r = pa_net::routes::admin::call_raw(
        &http_a,
        "PUT",
        "/admin/zone/monza/owner",
        Some(&json!({"ownerId": "menusa"})),
    )
    .await;
    assert!(r.ok, "set owner over REST: {r:?}");
    tokio::time::sleep(Duration::from_millis(600)).await;
    a.pump();
    assert_eq!(
        zone(&a, "monza").unwrap().owner_id,
        None,
        "WIRE-52: a REST-side change stays invisible until a refresh point"
    );

    // ------------------------------------------------------------------ point 2: the Space popover
    let intents = a.menus.toggle_menu(Popover::Space);
    assert!(intents.contains(&Intent::Send(ClientMsg::RequestZones)));
    a.out.extend(intents);
    a.run_intents();
    until(15, "the requestZones answer", || {
        a.pump();
        (zone(&a, "monza").unwrap().owner_id.as_deref() == Some("menusa")).then_some(())
    })
    .await;

    // ------------------------------------------------------------------ point 3: the broadcast
    // The owner makes the zone private, as the dialog's toggle does.
    a.handle.send(ClientMsg::ZoneSetPrivate {
        id: "monza".into(),
        private: true,
    });
    until(15, "the broadcast zoneList", || {
        a.pump();
        zone(&a, "monza").unwrap().private.then_some(())
    })
    .await;
    // B's room handled none of this: its list is stale.
    hb.state_mut().pump();
    assert!(
        !zone(hb.state(), "monza").unwrap().private,
        "WIRE-52: the broadcast reaches only the room that handled the message"
    );

    // ------------------------------------------------------------------ the zone settings dialog
    a.handle.send(ClientMsg::ZoneMembers("monza".into()));
    a.handle.send(ClientMsg::RequestUserList);
    until(15, "the members and the user list", || {
        a.pump();
        (a.menus.dialogs.is_open() && !a.menus.space.users.lock().unwrap().is_empty()).then_some(())
    })
    .await;
    let dlg = a.menus.space.zone_dlg.clone().expect("the dialog's state");
    assert_eq!(dlg.lock().unwrap().id, "monza");
    assert!(dlg.lock().unwrap().private);
    assert_eq!(
        dlg.lock()
            .unwrap()
            .owner
            .as_ref()
            .map(|m| m.user_id.as_str()),
        Some("menusa")
    );
    let ids: Vec<String> = a
        .menus
        .space
        .users
        .lock()
        .unwrap()
        .iter()
        .map(|u| u.user_id.clone())
        .collect();
    assert!(
        ids.contains(&"menusb".to_owned()),
        "the directory lists B: {ids:?}"
    );

    // ------------------------------------------------------------------ invite
    a.handle.send(ClientMsg::ZoneInvite {
        id: "monza".into(),
        user_id: "menusb".into(),
    });
    until(15, "the invite answer", || {
        a.pump();
        dlg.lock().unwrap().invite_msg.is_some().then_some(())
    })
    .await;
    assert_eq!(
        dlg.lock().unwrap().invite_msg.as_ref().unwrap().0,
        "Invite sent to menusb."
    );

    // ------------------------------------------------------------------ B is asked, and joins
    until(15, "B's invite prompt", || {
        hb.state_mut().pump();
        hb.state().menus.dialogs.is_open().then_some(())
    })
    .await;
    hb.run();
    assert!(
        hb.query_all_by_label_contains("invites you into their zone")
            .next()
            .is_some(),
        "the prompt names the inviter and the zone"
    );
    hb.get_by_label("Join").click();
    hb.run();
    let rest = hb.state_mut().run_intents();
    assert!(rest.is_empty(), "{rest:?}");
    // The server answers `zoneInviteAccepted`; the scene turns it into a restart: the travel intent.
    until(15, "the travel intent", || {
        hb.state_mut().pump();
        hb.state().seen.iter().find_map(|i| match i {
            SceneIntent::Restart { zone, arrive } => Some((zone.clone(), *arrive)),
            _ => None,
        })
    })
    .await;
    let restart = hb
        .state()
        .seen
        .iter()
        .find_map(|i| match i {
            SceneIntent::Restart { zone, arrive } => Some((zone.clone(), *arrive)),
            _ => None,
        })
        .unwrap();
    assert_eq!(restart, ("monza".to_owned(), true));

    // ------------------------------------------------------------------ and A hears about it
    until(15, "A's result line", || {
        a.pump();
        a.seen.iter().find_map(|i| match i {
            SceneIntent::Chat(pa_scene::ChatEvent::System(t)) if t.contains("joined") => {
                Some(t.clone())
            }
            _ => None,
        })
    })
    .await;
}
