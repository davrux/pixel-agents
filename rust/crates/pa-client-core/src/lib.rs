//! What every part of the client shares: the server connection's types ([`net`]), HTTP with
//! the right credentials ([`server_io`] for assets, [`http`] for every other request), the house
//! look ([`kit`]) and the widgets more than one area draws ([`widgets`]), which panels are open
//! ([`Panels`]), whether the chrome holds the pointer ([`UiFocus`]), the viewer's settings
//! ([`settings::ViewerSettings`]), sound effects ([`sound`]), what the app as a whole does
//! ([`app`]: reload, sign out, the remembered zone) and who gets the next world click
//! ([`WorldClickClaim`]).
//!
//! The world renderer and each UI area are separate crates that depend on this one and on
//! nothing of each other: a menu opens another area's panel through [`Panels`], never by calling
//! into it. Every area talks to the server only through [`net::ServerMsg`] (in) and
//! [`net::Outbox`] (out), with the TypeScript JSON shapes (see `pa_proto`).

pub mod emoji;
mod emoji_table;
pub mod app;
#[cfg(not(target_arch = "wasm32"))]
pub mod audio;
#[cfg(not(target_arch = "wasm32"))]
pub mod dialog_parent;
pub mod http;
pub mod kit;
pub mod net;
pub mod server_io;
pub mod settings;
pub mod sound;
pub mod widgets;

use std::collections::HashSet;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

pub use bevy_egui::egui;

/// Where the server lives, resolved once at startup. One port: HTTP at `http`, the game socket
/// at `<http>/ws`.
#[derive(Resource, Clone, Debug)]
pub struct Endpoints {
    /// Base URL for HTTP, without a trailing slash.
    pub http: String,
    /// The lightyear WebSocket URL.
    pub ws: String,
}

impl Endpoints {
    pub fn from_base(http: String) -> Endpoints {
        let http = http.trim_end_matches('/').to_owned();
        let ws = if let Some(rest) = http.strip_prefix("https://") {
            format!("wss://{rest}/ws")
        } else {
            format!("ws://{}/ws", http.strip_prefix("http://").unwrap_or(&http))
        };
        Endpoints { http, ws }
    }

    /// The browser's server is the page's own origin (the desktop picks one on its boot screen).
    #[cfg(target_arch = "wasm32")]
    pub fn resolve() -> Endpoints {
        Endpoints::from_base(
            web_sys::window()
                .expect("window")
                .location()
                .origin()
                .unwrap_or_default(),
        )
    }
}

/// An asset path on the server (`assets/<path>`), fetched with our credentials.
pub fn asset(path: &str) -> String {
    format!("server://{}", path.trim_start_matches('/'))
}

/// Installs the kit, tracks UI focus, owns [`Panels`], [`settings::ViewerSettings`], the sound
/// effects and the app controls.
pub struct CorePlugin;

impl Plugin for CorePlugin {
    fn build(&self, app: &mut App) {
        #[cfg(not(target_arch = "wasm32"))]
        app.add_plugins((audio::AudioPlugin, dialog_parent::DialogParentPlugin));
        app.init_resource::<UiFocus>()
            .init_resource::<Panels>()
            .init_resource::<Docks>()
            .init_resource::<ProbeDocks>()
            .init_resource::<OverlayShift>()
            .init_resource::<settings::ViewerSettings>()
            .init_resource::<WorldClickClaim>()
            .init_resource::<MatrixUnread>()
            .init_resource::<app::AppPhase>()
            .add_message::<net::ServerMsg>()
            .add_message::<OpenMatrix>()
            .add_message::<ClaimedClick>()
            .add_plugins((sound::SoundPlugin, app::AppControlPlugin))
            .add_systems(PreUpdate, apply_settings.after(NetReceive))
            .add_systems(EguiPrimaryContextPass, (install_kit, track_focus).chain());
    }
}

/// The connection's receive systems (`PreUpdate`): everything that turns server traffic into
/// [`net::ServerMsg`]s and resources. Readers that must see this frame's messages in `PreUpdate`
/// order themselves after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetReceive;

/// Every `settingsLoaded` lands in the one [`settings::ViewerSettings`].
fn apply_settings(mut rx: MessageReader<net::ServerMsg>, mut s: ResMut<settings::ViewerSettings>) {
    for m in rx.read() {
        if m.ty == "settingsLoaded" {
            s.apply(&m.body);
        }
    }
}

/// "Open the Matrix chat" (`/matrix`, `/matrix @user:server`): the comms UI consumes it.
#[derive(Message, Clone, Debug, PartialEq, Eq)]
pub struct OpenMatrix {
    pub target: Option<String>,
}

/// Unread Matrix messages plus invitations over all rooms (MATRIX-04): the Matrix UI writes it,
/// the menu bar's ✉ button shows it as a badge.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixUnread(pub u32);

/// Who gets the next click on the world, if anyone. A UI area that needs a map position (the zone
/// panel's "Set arrival point") claims it with [`WorldClickClaim::claim`]; the world renderer then
/// does not act on that click itself (no walk, no selection) and hands it over as a
/// [`ClaimedClick`]. A pan (a press that moved) is not a click and keeps the claim.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct WorldClickClaim(Option<String>);

impl WorldClickClaim {
    pub fn claim(&mut self, by: &str) {
        self.0 = Some(by.to_owned());
    }
    pub fn release(&mut self, by: &str) {
        if self.0.as_deref() == Some(by) {
            self.0 = None;
        }
    }
    pub fn claimed_by(&self) -> Option<&str> {
        self.0.as_deref()
    }
    /// For the world renderer: take the claim for this click.
    pub fn take(&mut self) -> Option<String> {
        self.0.take()
    }
}

/// A world click handed to the area that claimed it: the tile and the world point (engine px).
#[derive(Message, Clone, Debug, PartialEq)]
pub struct ClaimedClick {
    pub by: String,
    pub col: i32,
    pub row: i32,
    pub world: Vec2,
}

/// Which panels are open, by id (`"settings"`, `"zones"`, `"admin"`, …). The ids are the
/// contract between areas: the area that draws a panel reads its flag; anyone may set it.
#[derive(Resource, Default, Debug, Clone)]
pub struct Panels {
    open: HashSet<String>,
}

impl Panels {
    pub fn is_open(&self, id: &str) -> bool {
        self.open.contains(id)
    }
    pub fn open(&mut self, id: &str) {
        self.open.insert(id.to_owned());
    }
    pub fn close(&mut self, id: &str) {
        self.open.remove(id);
    }
    /// Every open panel's id, sorted (the probe's `closeall` and its dump).
    pub fn open_ids(&self) -> Vec<String> {
        let mut v: Vec<String> = self.open.iter().cloned().collect();
        v.sort();
        v
    }
    pub fn toggle(&mut self, id: &str) {
        if !self.open.remove(id) {
            self.open.insert(id.to_owned());
        }
    }
    /// Keep a panel's flag in step with a `&mut bool` an egui window closes.
    pub fn set(&mut self, id: &str, open: bool) {
        if open { self.open(id) } else { self.close(id) }
    }
}

/// The width of the docked application windows (`--pa-dock-l` / `--pa-dock-r`,
/// `ui/dockWindow.ts`): Matrix on the left. The chrome that hugs a screen edge — the menu bar, the
/// HUD strip, the chat box, the online list, the meeting popup — sits inboard of them, so a docked
/// window never covers the bar that toggles it. Written by the window each frame (0 when closed).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct Docks {
    pub left: f32,
    pub right: f32,
}

/// A dock width the screenshot probe forces (`PIXEL_RS_PROBE`, step `docks`), so the bar can be
/// photographed squeezed without opening a docked window. Always `None` outside the probe.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct ProbeDocks(pub Option<Docks>);

/// How far the original places every DOM overlay (tooltip, name labels, kart prompt, chat bubbles)
/// from where the picture puts the same point, in screen px. The original anchors them with
/// `camera.midPoint`, which `centerOn` (the follow) sets to the UNCLAMPED target each frame and the
/// render pass only later clamps to the map. So while the camera is pinned (a map narrower than the
/// view, or the avatar near an edge) an overlay sits where an unpinned camera would have drawn it:
/// on uponu the avatar's tooltip hangs at the window's centre, 107.8 px left of the avatar. Written
/// by the camera (`pa-world-render`), read by whoever places a DOM-style overlay.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct OverlayShift(pub bevy::math::Vec2);

impl Docks {
    /// The part of `screen` the game has between the two docks (never empty). What covers the
    /// game and only the game — the loading overlay, the reconnect curtain — is laid over this and
    /// not over the whole window: Matrix and Mumble do not need the game server, so they stay
    /// usable while it is away (native/ 2e48e677).
    pub fn game_column(&self, screen: egui::Rect) -> egui::Rect {
        let left = (screen.left() + self.left.max(0.0)).min(screen.right() - 1.0);
        let right = (screen.right() - self.right.max(0.0)).max(left + 1.0);
        egui::Rect::from_min_max(egui::pos2(left, screen.top()), egui::pos2(right, screen.bottom()))
    }
}

#[cfg(test)]
mod docks_tests {
    use super::*;

    #[test]
    fn the_game_column_is_the_window_between_the_docks() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
        assert_eq!(Docks::default().game_column(screen), screen);
        let c = Docks {
            left: 400.0,
            right: 100.0,
        }
        .game_column(screen);
        assert_eq!((c.left(), c.right(), c.top(), c.bottom()), (400.0, 1100.0, 0.0, 800.0));
        // Docks wider than the window still leave a column of one pixel, never a negative one.
        let c = Docks {
            left: 1500.0,
            right: 900.0,
        }
        .game_column(screen);
        assert!(c.width() >= 1.0 && c.right() <= screen.right() + 1.0, "{c:?}");
    }
}

/// Whether the chrome holds the pointer or the keyboard this frame — the world's click and key
/// handling stays out while it does.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct UiFocus {
    pub pointer: bool,
    pub keyboard: bool,
}

/// True while the pointer is over a panel (or dragging one).
pub fn pointer_over_ui(focus: &UiFocus) -> bool {
    focus.pointer
}

fn install_kit(mut contexts: EguiContexts, mut done: Local<bool>) -> Result {
    if !*done {
        kit::install(contexts.ctx_mut()?);
        *done = true;
    }
    Ok(())
}

fn track_focus(mut contexts: EguiContexts, mut focus: ResMut<UiFocus>) -> Result {
    let ctx = contexts.ctx_mut()?;
    focus.pointer = ctx.is_pointer_over_egui() || ctx.egui_is_using_pointer();
    focus.keyboard = ctx.egui_wants_keyboard_input();
    Ok(())
}
