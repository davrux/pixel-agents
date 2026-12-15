//! Arcade cabinets: the port of client/src/arcade/ArcadeUI.ts and OfficeScene's arcade wiring
//! (native/docs/spec/arcade.md, ARCADE-01..60).
//!
//! The state machine lives here and nowhere else: `actionReady {kind:'arcade'}` → the picker
//! (catalog, then the cabinet's allow-list) → a single-player boot or the multiplayer lobby →
//! the cabinet, with the save broker (`arcadeSaveGet`/`arcadeSaveData`, `arcadeSavePut` on Leave,
//! `arcadeSaveReset`) and the lobby protocol (`arcadeLobbyJoin/Leave/Mode/Start`, `arcadeLobby`,
//! `arcadeLaunch`). The emulator itself is a web page ([`assets/host.html`]) that is told what to
//! boot and reports back:
//!
//! * browser build — an `<iframe srcdoc>` inside the Phaser client's DOM overlay ([`web_host`]);
//! * desktop — served by the loopback [`bridge`] and shown in the `pixel-arcade-host` webview
//!   window, or in the system browser when that helper is not installed.
//!
//! Deliberate deviations from the oracle, all recorded in arcade.md as "native" rules: input is
//! restored on every path that ends a session (ARCADE-52), a Leave during the download cancels it
//! and the next pick is accepted (ARCADE-59a), the next save load of a game waits for the pending
//! upload of its previous session (ARCADE-59b), and a save over 4 MiB is logged, not sent
//! (ARCADE-54).

use std::collections::HashMap;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::{Outbox, ServerMsg, ZoneData};
use pa_client_core::server_io::ServerAccess;
use pa_client_core::{Panels, UiFocus, egui};
use serde_json::{Value, json};

#[cfg(not(target_arch = "wasm32"))]
use crate::bridge::{Bridge, Viewer};
use crate::http::{self, Pending};
use crate::model::{self, ArcadeGame, Emulator, LobbyMsg, NetLaunch, SaveLoads};
#[cfg(target_arch = "wasm32")]
use crate::web_host;

/// The panel id this area draws (the picker, the lobby and the cabinet together).
pub const PANEL: &str = "arcade";
/// How long a closing session may take to hand over its save before it is torn down anyway.
const CLOSE_DEADLINE_SEC: f64 = 15.0;

pub struct ArcadePlugin;

impl Plugin for ArcadePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Arcade>()
            .add_systems(PreUpdate, hold_keyboard)
            .add_systems(Update, (receive, advance).chain())
            .add_systems(EguiPrimaryContextPass, draw);
    }
}

// ----------------------------------------------------------------------------------------------
// State

/// The picker: catalog first, then the allow-list (sequential, ARCADE-04), then shown.
enum Menu {
    Catalog {
        cabinet: Option<String>,
        zone: Option<String>,
        req: Option<Pending>,
    },
    Allowed {
        cabinet: String,
        req: Pending,
    },
    Shown {
        cabinet: Option<String>,
        games: Vec<ArcadeGame>,
        none_installed: bool,
    },
}

enum LobbyView {
    Connecting,
    State(LobbyMsg),
    Busy { running: bool },
}

struct Lobby {
    game: ArcadeGame,
    cabinet: String,
    view: LobbyView,
}

/// Where a booting cabinet is.
enum Boot {
    /// The two-byte content probe (ARCADE-18..20).
    Probe(Pending),
    /// Waiting for the previous session of this game to hand over its save (ARCADE-59b).
    AwaitUpload,
    /// `arcadeSaveGet` sent; the ticket is the save broker's.
    Save(u64),
    /// The page has its config (or, in the browser, will get it on `ready`).
    Started,
    /// A failure message is showing; only Leave remains.
    Failed,
}

struct Cabinet {
    id: u32,
    game: ArcadeGame,
    launch: Option<NetLaunch>,
    boot: Boot,
    status: (String, bool),
    message: Option<String>,
    /// The page's boot config, once built (the browser frame asks for it with `ready`).
    config: Option<Value>,
    #[cfg(not(target_arch = "wasm32"))]
    token: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    viewer: Option<Viewer>,
}

/// A session after Leave: hidden, persisting, then torn down.
struct Closing {
    id: u32,
    game: ArcadeGame,
    deadline: f64,
    saved: bool,
    #[cfg(not(target_arch = "wasm32"))]
    token: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    viewer: Option<Viewer>,
}

#[derive(Resource, Default)]
pub struct Arcade {
    /// ARCADE-03/47: fetched once; a failure is cached as the empty list.
    catalog: Option<Vec<ArcadeGame>>,
    menu: Option<Menu>,
    lobby: Option<Lobby>,
    cabinet: Option<Cabinet>,
    closing: Vec<Closing>,
    saves: SaveLoads,
    /// Delete-save buttons: armed until (ARCADE-10), and the ones already done.
    reset_armed: HashMap<String, f64>,
    reset_done: Vec<String>,
    next_id: u32,
    /// Whether the `arcade` panel flag was set by us last frame (to notice someone else's change).
    panel_shown: bool,
    #[cfg(not(target_arch = "wasm32"))]
    bridge: Option<Bridge>,
    /// The system browser to open on the next egui pass (desktop fallback).
    #[cfg(not(target_arch = "wasm32"))]
    open_url: Option<String>,
}

impl Arcade {
    /// Is any part of the arcade on screen (the world keyboard stays out while it is)?
    pub fn active(&self) -> bool {
        self.menu.is_some() || self.lobby.is_some() || self.cabinet.is_some()
    }

    /// `openMenu`: refused while a cabinet or a lobby is open (ARCADE-12).
    fn open_menu(&mut self, cabinet: Option<String>, zone: Option<String>) {
        if self.active() {
            return;
        }
        self.reset_armed.clear();
        self.reset_done.clear();
        self.menu = Some(Menu::Catalog {
            cabinet,
            zone,
            req: None,
        });
    }

    fn open_lobby(&mut self, game: ArcadeGame, cabinet: String, out: &mut Outbox) {
        out.send("arcadeLobbyJoin", json!({ "game": game.id, "cabinet": cabinet }));
        self.lobby = Some(Lobby {
            game,
            cabinet,
            view: LobbyView::Connecting,
        });
    }

    /// Every dismissal of the lobby dialog (ARCADE-37/51): Leave for the match we were in.
    fn dismiss_lobby(&mut self, out: &mut Outbox) {
        if let Some(l) = self.lobby.take() {
            // A busy notice was never a membership: the server would ignore the Leave (ARCADE-51).
            if !matches!(l.view, LobbyView::Busy { .. }) {
                out.send("arcadeLobbyLeave", json!({ "cabinet": l.cabinet }));
            }
        }
    }

    /// `open(game, opts)`: show the cabinet at once, then probe the content (4.2 steps 1-4).
    fn open_cabinet(&mut self, game: ArcadeGame, launch: Option<NetLaunch>, access: Option<&ServerAccess>) {
        if self.cabinet.is_some() {
            return;
        }
        self.next_id += 1;
        let id = self.next_id;
        #[cfg(target_arch = "wasm32")]
        web_host::open(id, &game.title, &game.blurb);
        let boot = match access {
            Some(a) => Boot::Probe(http::get(a, &model::content_path(&game), Some("bytes=0-1"), 2)),
            None => Boot::Failed,
        };
        let mut cab = Cabinet {
            id,
            game,
            launch,
            boot,
            status: (String::new(), false),
            message: None,
            config: None,
            #[cfg(not(target_arch = "wasm32"))]
            token: None,
            #[cfg(not(target_arch = "wasm32"))]
            viewer: None,
        };
        cab.set_status("\u{2026} loading", false);
        cab.set_message(Some("Loading emulator\u{2026}".into()));
        if matches!(cab.boot, Boot::Failed) {
            cab.fail(
                "not installed",
                format!("\u{201c}{}\u{201d} isn't installed on the server.", cab.game.title),
            );
        }
        self.cabinet = Some(cab);
    }

    /// `close()` (4.3): Leave the match, hide at once, then persist and stop in the background.
    fn close_cabinet(&mut self, now: f64, out: &mut Outbox) {
        let Some(cab) = self.cabinet.take() else { return };
        if let Some(l) = &cab.launch {
            out.send("arcadeLobbyLeave", json!({ "cabinet": l.cabinet }));
        }
        #[cfg(target_arch = "wasm32")]
        web_host::hide(cab.id);
        if let Boot::Save(t) = cab.boot {
            self.saves.cancel(t);
        }
        let started = matches!(cab.boot, Boot::Started);
        let closing = Closing {
            id: cab.id,
            game: cab.game,
            deadline: now + CLOSE_DEADLINE_SEC,
            saved: false,
            #[cfg(not(target_arch = "wasm32"))]
            token: cab.token,
            #[cfg(not(target_arch = "wasm32"))]
            viewer: cab.viewer,
        };
        if started {
            self.command(closing.id, &closing_token(&closing), json!({ "t": "close" }));
            self.closing.push(closing);
        } else {
            self.teardown(closing);
        }
    }

    /// Send a command to a session's page.
    #[allow(unused_variables)]
    fn command(&self, id: u32, token: &Option<String>, cmd: Value) {
        #[cfg(target_arch = "wasm32")]
        web_host::post(id, &cmd);
        #[cfg(not(target_arch = "wasm32"))]
        if let (Some(b), Some(t)) = (&self.bridge, token) {
            b.command(t, cmd);
        }
    }

    #[allow(unused_mut)]
    fn teardown(&mut self, mut c: Closing) {
        #[cfg(target_arch = "wasm32")]
        web_host::destroy(c.id);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let (Some(b), Some(t)) = (&self.bridge, c.token.take()) {
                b.end(&t);
            }
            if let Some(v) = c.viewer.take() {
                v.shut();
            }
        }
    }

    /// A save load for `game` may go out only once no closing session of it still owes its upload.
    fn upload_pending(&self, game: &str) -> bool {
        self.closing
            .iter()
            .any(|c| c.game.id == game && !c.saved && c.game.emulator == Emulator::JsDos)
    }
}

fn closing_token(_c: &Closing) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    return _c.token.clone();
    #[cfg(target_arch = "wasm32")]
    None
}

impl Cabinet {
    fn set_status(&mut self, text: &str, err: bool) {
        self.status = (text.to_owned(), err);
        #[cfg(target_arch = "wasm32")]
        web_host::set_status(text, err);
    }
    fn set_message(&mut self, text: Option<String>) {
        #[cfg(target_arch = "wasm32")]
        web_host::set_message(text.as_deref());
        self.message = text;
    }
    fn fail(&mut self, status: &str, message: String) {
        self.boot = Boot::Failed;
        self.set_status(status, true);
        self.set_message(Some(message));
    }
}

// ----------------------------------------------------------------------------------------------
// Systems

/// ARCADE-02/53: while the arcade is up the world gets no keys (the pointer stays the world's).
fn hold_keyboard(arcade: Res<Arcade>, mut focus: ResMut<UiFocus>) {
    if arcade.active() {
        focus.keyboard = true;
    }
}

fn receive(
    mut rx: MessageReader<ServerMsg>,
    mut arcade: ResMut<Arcade>,
    zone: Option<Res<ZoneData>>,
    access: Option<Res<ServerAccess>>,
) {
    for m in rx.read() {
        match m.ty.as_str() {
            "actionReady" if m.str("kind") == "arcade" => {
                // ARCADE-01: the cabinet key is the furniture's anchor tile.
                let (Some(col), Some(row)) = (m.i64("col"), m.i64("row")) else {
                    continue;
                };
                let z = zone.as_ref().and_then(|z| z.zone.clone());
                arcade.open_menu(Some(format!("{col},{row}")), z);
            }
            "arcadeSaveData" => {
                let game = m.str("game").to_owned();
                if let Some(ticket) = arcade.saves.answer(&game) {
                    let save = model::decode_save(m.body.get("data").unwrap_or(&Value::Null));
                    boot_with_save(&mut arcade, ticket, save, access.as_deref());
                }
            }
            "arcadeLobby" => {
                let Some(cab) = arcade.lobby.as_ref().map(|l| l.cabinet.clone()) else {
                    continue;
                };
                // ARCADE-57: another cabinet's, or a started match's state, is not ours to show.
                match model::parse_lobby(&m.body, &cab) {
                    Some(LobbyMsg::Closed) => arcade.lobby = None,
                    Some(LobbyMsg::Busy { running }) => {
                        if let Some(l) = arcade.lobby.as_mut() {
                            l.view = LobbyView::Busy { running };
                        }
                    }
                    Some(s @ LobbyMsg::State { started: false, .. }) => {
                        if let Some(l) = arcade.lobby.as_mut() {
                            l.view = LobbyView::State(s);
                        }
                    }
                    _ => {}
                }
            }
            "arcadeLaunch" => {
                // Only for the open lobby; clearing it first means no Leave goes out (4.5).
                let matches = arcade.lobby.as_ref().is_some_and(|l| m.str("cabinet") == l.cabinet);
                if !matches || arcade.cabinet.is_some() {
                    continue;
                }
                let lobby = arcade.lobby.take().expect("checked");
                let launch = NetLaunch::from_msg(&m.body);
                arcade.open_cabinet(lobby.game, Some(launch), access.as_deref());
            }
            _ => {}
        }
    }
}

/// The save is in (or timed out): build the boot config and start the page (4.2 steps 7-10).
fn boot_with_save(arcade: &mut Arcade, ticket: u64, save: Option<Vec<u8>>, access: Option<&ServerAccess>) {
    let Some(cab) = arcade.cabinet.as_mut() else { return };
    if !matches!(cab.boot, Boot::Save(t) if t == ticket) {
        return;
    }
    let fs = model::init_fs(&cab.game, save, cab.launch.as_ref());
    start_page(arcade, fs, access);
}

/// Build the page's config and show it: the browser frame gets it on `ready`; the desktop
/// registers it with the bridge and opens the helper window (or the system browser).
#[allow(unused_variables)]
fn start_page(arcade: &mut Arcade, init_fs: Vec<Vec<u8>>, access: Option<&ServerAccess>) {
    #[cfg(not(target_arch = "wasm32"))]
    if arcade.bridge.is_none()
        && let Some(a) = access
    {
        match Bridge::start(a.clone()) {
            Ok(b) => arcade.bridge = Some(b),
            Err(e) => warn!("arcade: cannot start the bridge: {e}"),
        }
    }
    let Some(cab) = arcade.cabinet.as_mut() else { return };
    #[cfg(target_arch = "wasm32")]
    let (content, jsdos, ejs) = (
        model::content_path(&cab.game),
        "/jsdos/".to_owned(),
        "/emulatorjs/data/".to_owned(),
    );
    #[cfg(not(target_arch = "wasm32"))]
    let (content, jsdos, ejs) = (
        model::content_path(&cab.game).trim_start_matches("/arcade/").to_owned(),
        "jsdos/".to_owned(),
        "emulatorjs/data/".to_owned(),
    );
    let config = model::boot_config(&cab.game, &content, &jsdos, &ejs, &init_fs, cab.launch.as_ref());
    cab.boot = Boot::Started;
    // The srcdoc frame is up long before the probe and the save are back, so its `ready` usually
    // finds no config yet and is answered with nothing. Send the boot now as well; whichever of the
    // two arrives second is ignored by the page (`!s.cfg`).
    #[cfg(target_arch = "wasm32")]
    {
        let id = cab.id;
        cab.config = Some(config.clone());
        arcade.command(id, &None, json!({ "t": "boot", "config": config }));
        web_host::focus(id);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(bridge) = &arcade.bridge else {
            cab.fail(
                "failed to load",
                "Could not start the game.\nThe arcade bridge is not running.".into(),
            );
            return;
        };
        let (token, url) = bridge.open(&config);
        cab.config = Some(config);
        cab.token = Some(token);
        cab.viewer = Some(match Viewer::helper(&url, &format!("\u{1f579} {}", cab.game.title)) {
            Some(v) => v,
            None => {
                arcade.open_url = Some(url);
                Viewer::Browser
            }
        });
    }
}

/// Per frame: the picker's requests, the probe, save deadlines, page events, closing sessions,
/// and the `arcade` panel flag.
fn advance(
    mut arcade: ResMut<Arcade>,
    mut out: ResMut<Outbox>,
    mut panels: ResMut<Panels>,
    access: Option<Res<ServerAccess>>,
    time: Res<Time<Real>>,
) {
    let now = time.elapsed_secs_f64();
    let arcade = &mut *arcade;

    // Someone else opened or closed the panel: follow (an open with no cabinet is a plain picker).
    let flag = panels.is_open(PANEL);
    if flag != arcade.panel_shown {
        if flag && !arcade.active() {
            arcade.open_menu(None, None);
        } else if !flag && arcade.active() {
            arcade.menu = None;
            arcade.dismiss_lobby(&mut out);
            arcade.close_cabinet(now, &mut out);
        }
    }

    advance_menu(arcade, access.as_deref());
    advance_boot(arcade, &mut out, access.as_deref(), now);
    for t in arcade.saves.expired(now) {
        boot_with_save(arcade, t, None, access.as_deref());
    }
    page_events(arcade, now, &mut out);

    // Closing sessions that are done, or out of time.
    let mut i = 0;
    while i < arcade.closing.len() {
        if now >= arcade.closing[i].deadline {
            let c = arcade.closing.remove(i);
            warn!("arcade: {} did not finish closing in time", c.game.id);
            arcade.teardown(c);
        } else {
            i += 1;
        }
    }
    arcade.reset_armed.retain(|_, until| now < *until);

    let active = arcade.active();
    panels.set(PANEL, active);
    arcade.panel_shown = active;
}

fn advance_menu(arcade: &mut Arcade, access: Option<&ServerAccess>) {
    let Some(menu) = arcade.menu.take() else { return };
    arcade.menu = Some(match menu {
        Menu::Catalog {
            cabinet,
            zone,
            req: None,
        } => {
            if arcade.catalog.is_some() {
                after_catalog(arcade, cabinet, zone, access)
            } else if let Some(a) = access {
                Menu::Catalog {
                    cabinet,
                    zone,
                    req: Some(http::get(a, "/arcade/catalog", None, 1024 * 1024)),
                }
            } else {
                arcade.catalog = Some(Vec::new());
                after_catalog(arcade, cabinet, zone, access)
            }
        }
        Menu::Catalog {
            cabinet,
            zone,
            req: Some(mut r),
        } => match r.poll() {
            None => Menu::Catalog {
                cabinet,
                zone,
                req: Some(r),
            },
            Some(res) => {
                let games = match res {
                    Ok(rep) if rep.ok() => model::parse_catalog(rep.json().get("games").unwrap_or(&Value::Null)),
                    _ => Vec::new(),
                };
                arcade.catalog = Some(games);
                after_catalog(arcade, cabinet, zone, access)
            }
        },
        Menu::Allowed { cabinet, mut req } => match req.poll() {
            None => Menu::Allowed { cabinet, req },
            Some(res) => {
                // Curation, not access control: any failure shows every game (ARCADE-04).
                let allowed = res
                    .ok()
                    .filter(|r| r.ok())
                    .and_then(|r| model::parse_allowed(&r.json()));
                shown(arcade, Some(cabinet), allowed.as_deref())
            }
        },
        m @ Menu::Shown { .. } => m,
    });
}

fn after_catalog(
    arcade: &Arcade,
    cabinet: Option<String>,
    zone: Option<String>,
    access: Option<&ServerAccess>,
) -> Menu {
    match (cabinet, zone, access) {
        (Some(c), Some(z), Some(a)) => Menu::Allowed {
            req: http::get(a, &model::allowed_path(&z, &c), None, 256 * 1024),
            cabinet: c,
        },
        (c, _, _) => shown(arcade, c, None),
    }
}

fn shown(arcade: &Arcade, cabinet: Option<String>, allowed: Option<&[String]>) -> Menu {
    let all = arcade.catalog.clone().unwrap_or_default();
    Menu::Shown {
        cabinet,
        none_installed: all.is_empty(),
        games: model::filter_allowed(&all, allowed),
    }
}

fn advance_boot(arcade: &mut Arcade, out: &mut Outbox, access: Option<&ServerAccess>, now: f64) {
    enum Next {
        Wait,
        Fail(&'static str, String),
        StartPage,
        AwaitUpload,
    }
    let upload_pending = arcade
        .cabinet
        .as_ref()
        .is_some_and(|c| arcade.upload_pending(&c.game.id));
    let Some(cab) = arcade.cabinet.as_mut() else { return };
    let title = cab.game.title.clone();
    let next = match &mut cab.boot {
        Boot::Probe(p) => match p.poll() {
            None => Next::Wait,
            Some(Ok(r)) if r.ok() => {
                if cab.game.emulator == Emulator::JsDos && !model::is_zip(&r.body) {
                    Next::Fail(
                        "server outdated",
                        format!(
                            "\u{201c}{title}\u{201d} can't start: the server returned something that isn't a game bundle."
                        ),
                    )
                } else if cab.game.emulator == Emulator::EmulatorJs {
                    // EmulatorJS: no save, no filesystem, no IPX (ARCADE-26).
                    Next::StartPage
                } else {
                    Next::AwaitUpload
                }
            }
            Some(Ok(r)) if r.status == 401 => Next::Fail(
                "sign in required",
                format!("\u{201c}{title}\u{201d} needs you to be signed in on this server."),
            ),
            Some(_) => Next::Fail(
                "not installed",
                format!("\u{201c}{title}\u{201d} isn't installed on the server."),
            ),
        },
        Boot::AwaitUpload if !upload_pending => {
            let game = cab.game.id.clone();
            cab.boot = Boot::Save(arcade.saves.begin(&game, now));
            out.send("arcadeSaveGet", json!({ "game": game }));
            Next::Wait
        }
        _ => Next::Wait,
    };
    match next {
        Next::Wait => {}
        Next::Fail(status, msg) => cab.fail(status, msg),
        Next::AwaitUpload => cab.boot = Boot::AwaitUpload,
        Next::StartPage => start_page(arcade, Vec::new(), access),
    }
}

/// What the pages (and the desktop's helper windows) said since the last frame.
fn page_events(arcade: &mut Arcade, now: f64, out: &mut Outbox) {
    #[cfg(target_arch = "wasm32")]
    let mut events: Vec<(u32, Value)> = web_host::take_events();
    #[cfg(not(target_arch = "wasm32"))]
    let mut events: Vec<(u32, Value)> = Vec::new();
    #[cfg(target_arch = "wasm32")]
    {
        if web_host::take_leave()
            && let Some(c) = &arcade.cabinet
        {
            events.push((c.id, json!({ "t": "leave" })));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut sessions: Vec<(u32, Option<String>, Option<&mut Viewer>)> = Vec::new();
        if let Some(c) = arcade.cabinet.as_mut() {
            sessions.push((c.id, c.token.clone(), c.viewer.as_mut()));
        }
        for c in arcade.closing.iter_mut() {
            sessions.push((c.id, c.token.clone(), c.viewer.as_mut()));
        }
        for (id, token, viewer) in sessions {
            if let (Some(b), Some(t)) = (&arcade.bridge, &token) {
                events.extend(b.events(t).into_iter().map(|e| (id, e)));
            }
            if let Some(v) = viewer {
                let (said, exited) = v.poll();
                for line in said {
                    if line.trim() == "close-requested" {
                        events.push((id, json!({ "t": "leave" })));
                    }
                }
                if exited {
                    events.push((id, json!({ "t": "window-gone" })));
                }
            }
        }
    }

    for (id, ev) in events {
        let t = ev.get("t").and_then(Value::as_str).unwrap_or("");
        let is_open = arcade.cabinet.as_ref().is_some_and(|c| c.id == id);
        if is_open {
            match t {
                "ready" => {
                    if let Some(cfg) = arcade.cabinet.as_ref().and_then(|c| c.config.clone()) {
                        arcade.command(id, &None, json!({ "t": "boot", "config": cfg }));
                        #[cfg(target_arch = "wasm32")]
                        web_host::focus(id);
                    }
                }
                "starting" | "running" | "error" => {
                    let cab = arcade.cabinet.as_mut().expect("checked");
                    if t == "starting" {
                        cab.set_status("\u{2026} starting", false);
                    } else if t == "running" {
                        cab.set_status("\u{25cf} running", false);
                        cab.set_message(None);
                    } else {
                        let m = ev.get("message").and_then(Value::as_str).unwrap_or("");
                        cab.set_status("failed to load", true);
                        cab.set_message(Some(format!("Could not start the game.\n{m}")));
                    }
                }
                "leave" => arcade.close_cabinet(now, out),
                "window-gone" => {
                    // The helper window died under us: nothing is left to persist from.
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(c) = arcade.cabinet.as_mut() {
                        c.viewer = None;
                        c.boot = Boot::Failed;
                    }
                    arcade.close_cabinet(now, out);
                }
                _ => {}
            }
            continue;
        }
        let Some(idx) = arcade.closing.iter().position(|c| c.id == id) else {
            continue;
        };
        match t {
            "saved" => {
                let c = &mut arcade.closing[idx];
                c.saved = true;
                if c.game.emulator == Emulator::JsDos {
                    if let Some(too) = ev.get("tooLarge").and_then(Value::as_u64) {
                        warn!(
                            "arcade: the save of {} is {too} bytes, over the 4 MiB the server keeps; not sent",
                            c.game.id
                        );
                    }
                    let data = model::decode_save(ev.get("data").unwrap_or(&Value::Null));
                    if let Some(p) = data.and_then(|d| model::save_put(&c.game.id, &d)) {
                        out.send("arcadeSavePut", p);
                    }
                }
            }
            "stopped" | "window-gone" => {
                let c = arcade.closing.remove(idx);
                arcade.teardown(c);
            }
            _ => {}
        }
    }
}

// ----------------------------------------------------------------------------------------------
// Drawing

fn draw(
    mut contexts: EguiContexts,
    mut arcade: ResMut<Arcade>,
    mut out: ResMut<Outbox>,
    access: Option<Res<ServerAccess>>,
    time: Res<Time<Real>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let now = time.elapsed_secs_f64();
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(url) = arcade.open_url.take() {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
    draw_menu(&ctx, &mut arcade, &mut out, access.as_deref(), now);
    draw_lobby(&ctx, &mut arcade, &mut out);
    #[cfg(not(target_arch = "wasm32"))]
    draw_cabinet(&ctx, &mut arcade, &mut out, now);
    Ok(())
}

/// What a house modal dialog body asked for.
#[derive(Default)]
struct ModalResult {
    dismissed: bool,
}

/// `openPaDialog` with `buttons: []`: a backdrop, a `.pa-panel` with a ✕ (`Cancel (Esc)`), the
/// body, and an automatic Cancel bottom-right. Esc, the backdrop, ✕ and Cancel all dismiss.
fn modal(ctx: &egui::Context, id: &str, title: &str, body: impl FnOnce(&mut egui::Ui)) -> ModalResult {
    let mut res = ModalResult::default();
    let screen = ctx.content_rect();
    let backdrop = egui::Area::new(egui::Id::new((id, "backdrop")))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen, egui::CornerRadius::ZERO, egui::Color32::from_black_alpha(140));
            ui.allocate_rect(screen, egui::Sense::click())
        });
    egui::Window::new(title)
        .id(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(ctx, |ui| {
            ui.set_width(24.0 * tok::REM);
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(title).size(16.0).color(tok::TEXT_BRIGHT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if kit::close_button(ui).on_hover_text("Cancel (Esc)").clicked() {
                                res.dismissed = true;
                            }
                        });
                    });
                });
            egui::Frame::new().inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                // egui's scroll bar floats over the content; the right margin keeps it off the rows'
                // reset buttons.
                egui::ScrollArea::vertical().max_height(26.0 * tok::REM).show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            right: 12,
                            ..egui::Margin::ZERO
                        })
                        .show(ui, body);
                });
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::button(ui, "Cancel", Tone::Plain).clicked() {
                        res.dismissed = true;
                    }
                });
            });
        });
    if backdrop.inner.clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        res.dismissed = true;
    }
    res
}

enum Pick {
    Play(ArcadeGame),
    Lobby(ArcadeGame, String),
    Reset(String),
}

fn draw_menu(ctx: &egui::Context, arcade: &mut Arcade, out: &mut Outbox, access: Option<&ServerAccess>, now: f64) {
    let Some(Menu::Shown {
        cabinet,
        games,
        none_installed,
    }) = &arcade.menu
    else {
        return;
    };
    let (cabinet, games, none_installed) = (cabinet.clone(), games.clone(), *none_installed);
    let mut pick: Option<Pick> = None;
    let armed = arcade.reset_armed.clone();
    let done = arcade.reset_done.clone();
    let res = modal(ctx, "pa-arcade-menu", "\u{1f579} Arcade", |ui| {
        if games.is_empty() {
            let text = if none_installed {
                "No games are installed.\nAdd content to the server's ARCADE_CONTENT_DIR (see docs/design.md)."
            } else {
                "No games are enabled for this cabinet."
            };
            ui.label(egui::RichText::new(text).color(tok::MUTED));
            return;
        }
        for g in &games {
            ui.horizontal(|ui| {
                let extra = 2.4 * tok::REM * (1.0 + f32::from(g.multiplayer && cabinet.is_some()));
                let w = (ui.available_width() - extra).max(8.0 * tok::REM);
                let row = ui.allocate_ui(egui::vec2(w, 0.0), |ui| {
                    kit::list_row_button(ui, false, |ui| {
                        ui.label(egui::RichText::new(&g.title).strong().color(tok::TEXT_BRIGHT));
                        ui.add(egui::Label::new(egui::RichText::new(g.subtitle()).size(13.0).color(tok::MUTED)).wrap());
                    })
                });
                if row.inner.clicked() {
                    pick = Some(Pick::Play(g.clone()));
                }
                if g.multiplayer
                    && let Some(cab) = &cabinet
                    && kit::button(ui, "\u{1f465}", Tone::Plain)
                        .on_hover_text(format!("Multiplayer \u{2014} up to {} players", g.max_players))
                        .clicked()
                {
                    pick = Some(Pick::Lobby(g.clone(), cab.clone()));
                }
                let (label, color) = if done.contains(&g.id) {
                    ("\u{2713}", tok::LIVE)
                } else if armed.contains_key(&g.id) {
                    ("\u{26a0}", egui::Color32::from_rgb(0xf0, 0xa0, 0xa0))
                } else {
                    ("\u{21ba}", tok::TEXT_BRIGHT)
                };
                if kit::button(ui, egui::RichText::new(label).color(color), Tone::Plain)
                    .on_hover_text("Delete this game\u{2019}s saved data")
                    .clicked()
                {
                    pick = Some(Pick::Reset(g.id.clone()));
                }
            });
        }
    });
    match pick {
        Some(Pick::Play(g)) => {
            arcade.menu = None;
            arcade.open_cabinet(g, None, access);
        }
        Some(Pick::Lobby(g, cab)) => {
            arcade.menu = None;
            arcade.open_lobby(g, cab, out);
        }
        Some(Pick::Reset(id)) => {
            // Two clicks within 2.5 s (ARCADE-10).
            if arcade.reset_armed.remove(&id).is_some() {
                out.send("arcadeSaveReset", json!({ "game": id }));
                arcade.reset_done.push(id);
            } else if !arcade.reset_done.contains(&id) {
                arcade.reset_armed.insert(id, now + model::RESET_ARM_SEC);
            }
        }
        None if res.dismissed => arcade.menu = None,
        None => {}
    }
}

fn draw_lobby(ctx: &egui::Context, arcade: &mut Arcade, out: &mut Outbox) {
    let Some(lobby) = &arcade.lobby else { return };
    let title = format!("\u{1f465} {} \u{2014} Multiplayer", lobby.game.title);
    let cabinet = lobby.cabinet.clone();
    let mut send: Option<(&str, Value)> = None;
    let mut close = false;
    let res = modal(ctx, "pa-arcade-lobby", &title, |ui| match &lobby.view {
        LobbyView::Connecting => {
            ui.label(egui::RichText::new("Connecting to the lobby\u{2026}").color(tok::MUTED));
        }
        LobbyView::Busy { running } => {
            let text = if *running {
                "A match is already running at this cabinet.\nWait for it to finish, then try again."
            } else {
                "This cabinet is busy with another game."
            };
            ui.label(text);
            ui.add_space(6.0);
            if kit::button_wide(ui, "Close", Tone::Plain).clicked() {
                close = true;
            }
        }
        LobbyView::State(LobbyMsg::State {
            members,
            max,
            you_are_host,
            coop,
            ..
        }) => {
            ui.label(format!("Players ({}/{}):", members.len(), max));
            if members.is_empty() {
                ui.label("\u{2014}");
            }
            for n in members {
                ui.label(format!("\u{2022} {n}"));
            }
            ui.add_space(6.0);
            if *you_are_host {
                ui.horizontal(|ui| {
                    if kit::button(ui, "Deathmatch", if *coop { Tone::Plain } else { Tone::Primary }).clicked() && *coop
                    {
                        send = Some(("arcadeLobbyMode", json!({ "cabinet": cabinet, "mode": "dm" })));
                    }
                    if kit::button(ui, "Co-op", if *coop { Tone::Primary } else { Tone::Plain }).clicked() && !*coop {
                        send = Some(("arcadeLobbyMode", json!({ "cabinet": cabinet, "mode": "coop" })));
                    }
                });
                ui.add_space(4.0);
                let n = members.len();
                let label = if n >= 2 {
                    format!("Start ({n}P)")
                } else {
                    "Waiting for players\u{2026}".into()
                };
                if ui
                    .add_enabled_ui(n >= 2, |ui| kit::button_wide(ui, label, Tone::Primary))
                    .inner
                    .clicked()
                {
                    send = Some(("arcadeLobbyStart", json!({ "cabinet": cabinet })));
                }
            } else {
                let mode = if *coop { "Co-op" } else { "Deathmatch" };
                ui.label(
                    egui::RichText::new(format!("Mode: {mode} \u{2014} waiting for the host to start\u{2026}"))
                        .color(tok::MUTED),
                );
            }
        }
        LobbyView::State(_) => {}
    });
    if let Some((ty, payload)) = send {
        out.send(ty, payload);
    }
    if close || res.dismissed {
        arcade.dismiss_lobby(out);
    }
}

/// The desktop's cabinet chrome: header, status, a stage saying where the game is, and the bar.
/// It floats (no backdrop): the world stays visible and clickable around it (ARCADE-53).
#[cfg(not(target_arch = "wasm32"))]
fn draw_cabinet(ctx: &egui::Context, arcade: &mut Arcade, out: &mut Outbox, now: f64) {
    let Some(cab) = arcade.cabinet.as_mut() else { return };
    let mut leave = false;
    let helper = matches!(cab.viewer, Some(Viewer::Helper { .. }));
    let started = matches!(cab.boot, Boot::Started);
    let mut open = true;
    let title = format!("\u{1f579} {}", cab.game.title);
    let pos = ctx.content_rect().center() - egui::vec2(16.0 * tok::REM, 8.0 * tok::REM);
    kit::panel(
        ctx,
        "pa-arcade-cabinet",
        &title,
        &mut open,
        pos,
        32.0 * tok::REM,
        |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("\u{b7} {}", cab.game.blurb)).color(tok::DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (s, err) = &cab.status;
                    ui.label(egui::RichText::new(s).color(if *err {
                        egui::Color32::from_rgb(0xf2, 0xa1, 0xa1)
                    } else {
                        tok::LIVE
                    }));
                });
            });
            ui.add_space(6.0);
            let where_ = if !started {
                None
            } else if helper {
                Some("The game runs in the arcade window.")
            } else {
                Some("The game runs in your web browser. Press Leave there or here to save and stop it.")
            };
            egui::Frame::new()
                .fill(egui::Color32::BLACK)
                .stroke(egui::Stroke::new(tok::BORDER_W, tok::BORDER))
                .inner_margin(egui::Margin::same(16))
                .show(ui, |ui| {
                    ui.set_min_height(6.0 * tok::REM);
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        if let Some(m) = &cab.message {
                            ui.label(egui::RichText::new(m).color(tok::MUTED));
                        }
                        if let Some(w) = where_ {
                            ui.label(egui::RichText::new(w).color(tok::MUTED));
                        }
                    });
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Mouse look \u{b7} Esc releases the mouse")
                        .size(13.0)
                        .color(tok::DIM),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::button(ui, "Leave", Tone::Danger).clicked() {
                        leave = true;
                    }
                    if helper && started {
                        if kit::button(ui, "\u{26f6} Fullscreen", Tone::Plain).clicked()
                            && let Some(v) = cab.viewer.as_mut()
                        {
                            v.send("fullscreen");
                        }
                        if kit::button(ui, "Show window", Tone::Plain).clicked()
                            && let Some(v) = cab.viewer.as_mut()
                        {
                            v.send("focus");
                        }
                    }
                });
            });
        },
    );
    if leave || !open {
        arcade.close_cabinet(now, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(id: &str, emulator: &str, mp: bool) -> ArcadeGame {
        model::parse_catalog(
            &json!([{ "id": id, "file": format!("{id}.f"), "emulator": emulator, "multiplayer": mp, "maxPlayers": 4 }]),
        )
        .remove(0)
    }

    #[test]
    fn menu_refuses_while_something_is_open() {
        let mut a = Arcade::default();
        a.open_menu(Some("1,1".into()), Some("main".into()));
        assert!(a.menu.is_some());
        a.menu = None;
        a.lobby = Some(Lobby {
            game: game("d", "jsdos", true),
            cabinet: "1,1".into(),
            view: LobbyView::Connecting,
        });
        a.open_menu(None, None);
        assert!(a.menu.is_none());
    }

    #[test]
    fn dismissing_a_lobby_leaves_unless_it_was_busy() {
        let mut a = Arcade::default();
        let mut out = Outbox::default();
        a.open_lobby(game("d", "jsdos", true), "3,4".into(), &mut out);
        a.dismiss_lobby(&mut out);
        let (sent, _) = out.take();
        assert_eq!(sent.len(), 2);
        assert!(sent[0].contains("arcadeLobbyJoin") && sent[0].contains("3,4"));
        assert!(sent[1].contains("arcadeLobbyLeave"));
        a.lobby = Some(Lobby {
            game: game("d", "jsdos", true),
            cabinet: "3,4".into(),
            view: LobbyView::Busy { running: true },
        });
        a.dismiss_lobby(&mut out);
        assert!(out.take().0.is_empty());
        assert!(a.lobby.is_none());
    }

    #[test]
    fn closing_an_unbooted_cabinet_tears_down_and_leaves_the_match() {
        let mut a = Arcade::default();
        let mut out = Outbox::default();
        a.open_cabinet(
            game("d", "jsdos", true),
            Some(NetLaunch::from_msg(
                &json!({ "cabinet": "1,1", "alias": "ar-1", "host": true, "nodes": 2, "mode": "dm" }),
            )),
            None,
        );
        let cab = a.cabinet.as_ref().unwrap();
        assert_eq!(cab.status, ("not installed".to_owned(), true));
        a.close_cabinet(0.0, &mut out);
        assert!(a.cabinet.is_none());
        assert!(a.closing.is_empty(), "nothing was running, nothing to persist");
        assert!(out.take().0[0].contains("arcadeLobbyLeave"));
    }

    #[test]
    fn a_save_load_waits_for_the_previous_upload_of_the_same_game() {
        let mut a = Arcade::default();
        a.closing.push(Closing {
            id: 1,
            game: game("d", "jsdos", false),
            deadline: 10.0,
            saved: false,
            #[cfg(not(target_arch = "wasm32"))]
            token: None,
            #[cfg(not(target_arch = "wasm32"))]
            viewer: None,
        });
        assert!(a.upload_pending("d"));
        assert!(!a.upload_pending("k"));
        a.closing[0].saved = true;
        assert!(!a.upload_pending("d"));
    }
}
