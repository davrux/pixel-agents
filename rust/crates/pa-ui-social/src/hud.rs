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
    let fill = if on {
        tok::SEGMENT_ON
    } else if resp.hovered() {
        tok::HOVER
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
    let font = egui::FontId::proportional(1.1 * tok::REM);
    let w = pa_client_core::emoji::text_width(ui.painter(), icon, &font, tok::TEXT);
    pa_client_core::emoji::paint_text(
        ui.painter(),
        rect.center().x - w / 2.0,
        rect.center().y + 1.25,
        icon,
        &font,
        if on { egui::Color32::WHITE } else { tok::TEXT },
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
    probe_docks: Res<pa_client_core::ProbeDocks>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    egui::Area::new(Id::new("pa-social/hud-strip"))
        .order(Order::Middle)
        .anchor(
            Align2::LEFT_BOTTOM,
            Vec2::new(0.5 * tok::REM + probe_docks.0.unwrap_or(*docks).left, -0.5 * tok::REM),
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
    probe_docks: Res<pa_client_core::ProbeDocks>,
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
        .anchor(Align2::LEFT_BOTTOM, Vec2::new(0.5 * tok::REM + probe_docks.0.unwrap_or(*docks).left, -HUD_BOTTOM))
        .show(ctx, |ui| {
            // #pa-online: 18 rem, rgba(28,26,25,.92), 2 px border, 0.45 rem corners, the panel shadow.
            let r = kit::panel_frame()
                .fill(egui::Color32::from_rgba_unmultiplied(28, 26, 25, 235))
                .corner_radius(CornerRadius::same(tok::BAR_RADIUS))
                // The shadow is painted below, outside the box only: the fill is translucent and a
                // CSS box-shadow never paints beneath its own box.
                .shadow(egui::Shadow::NONE)
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    // .pa-online-head: padding 0.45 rem (0.6 on the left), a 2 px rule, title 1 rem.
                    let head = Frame::new()
                        .inner_margin(Margin {
                            left: (0.6 * tok::REM) as i8,
                            right: (0.45 * tok::REM) as i8,
                            top: (0.45 * tok::REM) as i8,
                            bottom: (0.45 * tok::REM) as i8,
                        })
                        .show(ui, |ui| {
                            ui.set_width(width - 1.05 * tok::REM);
                            ui.allocate_ui_with_layout(
                                Vec2::new(width - 1.05 * tok::REM, 1.7 * tok::REM),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(RichText::new(&title).size(tok::REM).color(tok::TEXT_BRIGHT));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if kit::close_button(ui).on_hover_text("Close online list").clicked() {
                                            close = true;
                                        }
                                    });
                                },
                            );
                        });
                    let hr = head.response.rect;
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(hr.left_bottom(), Vec2::new(hr.width(), tok::BORDER_W)),
                        0,
                        tok::BORDER,
                    );
                    ui.add_space(tok::BORDER_W);
                    // .pa-online-list: max 16 rem, padding 0.25 / 0.6 / 0.45 rem.
                    Frame::new()
                        .inner_margin(Margin {
                            left: (0.6 * tok::REM) as i8,
                            right: (0.6 * tok::REM) as i8,
                            top: (0.25 * tok::REM) as i8,
                            bottom: (0.45 * tok::REM) as i8,
                        })
                        .show(ui, |ui| {
                            kit::pa_scroll(ui, "pa-social/online-list", 16.0 * tok::REM, [false, true], 0.0, false, |ui| online_list(ui, &rows));
                        });
                });
            kit::paint_bevel(
                ui,
                r.response.rect,
                tok::PANEL_BEVEL_TOP,
                tok::PANEL_BEVEL_BOTTOM,
                tok::BAR_RADIUS,
            );
            {
                let rect = r.response.rect;
                let shape = kit::gaussian_shadow(rect, Vec2::new(0.0, 12.0), 28.0, 140);
                let painter = ui.ctx().layer_painter(ui.layer_id());
                let big = 10_000.0;
                for outside in [
                    egui::Rect::from_min_max(egui::pos2(-big, -big), egui::pos2(big, rect.top())),
                    egui::Rect::from_min_max(egui::pos2(-big, rect.bottom()), egui::pos2(big, big)),
                    egui::Rect::from_min_max(egui::pos2(-big, rect.top()), egui::pos2(rect.left(), rect.bottom())),
                    egui::Rect::from_min_max(egui::pos2(rect.right(), rect.top()), egui::pos2(big, rect.bottom())),
                ] {
                    painter.with_clip_rect(outside).add(shape.clone());
                }
            }
        });
    if close {
        panels.close(ids::ONLINE);
    }
    Ok(())
}

/// The rows of `#pa-online .pa-online-list`: padding 0.35 rem, a 0.5 rem gap, the dot 0.5 rem, the
/// name at .95 rem over the voice line at .8 rem, the zone label (`small`, .8 rem) on the right.
fn online_list(ui: &mut egui::Ui, rows: &[OnlineRow]) {
    let list_w = ui.available_width();
    if rows.is_empty() {
        ui.add_space(0.4 * tok::REM);
        ui.label(RichText::new("Nobody online.").italics().size(0.9 * tok::REM).color(tok::MUTED));
        ui.add_space(0.4 * tok::REM);
        return;
    }
    let n = rows.len();
    let pad = 0.35 * tok::REM;
    let name_font = egui::FontId::proportional(0.95 * tok::REM);
    let small = egui::FontId::proportional(0.8 * tok::REM);
    for (i, r) in rows.iter().enumerate() {
        let name_h = (name_font.size * 1.158).round();
        let voice_h = if r.voice.is_some() { ui.painter().layout_no_wrap("x".into(), small.clone(), tok::DIM).size().y.round() + 0.1 * tok::REM } else { 0.0 };
        let h = 2.0 * pad + name_h + voice_h + if i + 1 < n { 1.0 } else { 0.0 };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(list_w, h), Sense::hover());
        let cy = rect.top() + (h - if i + 1 < n { 1.0 } else { 0.0 }) / 2.0;
        let dot = egui::pos2(rect.left() + 0.25 * tok::REM, cy);
        ui.painter().circle_filled(dot, 0.25 * tok::REM, if r.here { tok::LIVE } else { tok::DIM });
        let zone_w = ui.painter().layout_no_wrap(r.zone_label.clone(), small.clone(), tok::DIM).size().x.min(7.0 * tok::REM);
        let x0 = rect.left() + 0.5 * tok::REM + 0.5 * tok::REM;
        let clip = egui::Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(rect.right() - zone_w - 0.5 * tok::REM, rect.bottom()));
        let p = ui.painter().with_clip_rect(clip);
        pa_client_core::emoji::paint_text(&p, x0, rect.top() + pad + name_h / 2.0 + 1.0, &r.name, &name_font, tok::TEXT);
        if let Some(v) = &r.voice {
            pa_client_core::emoji::paint_text(
                &p,
                x0,
                rect.top() + pad + name_h + 0.1 * tok::REM + voice_h / 2.0 - 1.0,
                &format!("\u{1F3A7} {v}"),
                &small,
                tok::DIM,
            );
        }
        ui.painter().with_clip_rect(rect).text(
            egui::pos2(rect.right(), cy),
            Align2::RIGHT_CENTER,
            &r.zone_label,
            small.clone(),
            tok::DIM,
        );
        resp.on_hover_text(&r.user_id);
        if i + 1 < n {
            ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, SEPARATOR));
        }
    }
}

/// The status line (drawn by the menu bar): `#status` restyled by `buildMenuBar` as a chip — the
/// `.pa-btn` surface, 0.85 rem type in muted grey, 0.4 rem x 0.7 rem padding, 16 rem at most.
pub fn status_label(ui: &mut egui::Ui, text: &str) {
    let font = egui::FontId::proportional(0.85 * tok::REM);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), tok::MUTED);
    let max_text = 16.0 * tok::REM - 2.0 * (0.7 * tok::REM + tok::BORDER_W);
    let text_w = galley.size().x.min(max_text);
    let pad = 2.0 * (0.7 * tok::REM + tok::BORDER_W);
    // `flex: 0 1 auto` with an ellipsis-less clip: the chip gives way to the buttons beside it, down
    // to its own padding (`bar-tight`, `bar-squeezed`).
    let w = (text_w + pad).min(ui.available_width().max(pad));
    // The bar's divider is a flex item too and gives way first (2 px down to nothing), so it reads
    // whether the chip had to shrink on the last frame.
    ui.ctx().data_mut(|d| d.insert_temp(Id::new("pa-social/bar-squeezed"), w < text_w + pad - 0.5));
    let h = 2.0 * (0.4 * tok::REM + tok::BORDER_W) + (1.4 * 0.85 * tok::REM).round();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(tok::BAR_RADIUS),
        tok::RAISED,
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::BAR_RADIUS);
    let inner = rect.shrink2(Vec2::new(0.7 * tok::REM + tok::BORDER_W, 0.0));
    // `text-overflow: ellipsis`: a chip squeezed below its text ends in `…` while that fits.
    let shown = if galley.size().x > inner.width() + 0.5 {
        let ell = ui.painter().layout_no_wrap("\u{2026}".to_owned(), font.clone(), tok::MUTED).size().x;
        let mut cut = String::new();
        let mut best = None;
        if ell <= inner.width() {
            for ch in text.chars() {
                cut.push(ch);
                let w = ui.painter().layout_no_wrap(format!("{cut}\u{2026}"), font.clone(), tok::MUTED).size().x;
                if w > inner.width() {
                    break;
                }
                best = Some(format!("{cut}\u{2026}"));
            }
            best.or(Some("\u{2026}".to_owned()))
        } else {
            None
        }
    } else {
        None
    };
    ui.painter().with_clip_rect(rect.shrink(tok::BORDER_W)).text(
        egui::pos2(inner.left(), rect.center().y - 1.0),
        Align2::LEFT_CENTER,
        shown.as_deref().unwrap_or(text),
        font,
        tok::MUTED,
    );
    resp.on_hover_text(text);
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
