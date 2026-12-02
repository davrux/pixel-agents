//! The arcade controller: world trigger, picker, lobby, cabinet lifecycle and the save protocol,
//! as seen from the main process. It is a state machine that answers every event with
//! [`Intent`]s; only pa-app executes them (network, keyboard, browser).
//!
//! The emulator is not here: a cabinet is a `pixel-webhost` process (DEV-12). What the host owns
//! is everything that needs the account: the bearer, the room socket, the save rows and the
//! lobby. The helper asks for bytes through `ContentRequest` and this controller answers.

use crate::content::{
    CONTENT_CHUNK_BYTES, ContentResult, HelperPath, MAX_CONTENT_BYTES, names_game_file,
    parse_helper_path, saves,
};
use crate::ipc::{HelperMsg, HostMsg};
use crate::save::{SAVE_MAX_BYTES, SaveBroker, put_message, reset_message};
use crate::view::{
    self, DialogView, Empty, LobbyView, PICKER_TITLE, PickerView, Row, UiEvent, View, lobby_title,
};
use crate::webhost::{
    HelperLink, Launcher, ProcessLauncher, Waker, WebhostKind, WebhostUnavailable,
};
use base64::Engine as _;
use pa_kit::{KitIntent, ModalId, ModalStack, PaDialog, open_pa_dialog};
use pa_shared::arcade::ArcadeGame;
use pa_wire::{ClientMsg, ServerMsg};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

/// A closing helper that has not said `Closed` this long after `Close` is killed (the helper
/// leaves by itself 10 s after it was asked).
pub const CLOSE_GRACE_MS: f64 = 15_000.0;

/// While a helper has not connected, the app polls this often to accept it.
pub const CONNECT_POLL_MS: f64 = 50.0;

/// What the arcade asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects.
    Kit(KitIntent),
    /// Room message. Execute in order: a save put always precedes the next save get.
    Send(ClientMsg),
    /// `GET /arcade/catalog` (once per run); answer with [`Arcade::on_catalog`].
    FetchCatalog {
        /// Echo it back.
        ticket: u64,
    },
    /// `GET /arcade/allowed-games`; answer with [`Arcade::on_allowed`].
    FetchAllowed {
        /// Echo it back.
        ticket: u64,
        /// Zone id.
        zone: String,
        /// `"col,row"`.
        cabinet: String,
    },
    /// Fetch content with the bearer (the token stays in the main process); answer with
    /// [`Arcade::on_content`] using [`crate::fetch_content`].
    FetchContent {
        /// Request id.
        id: u64,
        /// Server path, `/arcade/content/…`.
        path: String,
    },
    /// Drop that download: the cabinet closed (ARCADE-59a).
    AbortContent {
        /// The `FetchContent` id.
        id: u64,
    },
    /// World keyboard on/off while a cabinet or an arcade dialog has focus.
    WorldKeyboard(bool),
    /// Open an https page in the system browser (no helper).
    OpenExternal(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Stage {
    Idle,
    /// Between `actionReady` and the picker: catalog, then allow-list.
    Fetching {
        ticket: u64,
        cabinet: String,
        awaiting_allowed: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogKind {
    Picker,
    Lobby,
    Notice,
}

struct LobbyState {
    game: ArcadeGame,
    cabinet: String,
    busy: bool,
}

struct Cabinet {
    id: u64,
    kind: WebhostKind,
    game: Option<ArcadeGame>,
    /// The cabinet key of a launched match, for `arcadeLobbyLeave` on close.
    match_cabinet: Option<String>,
    left_sent: bool,
    link: Box<dyn HelperLink>,
    closing_since: Option<f64>,
    /// Outstanding content downloads: token -> (helper request id, path).
    fetches: HashMap<u64, (u64, String)>,
    /// Outstanding save loads: broker id -> (helper request id, path).
    loads: HashMap<u64, (u64, String)>,
    /// Save loads held back until an older cabinet of the same game has saved (ARCADE-59b).
    deferred: Vec<(u64, String)>,
    /// Snapshot requests we asked for.
    snapshots: HashSet<u64>,
    status: String,
    error: Option<String>,
    running: bool,
}

/// The arcade controller and its dialogs.
pub struct Arcade {
    zone: String,
    catalog: Option<Vec<ArcadeGame>>,
    allowed: Option<Vec<String>>,
    picker_cabinet: Option<String>,
    stage: Stage,
    dialog: Option<(DialogKind, ModalId)>,
    view: Arc<Mutex<View>>,
    stack: ModalStack,
    lobby: Option<LobbyState>,
    cabinets: Vec<Cabinet>,
    saves: SaveBroker,
    launcher: Box<dyn Launcher>,
    waker: Option<Waker>,
    other_modal: bool,
    kb_blocked: bool,
    next_id: u64,
    now_ms: f64,
}

impl Default for Arcade {
    fn default() -> Self {
        Arcade::with_launcher(Box::new(ProcessLauncher))
    }
}

fn lock(v: &Mutex<View>) -> MutexGuard<'_, View> {
    v.lock().unwrap_or_else(|e| e.into_inner())
}

/// The catalog entry as the helper wants it (`Open.target` for a cabinet).
fn game_json(g: &ArcadeGame) -> Value {
    let mut o = serde_json::Map::new();
    o.insert("id".into(), json!(g.id));
    o.insert("title".into(), json!(g.title));
    o.insert("blurb".into(), json!(g.blurb));
    o.insert("emulator".into(), json!(g.emulator.as_str()));
    o.insert("file".into(), json!(g.file));
    if let Some(v) = &g.version {
        o.insert("version".into(), json!(v));
    }
    o.insert("multiplayer".into(), json!(g.multiplayer));
    if let Some(c) = &g.core {
        o.insert("core".into(), json!(c));
    }
    Value::Object(o)
}

fn truncate_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `Number(x) || fallback` for the lobby's `max`.
fn js_number_or(v: Option<&Value>, fallback: u32) -> u32 {
    match v.and_then(Value::as_f64) {
        Some(n) if n.is_finite() && n != 0.0 && n >= 0.0 => n.min(f64::from(u32::MAX)) as u32,
        _ => fallback,
    }
}

impl Arcade {
    /// An arcade that starts helpers through `launcher` (tests substitute a fake).
    pub fn with_launcher(launcher: Box<dyn Launcher>) -> Arcade {
        Arcade {
            zone: String::new(),
            catalog: None,
            allowed: None,
            picker_cabinet: None,
            stage: Stage::Idle,
            dialog: None,
            view: Arc::new(Mutex::new(View::default())),
            stack: ModalStack::default(),
            lobby: None,
            cabinets: Vec::new(),
            saves: SaveBroker::default(),
            launcher,
            waker: None,
            other_modal: false,
            kb_blocked: false,
            next_id: 0,
            now_ms: 0.0,
        }
    }

    /// Registers the callback every helper link calls (from its reader thread) when a message
    /// arrives, so an app that renders on demand wakes and calls [`poll`](Self::poll) instead of
    /// polling every frame. Applies to helpers spawned after this call.
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    fn spawn_link(&mut self, kind: WebhostKind) -> Result<Box<dyn HelperLink>, WebhostUnavailable> {
        let mut link = self.launcher.spawn(kind)?;
        if let Some(w) = &self.waker {
            link.set_waker(w.clone());
        }
        Ok(link)
    }

    /// The zone the client is in (the allow-list is per zone and cabinet).
    pub fn set_zone(&mut self, zone: impl Into<String>) {
        self.zone = zone.into();
    }

    fn mint(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    // ---- keyboard gating (ARCADE-02, 52, 53) --------------------------------------------------------

    /// The world must not get keys while: the fetch for the picker runs, one of our dialogs is
    /// open, or a cabinet window is up. Restored on EVERY path out (ARCADE-52 fixes the three the
    /// oracle forgot) by deriving it from the state after each event and emitting only changes.
    fn wants_keyboard_blocked(&self) -> bool {
        self.stage != Stage::Idle || self.dialog.is_some() || self.cabinet_open()
    }

    fn sync_keyboard(&mut self, out: &mut Vec<Intent>) {
        let want = self.wants_keyboard_blocked();
        if want != self.kb_blocked {
            self.kb_blocked = want;
            out.push(Intent::WorldKeyboard(!want));
        }
    }

    /// Whether the world keyboard is currently refused by the arcade.
    pub fn keyboard_blocked(&self) -> bool {
        self.kb_blocked
    }

    /// Whether the picker, lobby or a notice is open.
    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// Whether a cabinet window is open (not closing).
    pub fn cabinet_open(&self) -> bool {
        self.cabinets
            .iter()
            .any(|c| c.kind == WebhostKind::Cabinet && c.closing_since.is_none())
    }

    /// How many helper processes are alive (cabinets, closing ones and iframe windows).
    pub fn helper_count(&self) -> usize {
        self.cabinets.len()
    }

    /// The status line of the open cabinet (what the helper last reported).
    pub fn cabinet_status(&self) -> Option<&str> {
        self.cabinets
            .iter()
            .find(|c| c.kind == WebhostKind::Cabinet && c.closing_since.is_none())
            .map(|c| c.status.as_str())
    }

    /// The app has another modal open (or not). While one is, `open` is refused (ARCADE-12); when
    /// one OPENS while our dialog is up, ours closes through the same path as a dismissal
    /// (ARCADE-51: one modal at a time).
    pub fn set_other_modal_open(&mut self, open: bool) -> Vec<Intent> {
        let mut out = Vec::new();
        let opened = open && !self.other_modal;
        self.other_modal = open;
        if opened {
            self.dismiss_dialog(&mut out);
        }
        self.sync_keyboard(&mut out);
        out
    }

    /// ARCADE-50, the click that starts it all: `actionApproach {col, row}` with the furniture's
    /// ANCHOR tile. The server walks the avatar there and, on arrival, sends `actionReady`, which
    /// [`on_server_msg`](Self::on_server_msg) turns into [`open`](Self::open). The scene decides
    /// which click is on an arcade cabinet; this is the message it sends.
    pub fn approach(col: i32, row: i32) -> ClientMsg {
        ClientMsg::ActionApproach(pa_wire::Tile { col, row })
    }

    // ---- opening (ARCADE-01, 03, 04, 12) ----------------------------------------------------------------

    /// A cabinet was reached (`actionReady arcade`): fetch the catalog (once per run), then the
    /// allow-list (every time), then show the picker.
    pub fn open(&mut self, col: i32, row: i32) -> Vec<Intent> {
        let mut out = Vec::new();
        // Guard 1: a cabinet is up, a dialog is up (ours or the app's) or we are already fetching.
        if self.cabinet_open()
            || self.dialog.is_some()
            || self.other_modal
            || self.stage != Stage::Idle
        {
            return out;
        }
        let cabinet = format!("{col},{row}");
        let ticket = self.mint();
        let have_catalog = self.catalog.is_some();
        self.stage = Stage::Fetching {
            ticket,
            cabinet,
            awaiting_allowed: have_catalog,
        };
        if have_catalog {
            self.request_allowed(&mut out);
        } else {
            out.push(Intent::FetchCatalog { ticket });
        }
        self.sync_keyboard(&mut out);
        out
    }

    /// Abandons a picker fetch that is still running (the app navigates away): its answers are
    /// then ignored and the keyboard comes back.
    pub fn cancel_open(&mut self) -> Vec<Intent> {
        let mut out = Vec::new();
        self.stage = Stage::Idle;
        self.sync_keyboard(&mut out);
        out
    }

    fn request_allowed(&mut self, out: &mut Vec<Intent>) {
        let Stage::Fetching {
            ticket, cabinet, ..
        } = &self.stage
        else {
            return;
        };
        let ticket = *ticket;
        if self.zone.is_empty() {
            // No zone, no restriction (the oracle asks only with both known).
            self.on_allowed_inner(ticket, None, out);
        } else {
            out.push(Intent::FetchAllowed {
                ticket,
                zone: self.zone.clone(),
                cabinet: cabinet.clone(),
            });
        }
    }

    /// The answer to [`Intent::FetchCatalog`]. The first attempt's result is kept for the run,
    /// success or not (ARCADE-47): pass the empty list for a failure.
    pub fn on_catalog(&mut self, ticket: u64, games: Vec<ArcadeGame>) -> Vec<Intent> {
        let mut out = Vec::new();
        if self.catalog.is_none() {
            self.catalog = Some(games);
        }
        if let Stage::Fetching {
            ticket: t,
            awaiting_allowed,
            ..
        } = &mut self.stage
            && *t == ticket
            && !*awaiting_allowed
        {
            *awaiting_allowed = true;
            self.request_allowed(&mut out);
        }
        self.sync_keyboard(&mut out);
        out
    }

    /// The answer to [`Intent::FetchAllowed`]; `None` is "no restriction" (any failure).
    pub fn on_allowed(&mut self, ticket: u64, allowed: Option<Vec<String>>) -> Vec<Intent> {
        let mut out = Vec::new();
        self.on_allowed_inner(ticket, allowed, &mut out);
        out
    }

    fn on_allowed_inner(
        &mut self,
        ticket: u64,
        allowed: Option<Vec<String>>,
        out: &mut Vec<Intent>,
    ) {
        let cabinet = match &self.stage {
            Stage::Fetching {
                ticket: t,
                cabinet,
                awaiting_allowed: true,
            } if *t == ticket => cabinet.clone(),
            _ => return,
        };
        self.stage = Stage::Idle;
        // Guard 2, after the awaits: a dialog or a cabinet appeared meanwhile.
        if self.dialog.is_some() || self.other_modal || self.cabinet_open() {
            self.sync_keyboard(out);
            return;
        }
        self.allowed = allowed;
        self.picker_cabinet = Some(cabinet);
        self.show_picker();
        self.sync_keyboard(out);
    }

    fn catalog_game(&self, id: &str) -> Option<ArcadeGame> {
        self.catalog.as_ref()?.iter().find(|g| g.id == id).cloned()
    }

    fn show_picker(&mut self) {
        let all = self.catalog.clone().unwrap_or_default();
        let total = all.len();
        let games: Vec<ArcadeGame> = match &self.allowed {
            Some(ids) => all.into_iter().filter(|g| ids.contains(&g.id)).collect(),
            None => all,
        };
        let cabinet_known = self.picker_cabinet.is_some();
        let mut pv = PickerView::default();
        if games.is_empty() {
            pv.empty = Some(if total > 0 {
                Empty::NotEnabled
            } else {
                Empty::NoGames
            });
        }
        pv.rows = games
            .iter()
            .map(|g| Row {
                id: g.id.clone(),
                title: g.title.clone(),
                subtitle: format!(
                    "{}{}",
                    g.blurb,
                    if g.multiplayer {
                        format!(" · up to {}P", g.max_players)
                    } else {
                        String::new()
                    }
                ),
                lobby: g.multiplayer && cabinet_known,
                max_players: g.max_players,
            })
            .collect();
        self.open_dialog(
            DialogKind::Picker,
            PICKER_TITLE.to_owned(),
            DialogView::Picker(pv),
        );
    }

    // ---- dialogs --------------------------------------------------------------------------------------

    fn open_dialog(&mut self, kind: DialogKind, title: String, content: DialogView) {
        {
            let mut v = lock(&self.view);
            v.dialog = Some(content);
            v.events.clear();
        }
        let body_view = self.view.clone();
        let cancel_view = self.view.clone();
        let mut d = PaDialog::new(title, move |ui, out| {
            let mut v = lock(&body_view);
            view::draw(ui, &mut v, out);
        });
        d.on_cancel = Some(Box::new(move || {
            lock(&cancel_view).events.push(UiEvent::Dismiss);
        }));
        let id = open_pa_dialog(&mut self.stack, d);
        self.dialog = Some((kind, id));
    }

    /// Removes our dialog without any of its callbacks.
    fn close_dialog_silent(&mut self) -> Option<DialogKind> {
        let (kind, id) = self.dialog.take()?;
        self.stack.close_silent(id);
        let mut v = lock(&self.view);
        v.dialog = None;
        v.events.clear();
        Some(kind)
    }

    /// Every way a dialog ends WITHOUT the player having chosen to go on (Esc, backdrop, ✕,
    /// Cancel, Close, another modal opening): a lobby is left, the keyboard comes back
    /// (ARCADE-51).
    fn dismiss_dialog(&mut self, out: &mut Vec<Intent>) {
        let Some(kind) = self.close_dialog_silent() else {
            return;
        };
        if kind == DialogKind::Lobby
            && let Some(l) = self.lobby.take()
            // A busy notice never joined; the server would ignore the Leave (ARCADE-51 allows
            // skipping that no-op).
            && !l.busy
        {
            out.push(Intent::Send(ClientMsg::ArcadeLobbyLeave(l.cabinet)));
        }
        self.lobby = None;
        self.sync_keyboard(out);
    }

    /// Draws the picker, lobby and notices. Call every frame the arcade is [`dialog_open`](Self::dialog_open)
    /// (and it is cheap to call when it is not).
    pub fn show(&mut self, ctx: &egui::Context) -> Vec<Intent> {
        let mut out = Vec::new();
        if self.stack.is_empty() && self.dialog.is_none() {
            return out;
        }
        let mut kit = Vec::new();
        self.stack.show(ctx, &mut kit);
        out.extend(kit.into_iter().map(Intent::Kit));
        let events = std::mem::take(&mut lock(&self.view).events);
        for e in events {
            self.on_ui_event(e, &mut out);
        }
        self.sync_keyboard(&mut out);
        out
    }

    fn on_ui_event(&mut self, e: UiEvent, out: &mut Vec<Intent>) {
        match e {
            UiEvent::Dismiss | UiEvent::Close => self.dismiss_dialog(out),
            UiEvent::Pick(id) => {
                if self.dialog.map(|d| d.0) != Some(DialogKind::Picker) {
                    return;
                }
                let Some(game) = self.catalog_game(&id) else {
                    return;
                };
                self.close_dialog_silent();
                self.start_game(game, None, None, out);
            }
            UiEvent::Multiplayer(id) => {
                if self.dialog.map(|d| d.0) != Some(DialogKind::Picker) {
                    return;
                }
                let (Some(game), Some(cabinet)) =
                    (self.catalog_game(&id), self.picker_cabinet.clone())
                else {
                    return;
                };
                if !game.multiplayer {
                    return;
                }
                self.close_dialog_silent();
                // ARCADE-56: a Leave is per SESSION, and the server removes the session from the
                // FIRST match that lists it. So a match we closed is left before a new lobby is
                // joined, never after.
                for c in &mut self.cabinets {
                    if let Some(k) = &c.match_cabinet
                        && !c.left_sent
                    {
                        c.left_sent = true;
                        out.push(Intent::Send(ClientMsg::ArcadeLobbyLeave(k.clone())));
                    }
                }
                out.push(Intent::Send(ClientMsg::ArcadeLobbyJoin {
                    game: game.id.clone(),
                    cabinet: cabinet.clone(),
                }));
                let title = lobby_title(&game.title);
                self.lobby = Some(LobbyState {
                    game,
                    cabinet,
                    busy: false,
                });
                self.open_dialog(
                    DialogKind::Lobby,
                    title,
                    DialogView::Lobby(LobbyView::Connecting),
                );
            }
            UiEvent::Reset(id) => out.push(Intent::Send(reset_message(&id))),
            UiEvent::Mode(mode) => {
                if let Some(l) = &self.lobby {
                    out.push(Intent::Send(ClientMsg::ArcadeLobbyMode {
                        cabinet: l.cabinet.clone(),
                        mode: mode.to_owned(),
                    }));
                }
            }
            UiEvent::Start => {
                if let Some(l) = &self.lobby {
                    out.push(Intent::Send(ClientMsg::ArcadeLobbyStart(l.cabinet.clone())));
                }
            }
        }
    }

    fn notice(&mut self, title: String, text: String) {
        self.close_dialog_silent();
        self.open_dialog(DialogKind::Notice, title, DialogView::Notice(text));
    }

    // ---- server messages ------------------------------------------------------------------------------------

    /// `actionReady` (arcade, iframe), `arcadeLobby`, `arcadeLaunch`, `arcadeSaveData`.
    pub fn on_server_msg(&mut self, msg: &ServerMsg) -> Vec<Intent> {
        let mut out = Vec::new();
        match msg {
            ServerMsg::ActionReady { kind, at, .. } if kind == "arcade" => {
                return self.open(at.col, at.row);
            }
            ServerMsg::ActionReady {
                kind, url: Some(u), ..
            } if kind == "iframe" => {
                return self.open_iframe(u, u);
            }
            ServerMsg::ArcadeSaveData { game, data } => {
                if let Some((id, data)) = self.saves.on_data(game, data.clone()) {
                    self.resolve_load(id, data, &mut out);
                }
            }
            ServerMsg::ArcadeLobby(v) => self.on_lobby(v, &mut out),
            ServerMsg::ArcadeLaunch(v) => self.on_launch(v, &mut out),
            _ => {}
        }
        out
    }

    fn on_lobby(&mut self, m: &Value, out: &mut Vec<Intent>) {
        // Ignored unless a lobby is open AND the message is for its cabinet (ARCADE-57).
        let Some(l) = &mut self.lobby else { return };
        if m.get("cabinet").and_then(Value::as_str) != Some(l.cabinet.as_str()) {
            return;
        }
        let truthy = |k: &str| m.get(k).and_then(Value::as_bool).unwrap_or(false);
        if truthy("closed") {
            // The host left or the match dissolved: no Leave to send, and the keyboard comes
            // back, which the oracle forgot (ARCADE-52b).
            self.lobby = None;
            self.close_dialog_silent();
            self.sync_keyboard(out);
            return;
        }
        let content = if truthy("busy") {
            l.busy = true;
            LobbyView::Busy {
                running: m.get("reason").and_then(Value::as_str) == Some("running"),
            }
        } else {
            // A started match is never rendered as a lobby (ARCADE-57): it is the echo of a
            // join by a member, and a launched client has no lobby.
            if truthy("started") {
                return;
            }
            l.busy = false;
            let members = m
                .get("members")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|n| n.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            LobbyView::State {
                members,
                you_are_host: truthy("youAreHost"),
                coop: m.get("mode").and_then(Value::as_str) == Some("coop"),
                max: js_number_or(m.get("max"), 4),
            }
        };
        if self.dialog.map(|d| d.0) == Some(DialogKind::Lobby) {
            lock(&self.view).dialog = Some(DialogView::Lobby(content));
        }
    }

    fn on_launch(&mut self, m: &Value, out: &mut Vec<Intent>) {
        let Some(l) = &self.lobby else { return };
        if !m.is_object() || m.get("cabinet").and_then(Value::as_str) != Some(l.cabinet.as_str()) {
            return;
        }
        // The lobby is cleared BEFORE the dialog closes, so closing it sends no Leave.
        let Some(l) = self.lobby.take() else { return };
        self.close_dialog_silent();
        self.start_game(l.game, Some(m.clone()), Some(l.cabinet), out);
    }

    // ---- starting and closing cabinets ------------------------------------------------------------------------

    fn start_game(
        &mut self,
        game: ArcadeGame,
        launch: Option<Value>,
        match_cabinet: Option<String>,
        out: &mut Vec<Intent>,
    ) {
        // ARCADE-16: a launch in progress is not interrupted.
        if self.cabinet_open() {
            self.sync_keyboard(out);
            return;
        }
        let mut link = match self.spawn_link(WebhostKind::Cabinet) {
            Ok(l) => l,
            Err(e) => {
                self.cannot_start(&game, &e);
                if let Some(k) = match_cabinet {
                    // A match we cannot play must not hold a seat.
                    out.push(Intent::Send(ClientMsg::ArcadeLobbyLeave(k)));
                }
                self.sync_keyboard(out);
                return;
            }
        };
        // `Launch` goes BEFORE `Open`: the helper holds it until the boot.
        if let Some(l) = &launch {
            let _ = link.send(&HostMsg::Launch { launch: l.clone() });
        }
        let opened = link.send(&HostMsg::Open {
            kind: "cabinet".into(),
            target: game_json(&game).to_string(),
            title: truncate_chars(&format!("🕹 {}", game.title), 200),
        });
        if let Err(e) = opened {
            link.kill();
            self.cannot_start(&game, &WebhostUnavailable::Spawn(e.to_string()));
            if let Some(k) = match_cabinet {
                out.push(Intent::Send(ClientMsg::ArcadeLobbyLeave(k)));
            }
            self.sync_keyboard(out);
            return;
        }
        let id = self.mint();
        self.cabinets.push(Cabinet {
            id,
            kind: WebhostKind::Cabinet,
            game: Some(game),
            match_cabinet,
            left_sent: false,
            link,
            closing_since: None,
            fetches: HashMap::new(),
            loads: HashMap::new(),
            deferred: Vec::new(),
            snapshots: HashSet::new(),
            status: "… loading".into(),
            error: None,
            running: false,
        });
        self.sync_keyboard(out);
    }

    fn cannot_start(&mut self, game: &ArcadeGame, why: &WebhostUnavailable) {
        self.notice(
            format!("🕹 {}", game.title),
            format!("Could not start the game.\n{why}"),
        );
    }

    /// Asks every open cabinet and iframe window to close (the helper snapshots, uploads through
    /// this controller and says `Closed`).
    pub fn close_all(&mut self) -> Vec<Intent> {
        let mut out = Vec::new();
        let ids: Vec<u64> = self.cabinets.iter().map(|c| c.id).collect();
        for id in ids {
            self.begin_close(id, &mut out);
        }
        self.sync_keyboard(&mut out);
        out
    }

    /// Aborts everything that is still waiting for the cabinet (ARCADE-46, 59a): downloads are
    /// dropped (and the app told to stop them), pending save loads forgotten, and the helper
    /// asked to close. Answers that arrive later find nobody and are dropped.
    fn begin_close(&mut self, id: u64, out: &mut Vec<Intent>) {
        let now = self.now_ms;
        let Some(c) = self.cabinets.iter_mut().find(|c| c.id == id) else {
            return;
        };
        if c.closing_since.is_some() {
            return;
        }
        c.closing_since = Some(now);
        for (token, _) in c.fetches.drain() {
            out.push(Intent::AbortContent { id: token });
        }
        for (broker, _) in c.loads.drain() {
            self.saves.cancel(broker);
        }
        c.deferred.clear();
        c.snapshots.clear();
        let _ = c.link.send(&HostMsg::Close);
        if let Some(k) = c.match_cabinet.clone()
            && !c.left_sent
        {
            // The host-initiated path leaves at once, as the oracle's `close()` does.
            c.left_sent = true;
            out.push(Intent::Send(ClientMsg::ArcadeLobbyLeave(k)));
        }
    }

    /// Takes a finished (or killed) helper out and does what its end implies.
    fn finish_cabinet(&mut self, id: u64, out: &mut Vec<Intent>) {
        let Some(i) = self.cabinets.iter().position(|c| c.id == id) else {
            return;
        };
        let mut c = self.cabinets.remove(i);
        c.link.kill();
        for (token, _) in c.fetches.drain() {
            out.push(Intent::AbortContent { id: token });
        }
        for (broker, _) in c.loads.drain() {
            self.saves.cancel(broker);
        }
        if let Some(k) = c.match_cabinet.take()
            && !c.left_sent
        {
            out.push(Intent::Send(ClientMsg::ArcadeLobbyLeave(k)));
        }
        if c.kind == WebhostKind::Cabinet
            && !c.running
            && let (Some(err), Some(game)) = (c.error.take(), c.game.take())
            && self.dialog.is_none()
        {
            self.notice(
                format!("🕹 {}", game.title),
                format!("Could not start the game.\n{err}"),
            );
        }
    }

    /// Ends the app's use of the arcade: every helper is killed at once (app exit).
    pub fn shutdown(&mut self) {
        for c in &mut self.cabinets {
            c.link.kill();
        }
        self.cabinets.clear();
    }

    /// Asks every running js-dos cabinet for a snapshot and uploads it as `arcadeSavePut` when it
    /// arrives: an orderly zone switch or quit saves where the oracle lost the game (ARCADE-55).
    pub fn persist_all(&mut self) -> Vec<Intent> {
        let mut ids = Vec::new();
        for c in &self.cabinets {
            if c.kind == WebhostKind::Cabinet
                && c.closing_since.is_none()
                && c.game.as_ref().is_some_and(saves)
            {
                ids.push(c.id);
            }
        }
        for cid in ids {
            let req = self.mint();
            if let Some(c) = self.cabinets.iter_mut().find(|c| c.id == cid) {
                c.snapshots.insert(req);
                let _ = c.link.send(&HostMsg::SaveSnapshotRequest { id: req });
            }
        }
        Vec::new()
    }

    // ---- the helper's messages ----------------------------------------------------------------------------------

    /// Drives the cabinets: drains every helper, answers what they asked, expires save loads
    /// (8 s) and kills a helper that outstayed its welcome. Call it when the waker fires, at
    /// [`next_deadline_ms`](Self::next_deadline_ms), and after any call that sends to a helper.
    pub fn poll(&mut self, now_ms: f64) -> Vec<Intent> {
        self.now_ms = now_ms;
        let mut out = Vec::new();
        let ids: Vec<u64> = self.cabinets.iter().map(|c| c.id).collect();
        for id in ids {
            let msgs = match self.cabinets.iter_mut().find(|c| c.id == id) {
                Some(c) => c.link.poll(),
                None => continue,
            };
            for m in msgs {
                if !self.cabinets.iter().any(|c| c.id == id) {
                    break;
                }
                self.on_helper(id, m, &mut out);
            }
        }
        let overdue: Vec<u64> = self
            .cabinets
            .iter()
            .filter(|c| {
                c.closing_since
                    .is_some_and(|t| now_ms - t >= CLOSE_GRACE_MS)
            })
            .map(|c| c.id)
            .collect();
        for id in overdue {
            self.finish_cabinet(id, &mut out);
        }
        for broker in self.saves.tick(now_ms) {
            self.resolve_load(broker, None, &mut out);
        }
        self.release_deferred(&mut out);
        self.sync_keyboard(&mut out);
        out
    }

    /// The earliest time something here needs [`poll`](Self::poll): a save load's 8 s deadline, the
    /// close grace, and, while a helper has not connected yet, the next accept attempt
    /// ([`CONNECT_POLL_MS`] away). Once a helper is connected its messages wake the app through
    /// [`set_waker`](Self::set_waker), so an idle app with a cabinet open need not poll.
    pub fn next_deadline_ms(&self) -> Option<f64> {
        let connect = self
            .cabinets
            .iter()
            .any(|c| c.link.connecting())
            .then_some(self.now_ms + CONNECT_POLL_MS);
        match (self.next_deadline_core(), connect) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn next_deadline_core(&self) -> Option<f64> {
        let closing = self
            .cabinets
            .iter()
            .filter_map(|c| c.closing_since.map(|t| t + CLOSE_GRACE_MS))
            .min_by(f64::total_cmp);
        match (self.saves.next_deadline_ms(), closing) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn answer(c: &mut Cabinet, helper_id: u64, path: String, r: ContentResult) {
        let (status, body) = if r.body.len() > MAX_CONTENT_BYTES {
            tracing::warn!(
                bytes = r.body.len(),
                "game content is larger than the host will hand over"
            );
            (413, Vec::new())
        } else {
            (r.status, r.body)
        };
        // A body that would not fit one IPC frame travels as several `Content` frames with the same
        // id (`more: true` on all but the last, which carries the status).
        let mut chunks = body.chunks(CONTENT_CHUNK_BYTES).peekable();
        let enc = base64::engine::general_purpose::STANDARD;
        if chunks.peek().is_none() {
            let _ = c.link.send(&HostMsg::Content {
                id: helper_id,
                path,
                status,
                body_b64: String::new(),
                more: false,
            });
            return;
        }
        while let Some(chunk) = chunks.next() {
            let more = chunks.peek().is_some();
            if c.link
                .send(&HostMsg::Content {
                    id: helper_id,
                    path: path.clone(),
                    status,
                    body_b64: enc.encode(chunk),
                    more,
                })
                .is_err()
            {
                return;
            }
        }
    }

    fn on_helper(&mut self, cid: u64, msg: HelperMsg, out: &mut Vec<Intent>) {
        match msg {
            HelperMsg::Status { text } => {
                if let Some(c) = self.cabinets.iter_mut().find(|c| c.id == cid) {
                    if text.contains("running") {
                        c.running = true;
                    }
                    c.status = truncate_chars(&text, 256);
                }
            }
            HelperMsg::Error { message } => {
                if let Some(c) = self.cabinets.iter_mut().find(|c| c.id == cid) {
                    c.error = Some(truncate_chars(&message, 256));
                }
            }
            HelperMsg::Closed => self.finish_cabinet(cid, out),
            HelperMsg::ContentRequest { id, path } => self.on_content_request(cid, id, path, out),
            HelperMsg::SaveSnapshot { id, data_b64 } => self.on_snapshot(cid, id, &data_b64, out),
        }
    }

    fn on_content_request(
        &mut self,
        cid: u64,
        helper_id: u64,
        path: String,
        out: &mut Vec<Intent>,
    ) {
        let Some(idx) = self.cabinets.iter().position(|c| c.id == cid) else {
            return;
        };
        if self.cabinets[idx].closing_since.is_some() {
            return;
        }
        let game = self.cabinets[idx].game.clone();
        match (parse_helper_path(&path), game) {
            (Some(HelperPath::Game(rest)), Some(g)) if names_game_file(&rest, &g) => {
                // The helper's relative path, verbatim, becomes the server path (ARCADE-17).
                let token = self.mint();
                self.cabinets[idx]
                    .fetches
                    .insert(token, (helper_id, path.clone()));
                out.push(Intent::FetchContent {
                    id: token,
                    path: format!("/arcade/content/{rest}"),
                });
            }
            (Some(HelperPath::Save(gid)), Some(g)) if g.id == gid && saves(&g) => {
                // ARCADE-59b: a cabinet of the same game that is still closing may owe a save.
                let owes = self.cabinets.iter().any(|o| {
                    o.id != cid
                        && o.closing_since.is_some()
                        && o.game.as_ref().is_some_and(|og| og.id == gid)
                });
                if owes {
                    self.cabinets[idx].deferred.push((helper_id, path));
                } else {
                    self.request_load(cid, helper_id, path, &gid, out);
                }
            }
            _ => {
                let c = &mut self.cabinets[idx];
                Self::answer(c, helper_id, path, ContentResult::status(404));
            }
        }
    }

    fn request_load(
        &mut self,
        cid: u64,
        helper_id: u64,
        path: String,
        game: &str,
        out: &mut Vec<Intent>,
    ) {
        let req = self.saves.request(game, self.now_ms);
        if let Some(old) = req.superseded {
            self.resolve_load(old, None, out);
        }
        if let Some(c) = self.cabinets.iter_mut().find(|c| c.id == cid) {
            c.loads.insert(req.id, (helper_id, path));
        }
        out.push(Intent::Send(req.msg));
    }

    fn release_deferred(&mut self, out: &mut Vec<Intent>) {
        let mut ready: Vec<(u64, u64, String, String)> = Vec::new();
        for c in &self.cabinets {
            if c.deferred.is_empty() || c.closing_since.is_some() {
                continue;
            }
            let Some(g) = &c.game else { continue };
            let owes = self.cabinets.iter().any(|o| {
                o.id != c.id
                    && o.closing_since.is_some()
                    && o.game.as_ref().is_some_and(|og| og.id == g.id)
            });
            if !owes {
                for (h, p) in &c.deferred {
                    ready.push((c.id, *h, p.clone(), g.id.clone()));
                }
            }
        }
        for (cid, h, p, g) in ready {
            if let Some(c) = self.cabinets.iter_mut().find(|c| c.id == cid) {
                c.deferred.retain(|(dh, _)| *dh != h);
            }
            self.request_load(cid, h, p, &g, out);
        }
    }

    fn resolve_load(&mut self, broker: u64, data: Option<Vec<u8>>, _out: &mut Vec<Intent>) {
        for c in &mut self.cabinets {
            if let Some((helper_id, path)) = c.loads.remove(&broker) {
                let r = match data {
                    Some(d) => ContentResult::ok(d),
                    None => ContentResult::status(404),
                };
                Self::answer(c, helper_id, path, r);
                return;
            }
        }
    }

    /// The result of an [`Intent::FetchContent`]. A download whose cabinet closed meanwhile has no
    /// taker and is dropped (ARCADE-46).
    pub fn on_content(&mut self, token: u64, result: ContentResult) -> Vec<Intent> {
        let mut out = Vec::new();
        for c in &mut self.cabinets {
            if let Some((helper_id, path)) = c.fetches.remove(&token) {
                if c.closing_since.is_none() {
                    Self::answer(c, helper_id, path, result);
                }
                break;
            }
        }
        self.sync_keyboard(&mut out);
        out
    }

    fn on_snapshot(&mut self, cid: u64, id: u64, data_b64: &str, out: &mut Vec<Intent>) {
        let Some(c) = self.cabinets.iter_mut().find(|c| c.id == cid) else {
            return;
        };
        // 0 is the closing snapshot nobody asked for; any other id must be one we asked.
        if id != 0 && !c.snapshots.remove(&id) {
            return;
        }
        let Some(game) = c.game.clone() else { return };
        if !saves(&game) {
            return;
        }
        // Bound before decoding: base64 of the cap, plus padding.
        if data_b64.len() > SAVE_MAX_BYTES / 3 * 4 + 8 {
            tracing::warn!(game = %game.id, "a save over 4 MiB is not uploaded (it can never be stored)");
            return;
        }
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data_b64) else {
            return;
        };
        match put_message(&game.id, bytes) {
            Some(m) => out.push(Intent::Send(m)),
            None => {
                tracing::debug!(game = %game.id, "empty or oversized save not uploaded");
            }
        }
    }

    // ---- iframe pages (HTTP-43, DEV-13) ---------------------------------------------------------------------------------

    /// An `iframe` action: an https page in a helper window, or in the system browser where the
    /// helper cannot start. Anything but `https://` is ignored. Opening another replaces the
    /// current one.
    pub fn open_iframe(&mut self, url: &str, title: &str) -> Vec<Intent> {
        let mut out = Vec::new();
        if !crate::is_allowed_iframe_url(url) {
            return out;
        }
        match self.spawn_link(WebhostKind::Iframe) {
            Ok(mut link) => {
                let previous: Vec<u64> = self
                    .cabinets
                    .iter()
                    .filter(|c| c.kind == WebhostKind::Iframe && c.closing_since.is_none())
                    .map(|c| c.id)
                    .collect();
                for id in previous {
                    self.begin_close(id, &mut out);
                }
                let sent = link.send(&HostMsg::Open {
                    kind: "iframe".into(),
                    target: url.to_owned(),
                    title: truncate_chars(title, 200),
                });
                if sent.is_err() {
                    link.kill();
                    out.push(Intent::OpenExternal(url.to_owned()));
                } else {
                    let id = self.mint();
                    self.cabinets.push(Cabinet {
                        id,
                        kind: WebhostKind::Iframe,
                        game: None,
                        match_cabinet: None,
                        left_sent: true,
                        link,
                        closing_since: None,
                        fetches: HashMap::new(),
                        loads: HashMap::new(),
                        deferred: Vec::new(),
                        snapshots: HashSet::new(),
                        status: String::new(),
                        error: None,
                        running: false,
                    });
                }
            }
            Err(_) => out.push(Intent::OpenExternal(url.to_owned())),
        }
        out
    }
}
