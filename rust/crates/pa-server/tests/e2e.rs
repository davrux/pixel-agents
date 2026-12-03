//! End to end against a RUNNING server: sign in over HTTP, fetch a connect token, connect a real
//! lightyear client over `/ws`, and check join, walking, chat, zone travel and an agent from the
//! feed. Ignored unless `PA_E2E_URL` names the server (with `PA_E2E_USER` / `PA_E2E_PASSWORD`);
//! the server is started by whoever runs this, on a scratch copy of the database.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use lightyear::netcode::{ConnectToken, NetcodeClient};
use lightyear::prelude::client::*;
use lightyear::prelude::*;
use lightyear::websocket::prelude::client::ClientConfig;
use pa_proto::*;
use serde_json::{Value, json};

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn sign_in(base: &str, user: &str, pw: &str) -> String {
    let mut r = agent()
        .post(&format!("{base}/desktop/token"))
        .send_json(json!({ "username": user, "password": pw }))
        .expect("sign-in request");
    let v: Value = r.body_mut().read_json().expect("json");
    v["token"]
        .as_str()
        .unwrap_or_else(|| panic!("sign-in refused: {v}"))
        .to_owned()
}

fn connect_token(base: &str, bearer: &str, query: &str) -> Vec<u8> {
    let mut r = agent()
        .get(&format!("{base}/rs/connect-token{query}"))
        .header("Authorization", &format!("Bearer {bearer}"))
        .call()
        .expect("token request");
    assert_eq!(r.status(), 200, "connect token refused");
    r.body_mut().read_to_vec().unwrap()
}

/// What arrived, collected by a system (a receiver is only readable inside the frame).
#[derive(Resource, Default)]
struct Inbox {
    events: Vec<Value>,
    zones: Vec<String>,
}

fn collect(
    mut ev: Query<&mut MessageReceiver<ServerEvent>>,
    mut zl: Query<&mut MessageReceiver<ZoneLoaded>>,
    mut inbox: ResMut<Inbox>,
) {
    for mut rx in &mut ev {
        for m in rx.receive() {
            inbox.events.push(serde_json::from_str(&m.0).unwrap());
        }
    }
    for mut rx in &mut zl {
        for m in rx.receive() {
            inbox.zones.push(m.zone);
        }
    }
}

struct Probe {
    app: App,
    events: Vec<Value>,
    zones: Vec<String>,
}

impl Probe {
    fn new(base: &str, token: Vec<u8>) -> Probe {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(bevy::state::app::StatesPlugin)
            .add_plugins(ClientPlugins {
                tick_duration: Duration::from_secs_f64(1.0 / TICK_HZ),
            })
            .add_plugins(ProtocolPlugin)
            .init_resource::<Inbox>()
            .add_systems(Update, collect);
        app.finish();
        app.cleanup();
        let token = ConnectToken::try_from_bytes(&token).expect("token bytes");
        let ws = format!("{}/ws", base.replacen("http", "ws", 1));
        let e = app
            .world_mut()
            .spawn((
                Client,
                ReplicationReceiver,
                NetcodeClient::new(Authentication::Token(token), Default::default()).unwrap(),
                WebSocketClientIo::from_url(ClientConfig::default(), ws),
            ))
            .id();
        app.world_mut().trigger(Connect { entity: e });
        Probe {
            app,
            events: Vec::new(),
            zones: Vec::new(),
        }
    }

    fn pump(&mut self) {
        self.app.update();
        let mut inbox = self.app.world_mut().resource_mut::<Inbox>();
        self.events.append(&mut inbox.events);
        self.zones.append(&mut inbox.zones);
        std::thread::sleep(Duration::from_millis(5));
    }

    fn until(&mut self, what: &str, secs: u64, mut f: impl FnMut(&mut Probe) -> bool) {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            self.pump();
            if f(self) {
                return;
            }
        }
        let w = self.app.world_mut();
        let connected = w
            .query_filtered::<(), (With<Client>, With<Connected>)>()
            .iter(w)
            .count();
        let receivers = w.query::<&MessageReceiver<ServerEvent>>().iter(w).count();
        let entities = w.query::<&Pawn>().iter(w).count();
        panic!(
            "timed out waiting for {what}; connected {connected}, receivers {receivers}, pawns {entities}; events: {:?}",
            self.types()
        );
    }

    fn types(&self) -> Vec<String> {
        self.events
            .iter()
            .map(|e| e["type"].as_str().unwrap_or("").to_owned())
            .collect()
    }

    fn send(&mut self, v: Value) {
        let w = self.app.world_mut();
        let mut q = w.query_filtered::<&mut MessageSender<ClientCommand>, With<Connected>>();
        q.single_mut(w)
            .expect("connected")
            .send::<Reliable>(ClientCommand(v.to_string()));
    }

    fn pawn(&mut self, id: i32) -> Option<Vec2> {
        let w = self.app.world_mut();
        let mut q = w.query::<(&Pawn, &PawnPos)>();
        q.iter(w).find(|(p, _)| p.id == id).map(|(_, pos)| pos.0)
    }

    fn pawns(&mut self) -> Vec<Pawn> {
        let w = self.app.world_mut();
        let mut q = w.query::<&Pawn>();
        q.iter(w).cloned().collect()
    }
}

#[test]
#[ignore = "needs a running server: PA_E2E_URL, PA_E2E_USER, PA_E2E_PASSWORD"]
fn join_walk_chat_travel_and_an_agent() {
    let (Some(base), Some(user), Some(pw)) = (env("PA_E2E_URL"), env("PA_E2E_USER"), env("PA_E2E_PASSWORD")) else {
        return;
    };
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let other_zone = env("PA_E2E_ZONE2").unwrap_or_else(|| "fliptest".into());
    let bearer = sign_in(&base, &user, &pw);
    let started = Instant::now();
    let mut c = Probe::new(&base, connect_token(&base, &bearer, "?zone=uponu&arrive=1"));

    // Join: the sequence ends with settingsLoaded; our pawn arrives replicated.
    c.until("the join sequence", 20, |c| {
        c.types().iter().any(|t| t == "settingsLoaded")
    });
    eprintln!("joined in {:?}: {:?}", started.elapsed(), c.types());
    assert_eq!(c.zones, ["uponu"]);
    let ident = c.events.iter().find(|e| e["type"] == "viewerIdentity").unwrap().clone();
    let me: i32 = ident["playerId"].as_i64().unwrap() as i32;
    c.until("our pawn", 10, |c| c.pawn(me).is_some());
    let start = c.pawn(me).unwrap();

    // Walk: ask for a tile two to the right; the replicated position moves.
    let (col, row) = ((start.x / 16.0) as i32, (start.y / 16.0) as i32);
    for (dc, dr) in [(3, 0), (-3, 0), (0, 3), (0, -3)] {
        c.send(json!({ "type": "playerMove", "col": col + dc, "row": row + dr }));
    }
    c.until("walking", 10, |c| c.pawn(me).is_some_and(|p| p.distance(start) > 8.0));
    eprintln!("walked from {start} to {:?}", c.pawn(me));

    // Chat comes back to us.
    c.send(json!({ "type": "chat", "text": "hello from the e2e test" }));
    c.until("our chat line", 10, |c| {
        c.events
            .iter()
            .any(|e| e["type"] == "chat" && e["text"] == "hello from the e2e test")
    });

    // An agent from the feed: a websocket with our agent token, one session.
    let token = ident["agentToken"].as_str().unwrap().to_owned();
    let feed_url = format!("{}/feed", base.replacen("http", "ws", 1));
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let feed = std::thread::spawn(move || {
        use ::tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
        use base64::Engine;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            use futures_util::SinkExt;
            let mut req = feed_url.into_client_request().unwrap();
            let proto = format!("t.{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token));
            req.headers_mut().insert("sec-websocket-protocol", proto.parse().unwrap());
            let (mut ws, _) = ::tokio_tungstenite::connect_async(req).await.expect("feed");
            let line = json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"tu1","name":"Read","input":{"file_path":"/tmp/x.rs"}}]}}).to_string();
            ws.send(Message::Text(json!({ "s": "e2e-1", "ls": [line] }).to_string().into())).await.unwrap();
            // Hold the session open until the test has seen the agent.
            let _ = tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(30))).await;
            let _ = ws.close(None).await;
        });
    });
    c.until("an agent pawn", 15, |c| c.pawns().iter().any(|p| p.controller == 2));
    let _ = tx.send(());
    feed.join().unwrap();
    eprintln!("agent arrived");

    // Travel: the same connection moves; the new zone's map arrives and our new pawn appears.
    c.send(json!({ "type": "portalGo", "zone": other_zone }));
    c.until("the other zone", 15, |c| c.zones.last() == Some(&other_zone));
    c.until("the second identity", 10, |c| {
        c.events.iter().filter(|e| e["type"] == "viewerIdentity").count() == 2
    });
    let ident2 = c
        .events
        .iter()
        .rev()
        .find(|e| e["type"] == "viewerIdentity")
        .unwrap()
        .clone();
    let me2 = ident2["playerId"].as_i64().unwrap() as i32;
    c.until("our pawn in the other zone", 10, |c| c.pawn(me2).is_some());
    assert!(c.types().iter().any(|t| t == "zoneTransition"));
    eprintln!("travelled to {other_zone}: {:?}", c.zones);
}
