#![allow(clippy::print_stderr)]
//! The boot flows against an isolated server (MOCK=8) on port 2729: unreachable server, wrong
//! password, the 429 throttle, registration, sign-in ending with a token in a test secret store
//! and a joined room, a stale token as a rejected join (reauth), and sign-out.
//!
//! A small executor stands in for pa-app: it performs each [`Intent`] with pa-net and feeds the
//! answer back, which is exactly the loop pa-app runs. Skipped (loudly) when `node` or the
//! server's sources are not there.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pa_net::auth;
use pa_net::{
    EventRx, Http, JoinOptions, Origin, RoomSession, SessionConfig, SessionEvent, SessionHandle,
    SharedToken, tls,
};
use pa_platform::SecretStore;
use pa_ui_boot::{
    Action, BootController, Event, Intent, PairEnd, Screen, SignInMode, UpdateEvent, strings,
};
use pa_wire::ServerMsg;

const PORT: u16 = 2729;
const ADMIN_TOKEN: &str = "nativetest12";
const PASSWORD: &str = "nativepass-12345";

#[derive(Default)]
struct MemSecrets(Mutex<HashMap<String, String>>);

impl SecretStore for MemSecrets {
    fn available(&self) -> bool {
        true
    }
    fn get(&self, key: &str) -> pa_platform::Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> pa_platform::Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> pa_platform::Result<()> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

struct Exec {
    c: BootController,
    secrets: Arc<MemSecrets>,
    bearer: SharedToken,
    saved_server: Option<String>,
    session: Option<(SessionHandle, EventRx<SessionEvent>)>,
    zone: String,
    log: Vec<Intent>,
}

fn http(origin: &str, bearer: &SharedToken) -> Http {
    Http::new(
        Origin::parse(origin).unwrap(),
        tls::tofu_client_config(&tls::TrustStore::default()),
        Arc::new(bearer.clone()),
    )
}

impl Exec {
    fn new() -> Exec {
        Exec {
            c: BootController::new(),
            secrets: Arc::new(MemSecrets::default()),
            bearer: SharedToken::new(),
            saved_server: None,
            session: None,
            zone: "uponu".into(),
            log: Vec::new(),
        }
    }

    fn http(&self) -> Http {
        http(self.c.origin.as_deref().expect("an origin"), &self.bearer)
    }

    async fn start(&mut self) {
        let bearer = pa_ui_boot::load_token(self.secrets.as_ref());
        self.bearer.set(bearer);
        let ev = pa_ui_boot::start_event(self.saved_server.clone(), self.secrets.as_ref());
        self.feed(ev).await;
    }

    async fn action(&mut self, a: Action) {
        self.feed(Event::Action(a)).await;
    }

    async fn feed(&mut self, ev: Event) {
        let mut queue = std::collections::VecDeque::from([ev]);
        while let Some(ev) = queue.pop_front() {
            for intent in self.c.step(ev) {
                self.log.push(intent.clone());
                for e in self.perform(intent).await {
                    queue.push_back(e);
                }
            }
        }
    }

    async fn perform(&mut self, intent: Intent) -> Vec<Event> {
        match intent {
            Intent::SetOrigin(_) => Vec::new(),
            Intent::Probe(origin) => {
                let h = http(&origin, &self.bearer);
                vec![Event::Probe(
                    auth::health(&h).await.map_err(|e| e.to_string()),
                )]
            }
            Intent::PersistServer(origin) => {
                self.saved_server = Some(origin);
                vec![Event::ServerPersisted(Ok(()))]
            }
            Intent::ProbeProvider => {
                vec![Event::ProviderConfig(auth::oidc_probe(&self.http()).await)]
            }
            Intent::SignIn { login, password } => {
                let r = auth::sign_in(&self.http(), &login, &password).await;
                vec![Event::SignIn(r.map_err(|e| e.to_string()))]
            }
            Intent::Register {
                login,
                password,
                admin_token,
            } => {
                let r = auth::register(&self.http(), &login, &password, &admin_token).await;
                vec![Event::SignIn(r.map_err(|e| e.to_string()))]
            }
            Intent::Totp { ticket, code } => {
                let r = auth::totp(&self.http(), &ticket, &code).await;
                vec![Event::Totp(r.map_err(|e| e.to_string()))]
            }
            Intent::StoreToken(t) => {
                let r = pa_ui_boot::store_token(self.secrets.as_ref(), &t);
                if r.is_ok() {
                    self.bearer.set(Some(t));
                }
                vec![Event::TokenStored(r)]
            }
            Intent::ClearToken => {
                pa_ui_boot::clear_token(self.secrets.as_ref());
                self.bearer.set(None);
                Vec::new()
            }
            Intent::SignOut => {
                if let Some((s, _)) = self.session.take() {
                    s.close();
                    s.closed().await;
                }
                let _ = auth::sign_out(&self.http()).await;
                pa_ui_boot::clear_token(self.secrets.as_ref());
                self.bearer.set(None);
                Vec::new()
            }
            Intent::Join => {
                let (h, mut rx) = RoomSession::connect_with(
                    &self.http(),
                    JoinOptions {
                        zone: self.zone.clone(),
                        arrive: false,
                        password: None,
                    },
                    SessionConfig::default(),
                );
                let mut out = Vec::new();
                loop {
                    let e = tokio::time::timeout(Duration::from_secs(30), rx.recv())
                        .await
                        .expect("a session event")
                        .expect("the stream ended");
                    match e {
                        SessionEvent::Joined => out.push(Event::Joined),
                        SessionEvent::Message(ServerMsg::ViewerIdentity(v)) => {
                            out.push(Event::Viewer {
                                protocol: v.protocol_known.then_some(v.protocol),
                                version: Some(v.version),
                            });
                            out.push(Event::Loaded);
                            break;
                        }
                        SessionEvent::JoinFailed(f) => {
                            out.push(Event::JoinFailed {
                                failure: f,
                                zone: self.zone.clone(),
                            });
                            break;
                        }
                        _ => {}
                    }
                }
                self.session = Some((h, rx));
                out
            }
            Intent::Reload => {
                // Tear the world down and re-run the boot flow, as pa-app does.
                if let Some((s, _)) = self.session.take() {
                    s.close();
                    s.closed().await;
                }
                self.bearer
                    .set(pa_ui_boot::load_token(self.secrets.as_ref()));
                vec![pa_ui_boot::start_event(
                    self.saved_server.clone(),
                    self.secrets.as_ref(),
                )]
            }
            other => panic!("unexpected intent {other:?}"),
        }
    }
}

struct Server {
    child: Option<std::process::Child>,
}

impl Server {
    async fn start() -> Option<Server> {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .ok()?;
        if !repo.join("server/src/index.ts").exists() {
            return None;
        }
        let data = repo.join(format!("native/target/test-data/{PORT}"));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).ok()?;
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
            .ok()?;
        let s = Server { child: Some(child) };
        let h = http(&format!("http://127.0.0.1:{PORT}"), &SharedToken::new());
        for _ in 0..600 {
            if auth::is_server_up(&h).await {
                return Some(s);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the isolated server did not come up on {PORT}");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn type_in(c: &mut BootController, login: &str, password: &str) {
    c.drafts.login = login.into();
    c.drafts.password = password.into();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_boot_flows() {
    let Some(_server) = Server::start().await else {
        eprintln!("SKIPPED: node or the server sources are missing");
        return;
    };
    let origin = format!("http://127.0.0.1:{PORT}");
    let mut x = Exec::new();

    // ---- the connection screen: nothing listens on 2730 --------------------------------------------
    x.start().await;
    assert_eq!(x.c.screen, Screen::Connection);
    x.c.drafts.server = "http://127.0.0.1:2730".into();
    x.action(Action::Connect).await;
    assert_eq!(x.c.connection.error, "Server unreachable — check the URL");
    assert_eq!(x.c.origin, None);
    assert_eq!(x.saved_server, None, "nothing persisted for a dead server");
    x.c.drafts.server = "ftp://nope".into();
    x.action(Action::Connect).await;
    assert_eq!(x.c.connection.error, "Enter a valid http(s) server URL");

    // ---- the live server: probe, persist, sign-in screen --------------------------------------------
    x.c.drafts.server = format!("  {origin}/some/path?x#y ");
    x.action(Action::Connect).await;
    assert_eq!(x.saved_server.as_deref(), Some(origin.as_str()));
    assert_eq!(x.c.screen, Screen::SignIn);
    assert_eq!(x.c.sign_in.provider, None, "this server has no provider");

    // ---- registration needs the right admin token -----------------------------------------------------
    x.action(Action::ToggleMode).await;
    type_in(&mut x.c, "NativeAdmin", PASSWORD);
    x.c.drafts.admin_token = "wrong-token".into();
    x.action(Action::Submit).await;
    assert_eq!(x.c.sign_in.error, "Invalid admin token.");
    x.c.drafts.admin_token = ADMIN_TOKEN.into();
    x.action(Action::Submit).await;
    // the account exists, the token is stored and the room joined
    assert_eq!(
        x.c.screen,
        Screen::World,
        "registered, stored, joined and loaded"
    );
    assert!(x.c.status.starts_with("connected · "), "{}", x.c.status);
    assert!(!x.c.chip.visible(), "same protocol: no chip");
    let stored = pa_ui_boot::load_token(x.secrets.as_ref()).expect("a token in the secret store");
    assert_eq!(stored.len(), 43);
    assert_eq!(x.bearer.token_for_test(), Some(stored.clone()));
    assert!(x.session.is_some());

    // ---- sign-out: leaves, clears the token, shows sign-in --------------------------------------------
    x.feed(Event::SignOut).await;
    assert_eq!(x.c.screen, Screen::SignIn);
    assert_eq!(pa_ui_boot::load_token(x.secrets.as_ref()), None);
    assert!(x.session.is_none());
    // the revoked bearer is dead on the server: a join with it is an auth failure (reauth)
    x.bearer.set(Some(stored.clone()));
    x.secrets
        .set(pa_platform::secrets::TOKEN_KEY, &stored)
        .unwrap();
    x.saved_server = Some(origin.clone());
    x.start().await;
    assert_eq!(x.c.status, "session expired — signing in…");
    assert_eq!(x.c.screen, Screen::SignIn);
    assert_eq!(
        pa_ui_boot::load_token(x.secrets.as_ref()),
        None,
        "reauth cleared the token"
    );
    assert!(x.log.contains(&Intent::ClearToken));

    // ---- wrong password, throttle, then success ---------------------------------------------------------
    assert_eq!(x.c.sign_in.mode, SignInMode::SignIn);
    type_in(&mut x.c, "  NATIVEADMIN ", "nope");
    x.action(Action::Submit).await;
    assert_eq!(x.c.sign_in.error, "Invalid login id or password.");
    assert!(!x.c.sign_in.busy);
    type_in(&mut x.c, "", "x");
    x.action(Action::Submit).await;
    assert_eq!(x.c.sign_in.error, strings_login());
    // throttle on a second account
    x.action(Action::ToggleMode).await;
    type_in(&mut x.c, "throttled", PASSWORD);
    x.c.drafts.admin_token = ADMIN_TOKEN.into();
    x.action(Action::Submit).await; // registers and joins
    assert_eq!(x.c.screen, Screen::World);
    x.feed(Event::SignOut).await;
    for _ in 0..12 {
        type_in(&mut x.c, "throttled", "wrong-password");
        x.action(Action::Submit).await;
    }
    assert_eq!(
        x.c.sign_in.error,
        "Too many attempts — wait a minute and try again."
    );
    // success for the first account: token stored, room joined, reauth flag reloads
    type_in(&mut x.c, "nativeadmin", PASSWORD);
    x.action(Action::Submit).await;
    assert!(
        x.log.iter().rev().any(|i| *i == Intent::Reload),
        "after reauth/sign-out the app reloads"
    );
    assert!(pa_ui_boot::load_token(x.secrets.as_ref()).is_some());

    // ---- the version chip below, equal and above 31 (WIRE-11) ---------------------------------------------
    for (proto, label) in [
        (30u32, Some("Server old")),
        (31, None),
        (32, Some("Update")),
    ] {
        let mut c = BootController::new();
        c.step(Event::Viewer {
            protocol: Some(proto),
            version: None,
        });
        assert_eq!(c.chip.visible().then(|| c.chip.label()).as_deref(), label);
    }
    let _ = (
        PairEnd::Cancelled,
        UpdateEvent::ApiAbsent,
        strings::CONNECT_TITLE,
    );
}

fn strings_login() -> &'static str {
    "Enter a login id."
}

trait BearerPeek {
    fn token_for_test(&self) -> Option<String>;
}

impl BearerPeek for SharedToken {
    fn token_for_test(&self) -> Option<String> {
        use pa_net::TokenSource;
        self.token()
    }
}
