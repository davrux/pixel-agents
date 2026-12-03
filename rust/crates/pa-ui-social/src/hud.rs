//! HUD strip (💬 chat, 👥 online), the online list, and the status line's text.
//!
//! Ports: client/src/ui/hudBar.ts, onlineList.ts; ui.md §3.3, §3.14 (UI-16, UI-61..63).
//!
//! Panel ids [`ids::CHAT`] and [`ids::ONLINE`], mutually exclusive. Handles `onlineUsers`,
//! `viewerIdentity` (the status line's version).

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::Panels;
use pa_client_core::egui::{self, Align2, CornerRadius, Frame, Id, Margin, Order, RichText, Sense, Stroke, Vec2};
use pa_client_core::kit::{self, tok};
use pa_client_core::net::{Connection, ServerMsg, Viewer};
use serde_json::Value;

use crate::chat::{ChatState, HUD_BOTTOM};
use crate::common::{SEPARATOR, StatusLine, ids, js_arr, js_str};
use crate::zones::Zones;

/// One `onlineUsers` row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OnlineUser {
    pub user_id: String,
    pub name: String,
    pub zone: String,
    pub zone_label: String,
    pub is_admin: bool,
    pub voice: String,
}

/// The last `onlineUsers` (server order: by name, then id).
#[derive(Resource, Debug, Clone, Default)]
pub struct Online(pub Vec<OnlineUser>);

/// A row as drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineRow {
    pub here: bool,
    pub name: String,
    pub user_id: String,
    pub voice: Option<String>,
    pub zone_label: String,
}

pub fn parse_online(body: &Value) -> Vec<OnlineUser> {
    js_arr(body, "users")
        .iter()
        .filter(|u| u.is_object())
        .map(|u| OnlineUser {
            user_id: js_str(u, "userId"),
            name: js_str(u, "name"),
            zone: js_str(u, "zone"),
            zone_label: js_str(u, "zoneLabel"),
            is_admin: u.get("isAdmin").and_then(Value::as_bool).unwrap_or(false),
            voice: js_str(u, "voice"),
        })
        .collect()
}

/// This-zone rows first (a stable partition of the server's order), names decorated.
pub fn online_rows(users: &[OnlineUser], here: &str, me: &str) -> Vec<OnlineRow> {
    let mut v: Vec<&OnlineUser> = users.iter().collect();
    v.sort_by_key(|u| u.zone != here);
    v.into_iter()
        .map(|u| OnlineRow {
            here: u.zone == here,
            name: format!(
                "{}{}{}",
                u.name,
                if u.is_admin { " \u{2605}" } else { "" },
                if !me.is_empty() && u.user_id == me {
                    " (you)"
                } else {
                    ""
                }
            ),
            user_id: u.user_id.clone(),
            voice: (!u.voice.is_empty()).then(|| u.voice.clone()),
            zone_label: u.zone_label.clone(),
        })
        .collect()
}

/// The status text for a connection state (ui.md §3.3).
pub fn status_for(conn: &Connection, version: &str) -> String {
    match conn {
        Connection::Connecting => "connecting\u{2026}".into(),
        Connection::Connected if version.is_empty() => "connected".into(),
        Connection::Connected => format!("connected \u{b7} {version}"),
        Connection::Lost(why) => format!("connection failed: {why}"),
        Connection::Kicked(_) => "kicked".into(),
        Connection::Outdated(_) => "update needed".into(),
    }
}

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Online>()
            .add_systems(Update, (receive, status))
            .add_systems(EguiPrimaryContextPass, (exclusive, draw_strip, draw_online).chain());
    }
}

fn receive(mut rx: MessageReader<ServerMsg>, mut online: ResMut<Online>) {
    for m in rx.read() {
        if m.ty == "onlineUsers" && m.body.get("users").is_some_and(Value::is_array) {
            online.0 = parse_online(&m.body);
        }
    }
}

/// The status line follows the connection, and `viewerIdentity` adds the server's version. Any
/// other write (arrival point, rename refusal) stays until the next of these.
fn status(conn: Res<Connection>, viewer: Res<Viewer>, mut line: ResMut<StatusLine>) {
    if conn.is_changed() || viewer.is_changed() {
        let s = status_for(&conn, &viewer.version);
        if line.0 != s && (conn.is_changed() || !viewer.version.is_empty()) {
            line.0 = s;
        }
    }
}

/// Chat and the online list exclude each other: whichever opened last wins.
fn exclusive(mut panels: ResMut<Panels>, mut prev: Local<(bool, bool)>) {
    let (chat, online) = (panels.is_open(ids::CHAT), panels.is_open(ids::ONLINE));
    if chat && online {
        if !prev.0 {
            panels.close(ids::ONLINE);
        } else {
            panels.close(ids::CHAT);
        }
    }
    *prev = (panels.is_open(ids::CHAT), panels.is_open(ids::ONLINE));
}

const HUD_BTN: f32 = 2.2 * tok::REM;

/// A HUD strip button: 2.2 rem square, inset surface, segment-on while its panel is open.
fn hud_button(ui: &mut egui::Ui, icon: &str, on: bool, tip: &str, dot: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(HUD_BTN), Sense::click());
    let fill = if on || resp.hovered() {
        tok::SEGMENT_ON
    } else {
        tok::INSET
    };
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(tok::BUTTON_RADIUS),
        fill,
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::BUTTON_RADIUS);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        egui::FontId::proportional(17.0),
        if on { tok::TEXT_BRIGHT } else { tok::TEXT },
    );
    if dot {
        // The unread dot: 10 px yellow with a 2 px ring, top-right at -4 px.
        let c = egui::pos2(rect.right() + 4.0 - 5.0, rect.top() - 4.0 + 5.0);
        ui.painter()
            .circle(c, 5.0, tok::HIGHLIGHT, Stroke::new(2.0, tok::BORDER));
    }
    resp.on_hover_text(tip)
}

fn draw_strip(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    chat: Res<ChatState>,
    docks: Res<pa_client_core::Docks>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    egui::Area::new(Id::new("pa-social/hud-strip"))
        .order(Order::Middle)
        .anchor(
            Align2::LEFT_BOTTOM,
            Vec2::new(0.5 * tok::REM + docks.left, -0.5 * tok::REM),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.4 * tok::REM;
                let chat_open = panels.is_open(ids::CHAT);
                if hud_button(ui, "\u{1F4AC}", chat_open, "Chat", chat.unread && !chat_open).clicked() {
                    panels.toggle(ids::CHAT);
                }
                let online_open = panels.is_open(ids::ONLINE);
                if hud_button(ui, "\u{1F465}", online_open, "Who is online", false).clicked() {
                    panels.toggle(ids::ONLINE);
                }
            });
        });
    Ok(())
}

fn draw_online(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    online: Res<Online>,
    zones: Res<Zones>,
    viewer: Res<Viewer>,
    docks: Res<pa_client_core::Docks>,
) -> Result {
    if !panels.is_open(ids::ONLINE) {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let rows = online_rows(&online.0, &zones.current, &viewer.user_id);
    let title = format!("Online ({})", online.0.len());
    let width = 18.0 * tok::REM;
    let mut close = false;
    egui::Area::new(Id::new("pa-social/online"))
        .order(Order::Middle)
        .anchor(Align2::LEFT_BOTTOM, Vec2::new(0.5 * tok::REM + docks.left, -HUD_BOTTOM))
        .show(ctx, |ui| {
            let r = kit::panel_frame().show(ui, |ui| {
                ui.set_width(width);
                crate::common::head(ui, &title, &mut close, Some("Close online list"));
                Frame::new().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("pa-social/online-list")
                        .max_height(16.0 * tok::REM)
                        .auto_shrink([false, true])
                        .show(ui, |ui| online_list(ui, &rows));
                });
            });
            kit::paint_bevel(
                ui,
                r.response.rect,
                tok::PANEL_BEVEL_TOP,
                tok::PANEL_BEVEL_BOTTOM,
                tok::PANEL_RADIUS,
            );
        });
    if close {
        panels.close(ids::ONLINE);
    }
    Ok(())
}

fn online_list(ui: &mut egui::Ui, rows: &[OnlineRow]) {
    if rows.is_empty() {
        ui.label(RichText::new("Nobody online.").italics().color(tok::MUTED));
        return;
    }
    let n = rows.len();
    for (i, r) in rows.iter().enumerate() {
        ui.horizontal(|ui| {
            let (dot, resp) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), 5.0, if r.here { tok::LIVE } else { tok::DIM });
            resp.on_hover_text(if r.here { "In this zone" } else { "In another zone" });
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - 7.0 * tok::REM);
                ui.add(egui::Label::new(RichText::new(&r.name).color(tok::TEXT)).truncate())
                    .on_hover_text(&r.user_id);
                if let Some(v) = &r.voice {
                    ui.add(
                        egui::Label::new(RichText::new(format!("\u{1F3A7} {v}")).size(12.5).color(tok::DIM)).truncate(),
                    )
                    .on_hover_text(format!("In Mumble \u{2014} {v}"));
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.set_max_width(7.0 * tok::REM);
                ui.add(egui::Label::new(RichText::new(&r.zone_label).size(12.5).color(tok::DIM)).truncate());
            });
        });
        if i + 1 < n {
            let y = ui.cursor().top();
            ui.painter()
                .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, SEPARATOR));
            ui.add_space(3.0);
        }
    }
}

/// The status line as a label (drawn by the menu bar).
pub fn status_label(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(tok::MUTED)).truncate())
        .on_hover_text(text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rows_partition_this_zone_first() {
        let body = json!({"users": [
            {"userId": "a", "name": "Ann", "zone": "x", "zoneLabel": "X", "isAdmin": true, "voice": ""},
            {"userId": "b", "name": "Bob", "zone": "here", "zoneLabel": "Here", "isAdmin": false, "voice": "Lobby"},
            {"userId": "c", "name": "Cy", "zone": "x", "zoneLabel": "X", "isAdmin": false, "voice": ""},
            {"userId": "d", "name": "Di", "zone": "here", "zoneLabel": "Here", "isAdmin": false, "voice": ""},
            "junk"
        ]});
        let users = parse_online(&body);
        assert_eq!(users.len(), 4);
        let rows = online_rows(&users, "here", "d");
        let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Bob", "Di (you)", "Ann \u{2605}", "Cy"]);
        assert!(rows[0].here && !rows[2].here);
        assert_eq!(rows[0].voice.as_deref(), Some("Lobby"));
    }

    #[test]
    fn status_strings() {
        assert_eq!(status_for(&Connection::Connecting, ""), "connecting\u{2026}");
        assert_eq!(status_for(&Connection::Connected, ""), "connected");
        assert_eq!(status_for(&Connection::Connected, "v1.2"), "connected \u{b7} v1.2");
        assert_eq!(status_for(&Connection::Lost("x".into()), ""), "connection failed: x");
    }
}
