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
        }
    }
}

impl Loading {
    /// `min(100, round(done / max(1, total) * 100))`.
    pub fn percent(&self) -> u32 {
        ((self.done as f64 / self.total.max(1) as f64 * 100.0).round() as u32).min(100)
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
    if l.finished_at.is_some() || *phase != pa_client_core::app::AppPhase::World {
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
            let w = (28.0 * tok::REM)
                .min(screen.width() * 0.8)
                .max(18.0 * tok::REM.min(screen.width() * 0.8));
            let rect = egui::Rect::from_center_size(screen.center(), Vec2::new(w, 6.0 * tok::REM));
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                kit::panel_frame().inner_margin(Margin::same(16)).show(ui, |ui| {
                    ui.set_width(w - 32.0);
                    ui.label(
                        RichText::new("Loading the world\u{2026}")
                            .size(17.0)
                            .color(tok::TEXT_BRIGHT),
                    );
                    ui.add_space(8.0);
                    let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 10.0), egui::Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(bar, CornerRadius::same(4), tok::DEEP_INSET);
                    let mut fill = bar;
                    fill.set_width(bar.width() * l.percent() as f32 / 100.0);
                    p.rect_filled(fill, CornerRadius::same(4), tok::PRIMARY);
                    p.rect_stroke(
                        bar,
                        CornerRadius::same(4),
                        Stroke::new(tok::BORDER_W, tok::BORDER),
                        egui::StrokeKind::Outside,
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new(&l.note).size(13.0).color(tok::DIM));
                });
            });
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
    mut c: ResMut<Curtain>,
    docks: Res<pa_client_core::Docks>,
    mut control: MessageWriter<pa_client_core::app::AppControl>,
) -> Result {
    if !c.reconnecting && !c.kicked {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    // The game column, not the window: Matrix (docked left) does not depend on the game server and
    // stays usable while it is away; the curtain used to take every click meant for it.
    let screen = docks.game_column(ctx.content_rect());
    let alpha = if c.kicked { 230 } else { 209 };
    let mut reload = false;
    let mut change_server = false;
    // Above the loading panel: an unreachable server shows the curtain before anything loaded.
    egui::Area::new(egui::Id::new("pa-curtain"))
        .order(egui::Order::Foreground)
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
                    FontId::proportional(1.1 * tok::REM),
                    Color32::from_rgb(0xf4, 0xf2, 0xee),
                );
                // The desktop remembers its server; one that is gone for good must not leave the
                // app waiting forever with no way to pick another.
                if !BROWSER {
                    let at = screen.center() + Vec2::new(0.0, 2.2 * tok::REM);
                    let r = egui::Rect::from_center_size(at, Vec2::new(10.0 * tok::REM, 2.0 * tok::REM));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                        ui.vertical_centered(|ui| {
                            if kit::button(ui, "Change server", Tone::Plain).clicked() {
                                change_server = true;
                            }
                        });
                    });
                }
                return;
            }
            let w = (24.0 * tok::REM).min(screen.width() * 0.94);
            let rect = egui::Rect::from_center_size(screen.center(), Vec2::new(w, 8.0 * tok::REM));
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                kit::panel_frame().show(ui, |ui| {
                    ui.set_width(w);
                    Frame::new().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.label(RichText::new("Kicked").size(16.0).color(tok::TEXT_BRIGHT));
                    });
                    Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.label(
                            RichText::new("An admin kicked you out of the world. Reload to rejoin.")
                                .size(0.95 * tok::REM)
                                .color(tok::MUTED),
                        );
                        ui.add_space(12.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let r = ui
                                .add_enabled_ui(!c.reloading, |ui| kit::button(ui, "Reload", Tone::Primary))
                                .inner;
                            r.request_focus();
                            if r.clicked() {
                                reload = true;
                            }
                        });
                    });
                });
            });
        });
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
        "working" => ("\u{1f4bc}", "Working"),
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
            .map(|v| egui::pos2(v.x.round(), v.y.round()))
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
                Frame::new()
                    .fill(tok::SURFACE)
                    .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                    .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(c) = dot {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                                ui.painter().circle_filled(r.center(), 4.0, c);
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
                Frame::new()
                    .fill(tok::SURFACE)
                    .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                    .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
                    .inner_margin(Margin::symmetric(5, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new("E \u{2014} get in").size(0.8 * tok::REM).color(tok::TEXT))
                    });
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
