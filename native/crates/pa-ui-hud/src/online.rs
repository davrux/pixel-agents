//! The online list (UI-62, WIRE-30): who is logged into the world, from the server's
//! `onlineUsers` push, and the panel that shows it.
//!
//! Rows are this zone's people first (a stable partition of the server's order), each with a
//! green dot when they stand in the viewer's zone, the name with `★` for an admin and `(you)` for
//! the viewer, an optional `🎧 <channel>` line and the dim zone label.

use egui::{
    Align2, Area, Color32, Frame, Id, Layout, Margin, Order, ScrollArea, Sense, Stroke, Ui, vec2,
};
use pa_kit::house_label;
use pa_kit::tokens::*;
use serde_json::Value;

use crate::look;
use crate::{Intent, strip::HUD_BOTTOM};

/// One person on the roster.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OnlineUser {
    /// Login id.
    pub user_id: String,
    /// Display name.
    pub name: String,
    /// Zone id they stand in.
    pub zone: String,
    /// Its label.
    pub zone_label: String,
    /// Global admin.
    pub is_admin: bool,
    /// Mumble channel, `""` when none.
    pub voice: String,
}

/// One row as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineRow {
    /// The person stands in the viewer's zone.
    pub here: bool,
    /// The dot's tooltip.
    pub dot_title: &'static str,
    /// `name`, ` ★` for an admin, ` (you)` for the viewer.
    pub name: String,
    /// The name's tooltip: the login id.
    pub name_title: String,
    /// `🎧 <channel>` when they sit in a Mumble channel.
    pub voice: Option<String>,
    /// The voice line's tooltip.
    pub voice_title: Option<String>,
    /// The zone label.
    pub zone_label: String,
}

/// The roster and whether the panel is open.
#[derive(Debug, Clone, Default)]
pub struct OnlineState {
    /// The panel is open (closed at start, nothing persists it).
    pub open: bool,
    /// The roster, in the server's order (name, then login id).
    pub users: Vec<OnlineUser>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_owned()
}

/// Parses an `onlineUsers` payload; `None` when `users` is not an array (the TS ignores the
/// message then). A missing text field reads as empty where the TS would print `undefined`
/// (DEV-HUD-3); an entry that is not an object is skipped.
pub fn parse_users(msg: &Value) -> Option<Vec<OnlineUser>> {
    let arr = msg.get("users")?.as_array()?;
    Some(
        arr.iter()
            .filter(|u| u.is_object())
            .map(|u| OnlineUser {
                user_id: s(u, "userId"),
                name: s(u, "name"),
                zone: s(u, "zone"),
                zone_label: s(u, "zoneLabel"),
                is_admin: u.get("isAdmin").is_some_and(pa_shared::js::truthy),
                voice: s(u, "voice"),
            })
            .collect(),
    )
}

impl OnlineState {
    /// A server push replaces the roster.
    pub fn set_users(&mut self, msg: &Value) {
        if let Some(u) = parse_users(msg) {
            self.users = u;
        }
    }

    /// `Online (<n>)`; counts even while the panel is closed.
    pub fn title(&self) -> String {
        format!("Online ({})", self.users.len())
    }

    /// The rows for a viewer standing in `here` whose login id is `me` (`""` when unknown).
    pub fn rows(&self, here: &str, me: &str) -> Vec<OnlineRow> {
        let mut order: Vec<&OnlineUser> = self.users.iter().collect();
        // A stable partition: this zone first, the server's order inside each half.
        order.sort_by_key(|u| u.zone != here);
        order
            .into_iter()
            .map(|u| {
                let is_here = u.zone == here;
                OnlineRow {
                    here: is_here,
                    dot_title: if is_here {
                        "In this zone"
                    } else {
                        "In another zone"
                    },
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
                    name_title: u.user_id.clone(),
                    voice: (!u.voice.is_empty()).then(|| format!("\u{1F3A7} {}", u.voice)),
                    voice_title: (!u.voice.is_empty())
                        .then(|| format!("In Mumble \u{2014} {}", u.voice)),
                    zone_label: u.zone_label.clone(),
                }
            })
            .collect()
    }
}

/// The panel's width: `width:18rem` is the content box, so the 2 px border adds to it.
pub const PANEL_WIDTH: f32 = 18.0 * REM + 2.0 * BORDER_WIDTH;
/// The name's line box: 22 px, which is what a row with a `★` or an emoji measures in the original
/// (a line is as tall as its type otherwise); every row gets that one height.
const NAME_LINE: f32 = 22.0;
const FILL: Color32 = Color32::from_rgba_premultiplied(26, 24, 23, 235);

/// Draws the panel (nothing while closed). Returns what leaves it (never anything today: closing
/// is local state).
pub fn show_online(
    ctx: &egui::Context,
    st: &mut OnlineState,
    here: &str,
    me: &str,
    dock_l: f32,
    max_width: f32,
) -> Vec<Intent> {
    if !st.open {
        return Vec::new();
    }
    let rows = st.rows(here, me);
    let title = st.title();
    let width = PANEL_WIDTH.min(max_width.max(PANEL_WIDTH * 0.5));
    let mut close = false;
    Area::new(Id::unique("pa-ui-hud/online"))
        .order(Order::Middle)
        .anchor(Align2::LEFT_BOTTOM, vec2(0.5 * REM + dock_l, -HUD_BOTTOM))
        .show(ctx, |ui| {
            let panel = Frame::new()
                .fill(FILL)
                .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                .corner_radius(0.45 * REM)
                .shadow(egui::Shadow {
                    offset: [0, 12],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(140),
                })
                .show(ui, |ui| {
                    ui.set_width(width - 2.0 * BORDER_WIDTH);
                    ui.spacing_mut().item_spacing = vec2(0.5 * REM, 0.0);
                    Frame::new()
                        .inner_margin(Margin {
                            left: 12,
                            right: 9,
                            top: 9,
                            bottom: 9,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            // The title is centred against the 34 px close button.
                            ui.allocate_ui_with_layout(
                                vec2(ui.available_width(), look::CLOSE_BUTTON),
                                Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    house_label(ui, &title, 20.0, TEXT_BRIGHT);
                                    ui.with_layout(
                                        Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if look::close_button(
                                                ui,
                                                vec2(look::CLOSE_BUTTON, look::CLOSE_BUTTON),
                                            )
                                            .on_hover_text("Close online list")
                                            .clicked()
                                            {
                                                close = true;
                                            }
                                        },
                                    );
                                },
                            );
                        });
                    let r = ui.max_rect();
                    let y = ui.cursor().top();
                    // `border-bottom: 2px solid #0a0908` of the head.
                    ui.painter()
                        .hline(r.x_range(), y + 1.0, Stroke::new(2.0, BORDER));
                    ui.add_space(BORDER_WIDTH);
                    Frame::new()
                        .inner_margin(Margin {
                            left: 12,
                            right: 12,
                            top: 5,
                            bottom: 9,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical()
                                .id_salt("pa-ui-hud/online-list")
                                .max_height(16.0 * REM)
                                .auto_shrink([false, true])
                                .show(ui, |ui| list(ui, &rows));
                        });
                });
            // `inset 0 2px 0 #292725, inset 0 -3px 0 #030303`.
            look::inset_bars(
                ui.painter(),
                panel.response.rect,
                0.45 * REM,
                PANEL_BEVEL_TOP,
                PANEL_BEVEL_BOTTOM,
            );
        });
    if close {
        st.open = false;
    }
    Vec::new()
}

fn list(ui: &mut Ui, rows: &[OnlineRow]) {
    if rows.is_empty() {
        ui.add_space(0.4 * REM);
        // `font-style: italic` has no counterpart in the house label; the colour carries it.
        look::text(ui, "Nobody online.", 18.0, MUTED);
        ui.add_space(0.4 * REM);
        return;
    }
    let n = rows.len();
    for (i, r) in rows.iter().enumerate() {
        ui.add_space(0.35 * REM);
        let width = ui.available_width();
        let zone_w = look::width_of(ui, &r.zone_label, 16.0).min(7.0 * REM);
        let who_w = (width - 10.0 - zone_w - 2.0 * 0.5 * REM).max(20.0);
        ui.horizontal(|ui| {
            let (dot, resp) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), 5.0, if r.here { LIVE } else { DIM });
            resp.on_hover_text(r.dot_title);
            ui.vertical(|ui| {
                ui.set_width(who_w);
                ui.spacing_mut().item_spacing.y = 0.1 * REM;
                let nm = look::ellipsize(ui, &r.name, 19.0, who_w);
                look::text_line(ui, &nm, 19.0, NAME_LINE, TEXT).on_hover_text(&r.name_title);
                if let (Some(v), Some(t)) = (&r.voice, &r.voice_title) {
                    let v = look::ellipsize(ui, v, 16.0, who_w);
                    look::text(ui, &v, 16.0, DIM).on_hover_text(t);
                }
            });
            let z = look::ellipsize(ui, &r.zone_label, 16.0, zone_w);
            look::text(ui, &z, 16.0, DIM);
        });
        ui.add_space(0.35 * REM);
        if i + 1 < n {
            // `border-bottom: 1px solid #2c2a28` on every row but the last, inside the row's box.
            let y = ui.cursor().top();
            ui.painter().hline(
                ui.max_rect().x_range(),
                y + 0.5,
                Stroke::new(1.0, pa_kit::SEPARATOR),
            );
            ui.add_space(1.0);
        }
    }
}
