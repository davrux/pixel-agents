//! Fakes shared by the integration tests: a scripted helper link and a launcher over it.
#![allow(dead_code, missing_docs)]

use pa_arcade::ipc::{HelperMsg, HostMsg};
use pa_arcade::{
    Arcade, ArcadeGame, HelperLink, Intent, Launcher, WebhostKind, WebhostUnavailable,
};
use pa_shared::arcade::Emulator;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct LinkState {
    pub sent: Vec<HostMsg>,
    pub inbox: Vec<HelperMsg>,
    pub killed: bool,
    pub kind: Option<WebhostKind>,
    pub connecting: bool,
    pub waker: Option<pa_arcade::Waker>,
}

pub type Link = Arc<Mutex<LinkState>>;

pub struct FakeLink(pub Link);

impl HelperLink for FakeLink {
    fn send(&mut self, msg: &HostMsg) -> std::io::Result<()> {
        self.0.lock().unwrap().sent.push(msg.clone());
        Ok(())
    }
    fn poll(&mut self) -> Vec<HelperMsg> {
        std::mem::take(&mut self.0.lock().unwrap().inbox)
    }
    fn kill(&mut self) {
        self.0.lock().unwrap().killed = true;
    }
    fn set_waker(&mut self, w: pa_arcade::Waker) {
        self.0.lock().unwrap().waker = Some(w);
    }
    fn connecting(&self) -> bool {
        self.0.lock().unwrap().connecting
    }
}

#[derive(Clone, Default)]
pub struct Fleet {
    pub links: Arc<Mutex<Vec<Link>>>,
    pub fail: Arc<Mutex<Option<WebhostUnavailable>>>,
}

impl Fleet {
    pub fn launcher(&self) -> Box<dyn Launcher> {
        Box::new(FakeLauncher(self.clone()))
    }
    pub fn link(&self, i: usize) -> Link {
        self.links.lock().unwrap()[i].clone()
    }
    pub fn count(&self) -> usize {
        self.links.lock().unwrap().len()
    }
    pub fn sent(&self, i: usize) -> Vec<HostMsg> {
        self.link(i).lock().unwrap().sent.clone()
    }
    pub fn tell(&self, i: usize, m: HelperMsg) {
        self.link(i).lock().unwrap().inbox.push(m);
    }
}

pub struct FakeLauncher(Fleet);

impl Launcher for FakeLauncher {
    fn spawn(&mut self, kind: WebhostKind) -> Result<Box<dyn HelperLink>, WebhostUnavailable> {
        if let Some(e) = self.0.fail.lock().unwrap().take() {
            return Err(e);
        }
        let link: Link = Arc::new(Mutex::new(LinkState {
            kind: Some(kind),
            ..LinkState::default()
        }));
        self.0.links.lock().unwrap().push(link.clone());
        Ok(Box::new(FakeLink(link)))
    }
}

pub fn game(id: &str, multiplayer: bool) -> ArcadeGame {
    ArcadeGame {
        id: id.into(),
        file: format!("{id}.jsdos"),
        emulator: Emulator::Jsdos,
        title: format!("Title {id}"),
        blurb: format!("Blurb {id}"),
        version: Some("v1".into()),
        multiplayer,
        max_players: if multiplayer { 4 } else { 1 },
        core: None,
    }
}

pub fn rom(id: &str) -> ArcadeGame {
    ArcadeGame {
        emulator: Emulator::EmulatorJs,
        file: format!("{id}.nes"),
        core: Some("nes".into()),
        ..game(id, false)
    }
}

pub fn ticket_of(intents: &[Intent]) -> u64 {
    intents
        .iter()
        .find_map(|i| match i {
            Intent::FetchCatalog { ticket } | Intent::FetchAllowed { ticket, .. } => Some(*ticket),
            _ => None,
        })
        .expect("a fetch intent")
}

/// Walks `open` -> catalog -> allow-list and returns every intent produced on the way.
pub fn open_picker(
    a: &mut Arcade,
    col: i32,
    row: i32,
    games: Vec<ArcadeGame>,
    allowed: Option<Vec<String>>,
) -> Vec<Intent> {
    let mut all = a.open(col, row);
    if all.iter().any(|i| matches!(i, Intent::FetchCatalog { .. })) {
        let t = ticket_of(&all);
        all.extend(a.on_catalog(t, games));
    }
    if let Some(t) = all.iter().rev().find_map(|i| match i {
        Intent::FetchAllowed { ticket, .. } => Some(*ticket),
        _ => None,
    }) {
        all.extend(a.on_allowed(t, allowed));
    }
    all
}

pub fn kb(intents: &[Intent]) -> Vec<bool> {
    intents
        .iter()
        .filter_map(|i| match i {
            Intent::WorldKeyboard(b) => Some(*b),
            _ => None,
        })
        .collect()
}

pub fn sends(intents: &[Intent]) -> Vec<pa_wire::ClientMsg> {
    intents
        .iter()
        .filter_map(|i| match i {
            Intent::Send(m) => Some(m.clone()),
            _ => None,
        })
        .collect()
}

// ---- a harness around the arcade's dialogs --------------------------------------------------------

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

pub struct App {
    pub a: Arcade,
    pub out: Vec<Intent>,
}

pub fn app(a: Arcade) -> Harness<'static, App> {
    let mut h = pa_kit::testing::harness_state(
        (640.0, 520.0),
        App { a, out: Vec::new() },
        |ui, app: &mut App| {
            let i = app.a.show(ui.ctx());
            app.out.extend(i);
        },
    );
    h.run();
    h
}

/// Intents the dialogs produced since the last call.
pub fn take(h: &mut Harness<'static, App>) -> Vec<Intent> {
    std::mem::take(&mut h.state_mut().out)
}

/// A modal re-centres itself a frame after its content changes; a few steps let it settle so a
/// button's rectangle is where the next click will find it.
pub fn settle(h: &mut Harness<'static, App>) {
    for _ in 0..6 {
        h.step();
    }
}

pub fn click(h: &mut Harness<'static, App>, label: &str) {
    h.get_by_label(label).click();
    settle(h);
}

pub fn has(h: &Harness<'static, App>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// A picker over `games`, open in an `app` harness, with the intents so far.
pub fn picker(
    fleet: &Fleet,
    games: Vec<ArcadeGame>,
    allowed: Option<Vec<String>>,
) -> (Harness<'static, App>, Vec<Intent>) {
    let mut a = Arcade::with_launcher(fleet.launcher());
    a.set_zone("uponu");
    let intents = open_picker(&mut a, 3, 4, games, allowed);
    let mut h = app(a);
    settle(&mut h);
    (h, intents)
}

/// The wide `Close` button of a notice (the header's ✕ chip is also named "Close").
pub fn click_wide_close(h: &mut Harness<'static, App>) {
    let widest = h
        .get_all_by_label("Close")
        .max_by(|a, b| a.rect().width().total_cmp(&b.rect().width()))
        .unwrap();
    widest.click();
    settle(h);
}
