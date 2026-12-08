//! Loading overlay, reconnect and kicked curtains, version gate, tooltip, name labels, kart
//! prompt, chimes (ui.md §3.4b, §3.17-3.19; scene.md §3.12-3.16).
//!
//! Everything over the world is drawn on egui's background layer with `interactable(false)`, so
//! it never takes a click from the world; positions come from `Camera::world_to_viewport` of the
//! world point the TypeScript anchored to (world px, y down; Bevy y = -y).

use std::collections::HashMap;

use bevy::prelude::*;
use pa_client_core::UiFocus;
use pa_client_core::egui::{self, Align2, Color32, CornerRadius, FontId, Frame, Margin, RichText, Stroke, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::{Connection, ServerMsg, Viewer, ZoneData};
use pa_client_core::server_io::ServerAccess;
use pa_client_core::sound::{PlaySound, Sound};
use pa_proto::{Character, CharacterInfo, Kart, Pawn, PawnPos};

type BVec2 = bevy::math::Vec2;

use crate::http::{self, Pending, Req};
use crate::race_model::{HUMAN, character_label};
use crate::state::{Account, ViewerSettings};

/// The protocol this build speaks. The server's comes twice: in the connect token (the client
/// refuses to connect on a mismatch — [`Connection::Outdated`]) and as `viewerIdentity.protocol`.
pub const OWN_PROTOCOL: i64 = pa_proto::PROTOCOL_ID as i64;
/// `MAX_CONTEXT_TOKENS`.
pub const MAX_CONTEXT_TOKENS: f64 = 200_000.0;
/// `KART_BOARD_REACH_TILES * TILE`.
const KART_REACH_PX: f32 = 80.0;
const LOADING_DEADLINE: f64 = 15.0;
const FADE: f64 = 0.18;

pub struct OverlaysPlugin;

impl Plugin for OverlaysPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Loading>()
            .init_resource::<Curtain>()
            .init_resource::<VersionGate>()
            .add_systems(Update, (loading_progress, curtain_watch, version_messages, chimes))
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                (world_labels, draw_loading, draw_curtain, draw_version_gate).in_set(crate::PanelsDraw),
            );
    }
}

// ----------------------------------------------------------------------------------------------
// Loading overlay (§3.18).

/// `ui/loadingOverlay.ts`: a bar over the game until the zone's map and catalog are in.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct Loading {
    pub done: u32,
    pub total: u32,
    pub note: String,
    started: Option<f64>,
    finished_at: Option<f64>,
    seen: [bool; 3],
    /// PROBE-ONLY: the panel is kept as `probe_state` set it (no progress, no deadline).
    held: bool,
}

impl Default for Loading {
    fn default() -> Self {
        Loading {
            done: 0,
            total: 3,
            note: "connecting".into(),
            started: None,
            finished_at: None,
            seen: [false; 3],
            held: false,
        }
    }
}

impl Loading {
    /// `min(100, round(done / max(1, total) * 100))`.
    pub fn percent(&self) -> u32 {
        ((self.done as f64 / self.total.max(1) as f64 * 100.0).round() as u32).min(100)
    }
    /// PROBE-ONLY (`scripts/rust-ui-compare.sh`, step `loading <done>/<total> <note>`): the panel held at
    /// a state, as the original's is by an art fetch that never answers; `loading none` lets it go.
    pub fn probe_state(&mut self, spec: &str) {
        if spec.trim() == "none" {
            self.held = false;
            self.finished_at = Some(0.0);
            return;
        }
        let (counts, note) = spec.split_once(' ').unwrap_or((spec, ""));
        if let Some((d, t)) = counts.split_once('/') {
            self.done = d.parse().unwrap_or(0);
            self.total = t.parse().unwrap_or(1);
        }
        self.note = note.to_owned();
        self.finished_at = None;
        self.held = true;
    }
    pub fn advance(&mut self, label: &str) {
        self.done += 1;
        self.note = label.into();
    }
    /// Idempotent.
    pub fn finish(&mut self, now: f64) {
        if self.finished_at.is_none() {
            self.done = self.total;
            self.finished_at = Some(now);
        }
    }
    /// 1 while showing, fading to 0 over 0.18 s after `finish`; None once gone.
    pub fn alpha(&self, now: f64) -> Option<f32> {
        match self.finished_at {
            None => Some(1.0),
            Some(t) if now - t < FADE => Some((1.0 - (now - t) / FADE) as f32),
            _ => None,
        }
    }
}

fn loading_progress(
    time: Res<Time<Real>>,
    conn: Res<Connection>,
    zone: Res<ZoneData>,
    phase: Res<pa_client_core::app::AppPhase>,
    mut l: ResMut<Loading>,
) {
    // The deadline starts with the world, not while the desktop's sign-in screen is up.
    if l.held || l.finished_at.is_some() || *phase != pa_client_core::app::AppPhase::World {
        return;
    }
    let now = time.elapsed_secs_f64();
    // No world is coming: the version card says why.
    if matches!(*conn, Connection::Outdated(_)) {
        l.finish(now);
        return;
    }
    let started = *l.started.get_or_insert(now);
    let steps = [
        (*conn == Connection::Connected, "waiting for the world"),
        (zone.catalog.is_some(), "catalog"),
        (zone.layout.is_some(), "map"),
    ];
    for (i, (ready, label)) in steps.into_iter().enumerate() {
        if ready && !l.seen[i] {
            l.seen[i] = true;
            l.advance(label);
        }
    }
    if l.seen[1] && l.seen[2] {
        l.finish(now);
    } else if now - started > LOADING_DEADLINE {
        warn!("loading: the world did not arrive within {LOADING_DEADLINE} s; showing it as it is");
        l.finish(now);
    }
}

fn draw_loading(
    mut contexts: bevy_egui::EguiContexts,
    time: Res<Time<Real>>,
    l: Res<Loading>,
    docks: Res<pa_client_core::Docks>,
) -> Result {
    let now = time.elapsed_secs_f64();
    let Some(alpha) = l.alpha(now) else { return Ok(()) };
    let ctx = contexts.ctx_mut()?;
    // The game column, not the window: a docked Matrix stays usable while the world loads.
    let screen = docks.game_column(ctx.content_rect());
    egui::Area::new(egui::Id::new("pa-loading"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, Color32::from_rgb(0x17, 0x15, 0x14));
            ui.allocate_rect(screen, egui::Sense::click());
        });
    // `.pa-loading-box` (ui/loadingOverlay.ts): padding 1.1 / 1.25 / 1.25 rem, a 2 px border, at least
    // 18 rem of content and at most 28 rem; the title .95 rem with .04 em of letter spacing, the
    // track .7 rem + its border 0.8 rem under it, the note .8 rem 0.6 rem under that.
    let rem = tok::REM;
    let title_font = FontId::proportional(0.95 * rem);
    let note_font = FontId::proportional(0.8 * rem);
    let title = "Loading the world\u{2026}";
    let spacing = 0.04 * 0.95 * rem;
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::new("pa-loading-measure"),
    ));
    let title_w: f32 = title
        .chars()
        .map(|c| pa_client_core::emoji::text_width(&painter, &c.to_string(), &title_font, tok::TEXT) + spacing)
        .sum();
    let note_w = pa_client_core::emoji::text_width(&painter, &l.note, &note_font, tok::MUTED);
    let max_content = (28.0 * rem - 2.5 * rem - 4.0).min(screen.width() * 0.8 - 2.5 * rem - 4.0);
    // `min-width: 18rem` is the content box's.
    let content_w = title_w.max(note_w).max(18.0 * rem).min(max_content.max(18.0 * rem));
    let pad_x = 1.25 * rem + tok::BORDER_W;
    let size = Vec2::new(
        content_w + 2.0 * pad_x,
        1.1 * rem + 19.0 + 0.8 * rem + 18.0 + 0.6 * rem + 17.6 + 1.25 * rem + 2.0 * tok::BORDER_W,
    );
    let card = egui::Rect::from_center_size(screen.center(), size);
    egui::Area::new(egui::Id::new("pa-loading-box"))
        .order(egui::Order::Middle)
        .fixed_pos(card.min)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            let p = ui.painter().clone();
            p.add(
                kit::panel_frame()
                    .shadow
                    .as_shape(card, CornerRadius::same(tok::PANEL_RADIUS)),
            );
            p.rect(
                card,
                CornerRadius::same(tok::PANEL_RADIUS),
                tok::SURFACE,
                Stroke::new(tok::BORDER_W, tok::BORDER),
                egui::StrokeKind::Inside,
            );
            kit::paint_bevel(
                ui,
                card,
                tok::PANEL_BEVEL_TOP,
                tok::PANEL_BEVEL_BOTTOM,
                tok::PANEL_RADIUS,
            );
            ui.allocate_rect(card, egui::Sense::hover());
            let x0 = card.left() + pad_x;
            let y_title = card.top() + 1.1 * rem + tok::BORDER_W;
            let mut cx = x0;
            pa_client_core::emoji::record_text(&p, x0, y_title + 9.5, title, &title_font);
            for c in title.chars() {
                cx += pa_client_core::emoji::paint_text(&p, cx, y_title + 9.5, &c.to_string(), &title_font, tok::TEXT)
                    + spacing;
            }
            let track =
                egui::Rect::from_min_size(egui::pos2(x0, y_title + 19.0 + 0.8 * rem), Vec2::new(content_w, 18.0));
            p.rect(
                track,
                CornerRadius::same(6),
                tok::DEEP_INSET,
                Stroke::new(tok::BORDER_W, tok::BORDER),
                egui::StrokeKind::Inside,
            );
            // The fill, clipped by the track's rounded inside (overflow: hidden): a row at a time.
            let inner = track.shrink(tok::BORDER_W);
            let fill_w = (inner.width() * l.percent() as f32 / 100.0).round();
            let rad = 4.0_f32;
            for k in 0..inner.height() as i32 {
                let y = inner.top() + k as f32;
                let d = if (k as f32) < rad {
                    rad - k as f32 - 0.5
                } else if (k as f32) > inner.height() - rad {
                    k as f32 + 0.5 - (inner.height() - rad)
                } else {
                    0.0
                };
                let off = if d > 0.0 {
                    rad - (rad * rad - d * d).max(0.0).sqrt()
                } else {
                    0.0
                };
                let color = if k < 2 {
                    tok::PRIMARY_TOP
                } else if (k as f32) >= inner.height() - 2.0 {
                    tok::PRIMARY_BOTTOM
                } else {
                    tok::PRIMARY
                };
                let x1 = inner.left() + fill_w;
                if x1 - (inner.left() + off) > 0.0 {
                    p.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(inner.left() + off, y), egui::pos2(x1, y + 1.0)),
                        0,
                        color,
                    );
                }
            }
            let y_note = track.bottom() + 0.6 * rem;
            pa_client_core::emoji::paint_text(&p, x0, y_note + 8.8, &l.note, &note_font, tok::MUTED);
        });
    ctx.request_repaint();
    Ok(())
}

// ----------------------------------------------------------------------------------------------
// Reconnect and kicked curtains (§3.19).

#[derive(Resource, Default)]
pub struct Curtain {
    pub reconnecting: bool,
    pub kicked: bool,
    next_probe: f64,
    probe: Option<Pending>,
    reloading: bool,
    /// When the connection was first seen lost (the "Change server" way out appears 10 s later).
    lost_since: Option<f64>,
    /// PROBE-ONLY: the state was set by `probe_state` and nothing else touches it.
    held: bool,
}

impl Curtain {
    /// PROBE-ONLY (`scripts/rust-ui-compare.sh`, step `curtain lost|kicked|none`): a curtain without a
    /// connection to lose, and no health probe that would reload the app behind it.
    pub fn probe_state(&mut self, spec: &str) {
        *self = Curtain::default();
        match spec.trim() {
            "lost" => {
                self.reconnecting = true;
                self.held = true;
            }
            "kicked" => {
                self.kicked = true;
                self.held = true;
            }
            _ => {}
        }
    }
}

/// A lost connection whose reason names a kick is the Kicked card (close code 4100 in the TS).
pub fn is_kick(reason: &str) -> bool {
    reason.to_ascii_lowercase().contains("kick")
}

fn curtain_watch(
    time: Res<Time<Real>>,
    conn: Res<Connection>,
    access: Option<Res<ServerAccess>>,
    mut rx: MessageReader<ServerMsg>,
    mut c: ResMut<Curtain>,
) {
    let now = time.elapsed_secs_f64();
    for m in rx.read() {
        if m.ty == "kicked" {
            c.kicked = true;
        }
    }
    if c.held {
        return;
    }
    // An end the app chose (reload, sign-out) is not a loss: no curtain over it.
    if pa_client_core::app::is_leaving() {
        return;
    }
    if matches!(&*conn, Connection::Kicked(_)) {
        c.kicked = true;
    }
    if let Connection::Lost(reason) = &*conn {
        if is_kick(reason) {
            c.kicked = true;
        } else if !c.reconnecting && !c.kicked {
            c.reconnecting = true;
            c.lost_since = Some(now);
            // First probe after 1.5 s, then every 2 s.
            c.next_probe = now + 1.5;
        }
    }
    if c.kicked || !c.reconnecting || c.reloading {
        return;
    }
    if let Some(r) = http::take(&mut c.probe)
        && r.is_ok_and(|r| r.ok())
    {
        c.reloading = true;
        http::reload_app();
        return;
    }
    if c.probe.is_none() && now >= c.next_probe {
        c.next_probe = now + 2.0;
        if let Some(a) = access {
            c.probe = Some(http::spawn(&a, Req::get("/health")));
        }
    }
}

fn draw_curtain(
    mut contexts: bevy_egui::EguiContexts,
    time: Res<Time<Real>>,
    mut c: ResMut<Curtain>,
    docks: Res<pa_client_core::Docks>,
    mut control: MessageWriter<pa_client_core::app::AppControl>,
) -> Result {
    if !c.reconnecting && !c.kicked {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let now = time.elapsed_secs_f64();
    // The game column, not the window: Matrix (docked left) does not depend on the game server and
    // stays usable while the curtain is up; it used to take every click meant for it.
    let screen = docks.game_column(ctx.content_rect());
    let alpha = if c.kicked { 230 } else { 209 };
    let mut reload = false;
    let mut change_server = false;
    let rem = tok::REM;
    // Over the world and everything drawn before it, but under the top bar (`html.pa-curtain` raises the
    // bar and its menus above the curtain: opening Matrix or Mumble is what one wants while the world
    // is away) — the bar's layer is moved back on top below.
    egui::Area::new(egui::Id::new("pa-curtain"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(&ctx, |ui| {
            ui.painter().rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(10, 12, 18, alpha),
            );
            ui.allocate_rect(screen, egui::Sense::click());
            if !c.kicked {
                ui.painter().text(
                    screen.center(),
                    Align2::CENTER_CENTER,
                    "Connection lost \u{2014} reconnecting\u{2026}",
                    FontId::proportional(1.1 * rem),
                    Color32::from_rgb(0xf4, 0xf2, 0xee),
                );
                // The desktop remembers its server; one that is gone for good must not leave the
                // app waiting forever with no way to pick another — so after a while, and not at
                // once, because the original shows the line alone and a restart is over in seconds.
                let waited = c.lost_since.is_some_and(|t| now - t > 10.0);
                if !BROWSER && waited {
                    let at = screen.center() + Vec2::new(0.0, 2.2 * rem);
                    let r = egui::Rect::from_center_size(at, Vec2::new(10.0 * rem, 2.0 * rem));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                        ui.vertical_centered(|ui| {
                            if kit::button(ui, "Change server", Tone::Plain).clicked() {
                                change_server = true;
                            }
                        });
                    });
                }
            }
        });
    if c.kicked {
        // `.pa-panel` as a centred card (position: static, width: min(24rem, 94vw)): the head with
        // its h4, the 2 px rule, then the body: the message on a 1.45 line, the Reload button 0.85
        // rem under it, right-aligned.
        let w = (24.0 * rem).min(screen.width() * 0.94) + 2.0 * tok::BORDER_W;
        let inner_w = w - 2.0 * tok::BORDER_W;
        let side = 0.9 * rem;
        let msg_font = FontId::proportional(0.95 * rem);
        let lines = kit::wrap_words(
            &ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::new("pa-kicked-measure"),
            )),
            "An admin kicked you out of the world. Reload to rejoin.",
            &msg_font,
            inner_w - 2.0 * side,
        );
        let msg_h = lines.len() as f32 * 0.95 * rem * 1.45;
        let head_h = 0.75 * rem + 26.0 + 0.65 * rem;
        let foot_h = 37.0;
        let body_h = 0.85 * rem + msg_h + 0.85 * rem + foot_h + 1.0 * rem;
        let h = tok::BORDER_W * 2.0 + head_h + tok::BORDER_W + body_h;
        let card = egui::Rect::from_center_size(screen.center(), Vec2::new(w, h));
        egui::Area::new(egui::Id::new("pa-kicked-card"))
            .order(egui::Order::Middle)
            .fixed_pos(card.min)
            .show(&ctx, |ui| {
                ui.allocate_rect(card, egui::Sense::hover());
                let p = ui.painter().clone();
                p.add(
                    kit::panel_frame()
                        .shadow
                        .as_shape(card, CornerRadius::same(tok::PANEL_RADIUS)),
                );
                p.rect(
                    card,
                    CornerRadius::same(tok::PANEL_RADIUS),
                    tok::SURFACE,
                    Stroke::new(tok::BORDER_W, tok::BORDER),
                    egui::StrokeKind::Inside,
                );
                kit::paint_bevel(
                    ui,
                    card,
                    tok::PANEL_BEVEL_TOP,
                    tok::PANEL_BEVEL_BOTTOM,
                    tok::PANEL_RADIUS,
                );
                let x0 = card.left() + tok::BORDER_W;
                let y0 = card.top() + tok::BORDER_W;
                {
            // Weight 600 of the one face the page has: Chromium thickens the stems by a pixel both ways.
            let f = FontId::proportional(1.3 * rem);
            for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                pa_client_core::emoji::paint_text(&p, x0 + 0.85 * rem - 1.0 + dx, y0 + 0.75 * rem + 13.0 - 1.0 + dy, "Kicked", &f, tok::TEXT_BRIGHT);
            }
        }
                p.hline(
                    x0..=x0 + inner_w,
                    y0 + head_h - 0.5,
                    Stroke::new(1.0, Color32::from_rgb(0x2c, 0x2a, 0x28)),
                );
                p.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(x0, y0 + head_h), Vec2::new(inner_w, tok::BORDER_W)),
                    0,
                    tok::BORDER,
                );
                let body_top = y0 + head_h + tok::BORDER_W;
                for (i, l) in lines.iter().enumerate() {
                    let lh = 0.95 * rem * 1.45;
                    pa_client_core::emoji::paint_text(
                        &p,
                        x0 + side,
                        body_top + 0.85 * rem + i as f32 * lh + lh / 2.0,
                        l,
                        &msg_font,
                        tok::MUTED,
                    );
                }
                // `.pa-b.primary` at 0.85 rem: padding .4 / .7 rem, a 2 px border; focused (`reload.focus()`).
                let bsize = kit::pa_b_size(&p, "Reload");
                let top = body_top + 0.85 * rem + msg_h + 0.85 * rem;
                let rect = egui::Rect::from_min_size(egui::pos2(x0 + inner_w - side - bsize.x, top), bsize);
                let r = ui.interact(
                    rect,
                    egui::Id::new("pa-kicked-reload"),
                    if c.reloading {
                        egui::Sense::hover()
                    } else {
                        egui::Sense::click()
                    },
                );
                let look = kit::Look {
                    size: 0.85 * rem,
                    radius: 7,
                    ..kit::Look::SMALL
                };
                // Chromium's focus ring: the border near-black, 1 px white just outside it.
                kit::button_at_look(ui, rect, "Reload", look, Tone::Primary);
                p.rect_stroke(
                    rect,
                    CornerRadius::same(7),
                    Stroke::new(tok::BORDER_W, Color32::from_rgb(16, 16, 16)),
                    egui::StrokeKind::Inside,
                );
                p.rect_stroke(
                    rect.expand(1.0),
                    CornerRadius::same(8),
                    Stroke::new(1.0, Color32::WHITE),
                    egui::StrokeKind::Inside,
                );
                if r.clicked()
                    || (ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space))
                        && !c.reloading)
                {
                    reload = true;
                }
            });
    }
    ctx.move_to_top(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::new("pa-social/menubar"),
    ));
    if reload {
        c.reloading = true;
        http::reload_app();
    }
    if change_server {
        control.write(pa_client_core::app::AppControl::ChangeServer);
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------
// Version gate (§3.4b).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Behind,
    Ahead,
    Unknown,
}

#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct VersionGate {
    /// The reason, once raised (later calls are ignored while one is set).
    pub reason: Option<String>,
    pub standing: Option<Standing>,
    /// The client refused to connect (the token named another protocol): there is no world under
    /// the gate, so it is a card over the game column rather than only a chip.
    pub blocking: bool,
}

impl VersionGate {
    /// `checkProtocol`: silent when the numbers agree or the server sent none.
    pub fn check(&mut self, server: Option<i64>, own: i64, version: &str, browser: bool) {
        let Some(s) = server else { return };
        if s == own || self.reason.is_some() {
            return;
        }
        let mut reason = format!("protocol: server {s}, this build {own}");
        if !version.is_empty() {
            reason.push_str(&format!(" \u{b7} server {version}"));
        }
        self.reason = Some(reason);
        self.standing = Some(if s > own || browser {
            Standing::Behind
        } else {
            Standing::Ahead
        });
    }

    /// `reportStateMismatch`.
    pub fn report_state_mismatch(&mut self, what: &str) {
        if self.reason.is_none() {
            self.reason = Some(format!("undecodable state: {what}"));
            self.standing = Some(Standing::Unknown);
        }
    }

    /// (label, tooltip) of the chip.
    pub fn chip(&self, browser: bool) -> Option<(String, String)> {
        let detail = self.reason.as_deref()?;
        if browser {
            return Some((
                "Update".into(),
                format!(
                    "This tab is running a different build than the server ({detail}), usually a cached one. Click to reload."
                ),
            ));
        }
        if self.standing == Some(Standing::Ahead) {
            return Some((
                "Server old".into(),
                format!(
                    "The server is running an older protocol than this app ({detail}). Characters and furniture may be drawn wrongly. This app is already the newer build \u{2014} the server is what needs updating, so there is nothing to install here."
                ),
            ));
        }
        Some((
            "New version".into(),
            format!(
                "A new version of Pixel Agents is available: this app and the server speak different protocol versions ({detail}). Click to open the download page."
            ),
        ))
    }
}

const BROWSER: bool = cfg!(target_arch = "wasm32");

fn version_messages(mut rx: MessageReader<ServerMsg>, conn: Res<Connection>, mut gate: ResMut<VersionGate>) {
    if let Connection::Outdated(p) = *conn
        && !gate.blocking
    {
        gate.blocking = true;
        gate.check(Some(p), OWN_PROTOCOL, "", BROWSER);
    }
    for m in rx.read() {
        if m.ty == "viewerIdentity" {
            // Exact: the Rust protocol id does not survive a trip through f64.
            let p = m
                .body
                .get("protocol")
                .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)));
            gate.check(p, OWN_PROTOCOL, m.str("version"), BROWSER);
        }
    }
}

/// What the card over the game column says when the client refused to connect: (title, text).
pub fn version_card(gate: &VersionGate, browser: bool) -> Option<(&'static str, String)> {
    if !gate.blocking {
        return None;
    }
    let detail = gate.reason.as_deref()?;
    Some(if browser {
        (
            "Reload needed",
            format!("This tab is running a different build than the server ({detail}), usually a cached one."),
        )
    } else if gate.standing == Some(Standing::Ahead) {
        (
            "The server is older",
            format!(
                "This app speaks a newer protocol than the server ({detail}), so it cannot join. The server needs updating \u{2014} or connect to another one."
            ),
        )
    } else {
        (
            "A new version is available",
            format!(
                "The server speaks a different protocol than this app ({detail}, app {}), so it cannot join. Download the new version from the release page and install it over this one.",
                pa_client_core::app::BUILD_VERSION
            ),
        )
    })
}

fn draw_version_gate(
    mut contexts: bevy_egui::EguiContexts,
    gate: Res<VersionGate>,
    docks: Res<pa_client_core::Docks>,
    mut control: MessageWriter<pa_client_core::app::AppControl>,
) -> Result {
    let Some((label, tip)) = gate.chip(BROWSER) else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?.clone();
    let mut download = false;
    let mut change_server = false;
    if let Some((title, text)) = version_card(&gate, BROWSER) {
        let screen = docks.game_column(ctx.content_rect());
        egui::Area::new(egui::Id::new("pa-version-card"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(&ctx, |ui| {
                ui.painter().rect_filled(
                    screen,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(10, 12, 18, 230),
                );
                ui.allocate_rect(screen, egui::Sense::click());
                let w = (26.0 * tok::REM).min(screen.width() * 0.94);
                let rect = egui::Rect::from_center_size(screen.center(), Vec2::new(w, 9.0 * tok::REM));
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    kit::panel_frame().show(ui, |ui| {
                        ui.set_width(w);
                        Frame::new().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                            ui.label(RichText::new(title).size(16.0).color(tok::TEXT_BRIGHT));
                        });
                        Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.label(RichText::new(text).size(0.95 * tok::REM).color(tok::MUTED));
                            ui.add_space(12.0);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let primary = if BROWSER {
                                    Some("Reload")
                                } else if gate.standing == Some(Standing::Ahead) {
                                    None
                                } else {
                                    Some("Open the release page")
                                };
                                if let Some(p) = primary
                                    && kit::button(ui, p, Tone::Primary).clicked()
                                {
                                    download = true;
                                }
                                if !BROWSER && kit::button(ui, "Change server", Tone::Plain).clicked() {
                                    change_server = true;
                                }
                            });
                        });
                    });
                });
            });
    }
    let screen = ctx.content_rect();
    let mut clicked = false;
    egui::Area::new(egui::Id::new("pa-update"))
        .order(egui::Order::Foreground)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(egui::pos2(screen.right() - 8.0, screen.top() + 8.0))
        .show(&ctx, |ui| {
            if kit::button(ui, format!("\u{2b06} {label}"), Tone::Primary)
                .on_hover_text(tip)
                .clicked()
            {
                clicked = true;
            }
        });
    if clicked || download {
        if BROWSER {
            http::reload_app();
        } else if gate.standing != Some(Standing::Ahead) {
            // No self-updater for the native build (decided with the owner): the release page.
            ctx.open_url(egui::OpenUrl::new_tab(pa_client_core::app::RELEASE_PAGE));
        }
    }
    if change_server {
        control.write(pa_client_core::app::AppControl::ChangeServer);
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------
// Tooltip, name labels, kart prompt (scene.md §3.12-3.16).

/// The tooltip's activity line for a non-HUMAN pawn.
pub fn activity_line(bubble: &str, activity: &str, active: bool, subagent: bool) -> String {
    if bubble == "permission" {
        "Needs approval".into()
    } else if !activity.is_empty() {
        activity.into()
    } else if active {
        "Working\u{2026}".into()
    } else if subagent {
        "Subtask".into()
    } else {
        "Idle".into()
    }
}

/// `WORK_STATUS_ICON` / `WORK_STATUS_LABEL`.
pub fn work_status(s: &str) -> Option<(&'static str, &'static str)> {
    Some(match s {
        "working" => ("\u{1f7e2}", "Working"),
        "break" => ("\u{23f8}", "On a break"),
        "homeoffice" => ("\u{1f3e0}", "Home office"),
        "trip" => ("\u{2708}", "Business trip"),
        "away" => ("\u{1f534}", "Off the clock"),
        _ => return None,
    })
}

/// The fuel bar's colour for `ratio` of `MAX_CONTEXT_TOKENS`.
pub fn fuel_colour(ratio: f64) -> Color32 {
    if ratio >= 0.95 {
        Color32::from_rgb(0xff, 0x22, 0x22)
    } else if ratio >= 0.8 {
        Color32::from_rgb(0xff, 0x88, 0x00)
    } else if ratio >= 0.6 {
        Color32::from_rgb(0xff, 0xcc, 0x00)
    } else {
        Color32::from_rgb(0x44, 0xcc, 0x44)
    }
}

const FRAME_W: f32 = 16.0;
const FRAME_H: f32 = 32.0;

/// The front-most character under a world point (scene.md 3.13): `x` within half a frame,
/// `y` within the top 24/32 of it above the feet; greatest `cy` wins, ties keep the first.
pub fn hit_test(point: BVec2, chars: impl Iterator<Item = (Entity, BVec2, bool)>) -> Option<Entity> {
    let mut best: Option<(Entity, f32)> = None;
    for (e, pos, typing) in chars {
        let cy = pos.y + if typing { 6.0 } else { 0.0 };
        let hit_h = 24.0 * FRAME_H / 32.0;
        if (point.x - pos.x).abs() <= FRAME_W / 2.0
            && point.y >= cy - hit_h
            && point.y <= cy
            && best.is_none_or(|(_, b)| cy > b)
        {
            best = Some((e, cy));
        }
    }
    best.map(|(e, _)| e)
}

#[allow(clippy::too_many_arguments)]
fn world_labels(
    mut contexts: bevy_egui::EguiContexts,
    windows: Query<&Window>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    chars: Query<(Entity, &Pawn, &PawnPos, &Character, &CharacterInfo)>,
    karts: Query<(&Kart, &PawnPos)>,
    viewer: Res<Viewer>,
    settings: Res<ViewerSettings>,
    focus: Res<UiFocus>,
    loading: Res<Loading>,
    shift: Res<pa_client_core::OverlayShift>,
) -> Result {
    if loading.finished_at.is_none() {
        return Ok(());
    }
    let Ok((camera, cam_t)) = cam.single() else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?.clone();
    let to_screen = |x: f32, y: f32| {
        camera
            .world_to_viewport(cam_t, Vec3::new(x, -y, 0.0))
            .ok()
            .map(|v| egui::pos2((v.x + shift.0.x).round(), (v.y + shift.0.y).round()))
    };
    let label_area = |id: egui::Id, at: egui::Pos2, add: &mut dyn FnMut(&mut egui::Ui)| {
        egui::Area::new(id)
            .order(egui::Order::Background)
            .interactable(false)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(at)
            .show(&ctx, |ui| add(ui));
    };

    // Name labels: HUMAN pawns only, only with "Show player names".
    if settings.always_show_labels {
        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Background,
            egui::Id::new("pa-name-labels"),
        ));
        for (e, pawn, pos, ch, info) in &chars {
            if pawn.controller != HUMAN {
                continue;
            }
            let name = character_label(pawn.controller, &info.folder_name, &info.agent_name);
            if name.is_empty() {
                continue;
            }
            let sit = if pawn.state == "type" { 6.0 } else { 0.0 };
            if let Some(at) = to_screen(pos.0.x, pos.0.y + sit - 20.0 * FRAME_H / 32.0) {
                let font = FontId::proportional(0.9 * tok::REM);
                for d in [Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)] {
                    p.text(at + d, Align2::CENTER_BOTTOM, &name, font.clone(), Color32::BLACK);
                }
                p.text(
                    at,
                    Align2::CENTER_BOTTOM,
                    &name,
                    font,
                    Color32::from_rgb(0xef, 0xee, 0xea),
                );
                let _ = (e, ch);
            }
        }
    }

    // Tooltip for the hovered character.
    let hovered = (!focus.pointer)
        .then(|| windows.single().ok()?.cursor_position())
        .flatten()
        .and_then(|c| camera.viewport_to_world_2d(cam_t, c).ok())
        .and_then(|w| {
            hit_test(
                BVec2::new(w.x, -w.y),
                chars.iter().map(|(e, p, pos, _, _)| (e, pos.0, p.state == "type")),
            )
        });
    if let Some((_, pawn, pos, ch, info)) = hovered.and_then(|e| chars.get(e).ok()) {
        let sit = if pawn.state == "type" { 6.0 } else { 0.0 };
        if let Some(at) = to_screen(pos.0.x, pos.0.y + sit - 32.0 * FRAME_H / 32.0) {
            let human = pawn.controller == HUMAN;
            let mut name = character_label(pawn.controller, &info.folder_name, &info.agent_name);
            if name.is_empty() {
                name = if human {
                    "Player".into()
                } else {
                    format!("agent {}", pawn.id)
                };
            }
            let act = (!human).then(|| activity_line(&ch.bubble, &info.activity, ch.is_active, info.is_subagent));
            let dot = if ch.bubble == "permission" {
                Some(Color32::from_rgb(0xff, 0xcc, 0x00))
            } else if ch.is_active {
                Some(Color32::from_rgb(0x4c, 0xaf, 0x3f))
            } else {
                None
            };
            let tokens = info.input_tokens as f64 + info.output_tokens as f64;
            label_area(egui::Id::new("pa-tooltip"), at, &mut |ui| {
                let slot = ui.painter().add(egui::Shape::Noop);
                let tip = Frame::new()
                    .inner_margin(Margin {
                        left: (0.7 * tok::REM) as i8 + 2,
                        right: (0.7 * tok::REM) as i8 + 2,
                        // the browser's text sits a pixel lower in this row than egui's
                        top: (0.4 * tok::REM) as i8 + 3,
                        bottom: (0.4 * tok::REM) as i8 + 1,
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.45 * tok::REM, 0.0);
                        // `.name`: 0.9 rem at line-height 1.15.
                        ui.set_min_height(0.9 * tok::REM * 1.15);
                        ui.horizontal(|ui| {
                            if let Some(c) = dot {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(0.65 * tok::REM), egui::Sense::hover());
                                ui.painter().circle_filled(r.center(), 0.325 * tok::REM, c);
                            }
                            ui.vertical(|ui| {
                                if let Some(a) = &act {
                                    ui.label(RichText::new(a).size(1.2 * tok::REM).color(tok::TEXT));
                                }
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&name).size(0.9 * tok::REM).color(tok::MUTED));
                                    if let Some((glyph, _)) = work_status(&ch.work_status) {
                                        ui.label(glyph);
                                    }
                                });
                                if !ch.voice_channel.is_empty() {
                                    ui.label(
                                        RichText::new(format!("\u{1f3a7} {}", ch.voice_channel))
                                            .size(0.85 * tok::REM)
                                            .color(tok::DIM),
                                    );
                                }
                                if tokens > 0.0 {
                                    let ratio = tokens / MAX_CONTEXT_TOKENS;
                                    let (r, _) = ui.allocate_exact_size(
                                        Vec2::new(3.25 * tok::REM, 0.32 * tok::REM),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(r, CornerRadius::same(2), tok::DEEP_INSET);
                                    let mut f = r;
                                    f.set_width(r.width() * ratio.min(1.0) as f32);
                                    ui.painter().rect_filled(f, CornerRadius::same(2), fuel_colour(ratio));
                                }
                            });
                        });
                    });
                // The box, as the browser rasterises it: see `fractional_tip`.
                ui.painter().set(slot, fractional_tip(egui::Rect::from_min_size(
                    at - Vec2::new(tip.response.rect.width() / 2.0, tip.response.rect.height()),
                    tip.response.rect.size(),
                )));
            });
        }
    }

    // Kart prompt: the nearest free kart within reach, while on foot.
    let me = viewer.player_id;
    let driving = me.is_some_and(|id| karts.iter().any(|(k, _)| k.driver_id == id));
    let my_pos = me.and_then(|id| chars.iter().find(|(_, p, ..)| p.id == id).map(|(_, _, pos, ..)| pos.0));
    if let (false, Some(mp)) = (driving, my_pos) {
        let mut best: Option<(BVec2, f32)> = None;
        for (k, pos) in &karts {
            if k.driver_id != 0 {
                continue;
            }
            let d = pos.0.distance(mp);
            if d <= KART_REACH_PX && best.is_none_or(|(_, b)| d <= b) {
                best = Some((pos.0, d));
            }
        }
        if let Some((kp, _)) = best
            && let Some(at) = to_screen(kp.x, kp.y - 16.0)
        {
            label_area(egui::Id::new("pa-kart-prompt"), at, &mut |ui| {
                // `padding: .1rem .35rem` + a 2 px border, laid out here and painted by
                // `fractional_box`: the page centres it with `translate(-50%,-100%)` at a rounded
                // point, so its left and right edges fall between pixels (measured on the
                // raceway: 768.74 and 831.79 for a centre of 800).
                let slot = ui.painter().add(egui::Shape::Noop);
                let prompt = Frame::new()
                    .inner_margin(Margin {
                        left: 8,
                        right: 7,
                        top: 4,
                        bottom: 4,
                    })
                    .show(ui, |ui| {
                        ui.label(RichText::new("E \u{2014} get in").size(0.8 * tok::REM).color(tok::TEXT))
                    });
                let rect = prompt.response.rect;
                // The browser's advance of this text plus its padding and border: 63.05 px.
                let w = KART_PROMPT_W;
                let left = at.x.round() + 0.27 - w / 2.0;
                ui.painter().set(
                    slot,
                    fractional_box(
                        left,
                        rect.min.y.round(),
                        left + w,
                        rect.max.y.round(),
                        0.35 * tok::REM,
                        false,
                    ),
                );
            });
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------
// Chimes (UI-67).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChimeKind {
    /// An agent finished (`bubble` → `waiting`).
    Done,
    /// An agent asks for permission.
    Permission,
}

/// Which chime a bubble change rings, for an agent of ours.
pub fn chime_for(prev: Option<&str>, now: &str) -> Option<ChimeKind> {
    if prev == Some(now) {
        return None;
    }
    match now {
        "waiting" => Some(ChimeKind::Done),
        "permission" => Some(ChimeKind::Permission),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn chimes(
    chars: Query<(Entity, &Pawn, &Character, &CharacterInfo), Changed<Character>>,
    mut prev: Local<HashMap<Entity, String>>,
    mut removed: RemovedComponents<Character>,
    viewer: Res<Viewer>,
    settings: Res<ViewerSettings>,
    account: Res<Account>,
    mut out: MessageWriter<PlaySound>,
) {
    for e in removed.read() {
        prev.remove(&e);
    }
    let _ = &account;
    for (e, pawn, ch, info) in &chars {
        let before = prev.insert(e, ch.bubble.clone());
        // The first sight of a pawn is not a change.
        let Some(before) = before else { continue };
        let ours =
            viewer.username.is_empty() || info.folder_name == viewer.username || info.folder_name == viewer.user_id;
        if pawn.controller == HUMAN || !ours || !settings.sound_on {
            continue;
        }
        // Core's sound module plays it, gated by the account's sound setting and volume.
        if let Some(kind) = chime_for(Some(&before), &ch.bubble) {
            out.write(PlaySound(match kind {
                ChimeKind::Done => Sound::Done,
                ChimeKind::Permission => Sound::Permission,
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_progress_and_fade() {
        let mut l = Loading::default();
        assert_eq!(l.percent(), 0);
        l.advance("catalog");
        assert_eq!(l.percent(), 33);
        l.finish(10.0);
        l.finish(11.0);
        assert_eq!(l.percent(), 100);
        assert_eq!(l.alpha(10.0), Some(1.0));
        assert!(l.alpha(10.09).unwrap() < 0.6);
        assert_eq!(l.alpha(10.2), None);
    }

    #[test]
    fn version_gate_rules() {
        let mut g = VersionGate::default();
        g.check(None, 31, "", false);
        g.check(Some(31), 31, "", false);
        assert!(g.chip(false).is_none());
        g.check(Some(30), 31, "1.2", false);
        assert_eq!(
            g.reason.as_deref(),
            Some("protocol: server 30, this build 31 \u{b7} server 1.2")
        );
        assert_eq!(g.chip(false).unwrap().0, "Server old");
        g.check(Some(40), 31, "", false);
        assert_eq!(
            g.standing,
            Some(Standing::Ahead),
            "later calls are ignored while a reason is set"
        );
        let mut b = VersionGate::default();
        b.check(Some(30), 31, "", true);
        assert_eq!(b.standing, Some(Standing::Behind), "a browser is always behind");
        let mut u = VersionGate::default();
        u.report_state_mismatch("kart");
        assert_eq!(u.chip(false).unwrap().0, "New version");
        assert!(
            version_card(&u, false).is_none(),
            "a mismatch inside the world is only a chip"
        );
        let mut n = VersionGate {
            blocking: true,
            ..default()
        };
        n.check(Some(40), 31, "", false);
        assert_eq!(version_card(&n, false).unwrap().0, "A new version is available");
        assert_eq!(version_card(&n, true).unwrap().0, "Reload needed");
        let mut o = VersionGate {
            blocking: true,
            ..default()
        };
        o.check(Some(30), 31, "", false);
        assert_eq!(version_card(&o, false).unwrap().0, "The server is older");
    }

    #[test]
    fn tooltip_texts() {
        assert_eq!(activity_line("permission", "Reading", true, false), "Needs approval");
        assert_eq!(activity_line("", "Reading", true, false), "Reading");
        assert_eq!(activity_line("", "", true, false), "Working\u{2026}");
        assert_eq!(activity_line("", "", false, true), "Subtask");
        assert_eq!(activity_line("", "", false, false), "Idle");
        assert_eq!(fuel_colour(0.96), Color32::from_rgb(0xff, 0x22, 0x22));
        assert_eq!(fuel_colour(0.1), Color32::from_rgb(0x44, 0xcc, 0x44));
        assert_eq!(work_status("trip"), Some(("\u{2708}", "Business trip")));
        assert_eq!(work_status(""), None);
    }

    #[test]
    fn hit_test_prefers_the_front_most() {
        let a = Entity::from_raw_u32(1).unwrap();
        let b = Entity::from_raw_u32(2).unwrap();
        let hit = hit_test(
            BVec2::new(10.0, 90.0),
            [(a, BVec2::new(10.0, 100.0), false), (b, BVec2::new(12.0, 104.0), false)].into_iter(),
        );
        assert_eq!(hit, Some(b));
        assert_eq!(
            hit_test(
                BVec2::new(10.0, 60.0),
                [(a, BVec2::new(10.0, 100.0), false)].into_iter()
            ),
            None
        );
        assert_eq!(
            hit_test(
                BVec2::new(10.0, 105.0),
                [(a, BVec2::new(10.0, 100.0), true)].into_iter()
            ),
            Some(a),
            "typing sits 6 px lower"
        );
    }

    #[test]
    fn chime_transitions() {
        assert_eq!(chime_for(Some(""), "waiting"), Some(ChimeKind::Done));
        assert_eq!(chime_for(Some("waiting"), "waiting"), None);
        assert_eq!(chime_for(Some("waiting"), "permission"), Some(ChimeKind::Permission));
        assert_eq!(chime_for(Some("permission"), ""), None);
        assert!(is_kick("Kicked by an admin"));
    }
}

/// The tooltip's box (`.pa-tip .row`: 2 px border, surface, bevel `inset 0 2px 0 / 0 -3px 0`, a hard
/// `0 2px 0 rgba(0,0,0,.4)` drop), painted at the FRACTIONAL offset the original puts it at.
/// The page positions it with `translate(-50%,-100%)`, so the box keeps its pixel-snapped size and
/// is shifted by the fraction of its position; every edge row and column is then a blend. The kit's
/// rects are crisp (and egui snaps an area to whole pixels, so `rect` is rebuilt from the anchor
/// by the caller: `translate(-50%,-100%)`), so this one box is rasterised here, four samples per axis per pixel
/// (a quarter or a sixteenth of a pixel is exact), and painted as one mesh of 1 px quads.
/// Width of the kart prompt's box in the original (`E \u{2014} get in` at .8 rem, padding, border).
const KART_PROMPT_W: f32 = 63.05;

fn fractional_tip(rect: egui::Rect) -> egui::Shape {
    // The compositor places the layer on a quarter of a pixel (measured: .3125 reads as .25).
    let q = |v: f32| (v * 4.0).floor() / 4.0;
    let (bx, by) = (q(rect.min.x), q(rect.min.y));
    let x0 = bx.round();
    let y0 = by.round();
    let w = rect.max.x.round() - x0;
    let h = rect.max.y.round() - y0;
    fractional_box(bx, by, bx + w, by + h, tok::BUTTON_RADIUS as f32, true)
}

/// Rasterise a bordered box with edges at fractional pixel positions (`l..rr`, `t..b`). With
/// `chrome` it also carries the bevel and the drop of `.pa-tip .row`; without, just border and fill.
fn fractional_box(l: f32, t: f32, rr: f32, b: f32, r: f32, chrome: bool) -> egui::Shape {
    const N: usize = 4;
    let (x0, y0, w, h) = (l.floor(), t.floor(), (rr - l.floor()).ceil(), (b - t.floor()).ceil());
    let bw = tok::BORDER_W;
    // Is the point inside the rounded rectangle (left, top, right, bottom, radius)?
    let inside = |l: f32, t: f32, rr: f32, b: f32, rad: f32, px: f32, py: f32| -> bool {
        if px < l || px >= rr || py < t || py >= b {
            return false;
        }
        let cx = px.clamp(l + rad, rr - rad);
        let cy = py.clamp(t + rad, b - rad);
        (px - cx).powi(2) + (py - cy).powi(2) <= rad * rad
    };
    let c = |c: Color32| [c.r() as f32, c.g() as f32, c.b() as f32];
    let (surface, border, top, bottom) = (c(tok::SURFACE), c(tok::BORDER), c(tok::BEVEL_TOP), c(tok::BEVEL_BOTTOM));
    let (il, it, ir, ib, ir_rad) = (l + bw, t + bw, rr - bw, b - bw, (r - bw).max(0.0));
    let mut mesh = egui::epaint::Mesh::default();
    for py in y0 as i32 - 1..(y0 + h) as i32 + 4 {
        for px in x0 as i32 - 1..(x0 + w) as i32 + 2 {
            // Skia clips the inset shadow to the padding box and anti-aliases the shadow shape
            // too, so on an edge row the bevel's weight is the product of the two coverages.
            let mut acc = [0.0f32; 4]; // premultiplied base (bevel samples count as surface)
            let (mut n_pad, mut n_top, mut n_bottom) = (0.0f32, 0.0f32, 0.0f32);
            for sy in 0..N {
                for sx in 0..N {
                    let x = px as f32 + (sx as f32 + 0.5) / N as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / N as f32;
                    let (rgb, a) = if inside(l, t, rr, b, r, x, y) {
                        if !inside(il, it, ir, ib, ir_rad, x, y) {
                            (border, 1.0)
                        } else {
                            n_pad += 1.0;
                            if !chrome {
                            } else if !inside(il, it + 2.0, ir, ib + 2.0, ir_rad, x, y) {
                                n_top += 1.0;
                            } else if !inside(il, it - 3.0, ir, ib - 3.0, ir_rad, x, y) {
                                n_bottom += 1.0;
                            }
                            (surface, 1.0)
                        }
                    } else if chrome && inside(l, t + 2.0, rr, b + 2.0, r, x, y) {
                        ([0.0; 3], 0.4)
                    } else {
                        continue;
                    };
                    acc[0] += rgb[0] * a;
                    acc[1] += rgb[1] * a;
                    acc[2] += rgb[2] * a;
                    acc[3] += a * 255.0;
                }
            }
            if acc[3] > 0.0 {
                let k = 1.0 / (N * N) as f32;
                let (c_pad, c_top, c_bottom) = (n_pad * k, n_top * k, n_bottom * k);
                let mut px_rgb = [acc[0] * k, acc[1] * k, acc[2] * k];
                for (cov, bev) in [(c_top, top), (c_bottom, bottom)] {
                    let wgt = c_pad * cov;
                    for i in 0..3 {
                        // premultiplied: the pixel is opaque wherever a bevel can be
                        px_rgb[i] = px_rgb[i] * (1.0 - wgt) + bev[i] * wgt;
                    }
                }
                let col = Color32::from_rgba_premultiplied(
                    px_rgb[0].round() as u8,
                    px_rgb[1].round() as u8,
                    px_rgb[2].round() as u8,
                    (acc[3] * k).round() as u8,
                );
                mesh.add_colored_rect(egui::Rect::from_min_size(egui::pos2(px as f32, py as f32), Vec2::splat(1.0)), col);
            }
        }
    }
    egui::Shape::mesh(mesh)
}
