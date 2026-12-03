//! The top menu bar, the exactly-one-popover rule, outside-click closing, the ☰ panel and the
//! Controls (help) panel.
//!
//! Ports: OfficeScene.ts (`buildMenuBar`, `setMenu`, the outside-click handler, the ☰ panel,
//! `renderHelpPanel`); ui.md §2.4, §3.9 (UI-27..30, UI-36).
//!
//! Panel ids: draws [`ids::MORE`] and [`ids::HELP`]; the bar toggles [`ids::AUDIO`],
//! [`ids::MUMBLE`], [`ids::MATRIX`], [`ids::ZONE`], [`ids::SPACE`], [`ids::ASSETS`], and the ☰
//! panel opens [`ids::SETTINGS`] and [`ids::ADMIN`].

use std::collections::HashSet;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::Panels;
use pa_client_core::app::AppControl;
use pa_client_core::egui::{self, Align2, Color32, CornerRadius, FontId, Id, Order, RichText, Sense, Stroke, Ui, Vec2};
use pa_client_core::kit::{self, tok};
use pa_client_core::net::Viewer;

use crate::common::{self, Side, StatusLine, ids};
use crate::zones::{Who, Zones};

/// The Controls table, verbatim from `renderHelpPanel` (a binding added or removed natively edits
/// this in the same change).
pub const HELP_SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Move & camera",
        &[
            (
                "W A S D / Arrows",
                "Move \u{2014} or throttle, brake and steer while driving",
            ),
            ("Left-click floor", "Walk there"),
            ("Left-click chair / bench", "Sit down"),
            ("C", "Sit / stand (in place)"),
            ("E", "Get in or out of a car (on a race track)"),
            (
                "/race",
                "Start a race for everyone in a car \u{2014} add easy, medium or hard",
            ),
            ("/race stop", "Call a running race off"),
            ("Click an avatar", "Select it (tooltip) \u{2014} hover works too"),
            ("Mouse wheel", "Zoom"),
            ("Drag (empty space)", "Pan the camera"),
            ("F8", "Toggle the performance overlay (FPS, frame time, textures)"),
        ],
    ),
    (
        "Chat",
        &[
            ("Enter", "Focus chat, then send (cursor stays)"),
            ("Esc", "Leave the chat field"),
            ("\u{2191} / \u{2193} (in chat)", "Browse your last messages"),
            ("Tab (in chat)", "Autocomplete a /command"),
            ("/help", "List every chat command"),
        ],
    ),
    (
        "Zones & travel",
        &[
            ("Walk onto a door / beam pad", "Choose a destination zone"),
            ("\u{1F6AA} zone name (top bar)", "Jump straight to any zone"),
            (
                "\u{1F310} Space \u{2192} Zones",
                "Create a zone, or travel to any of them",
            ),
            (
                "\u{270e} / \u{1F43E} / \u{2715} (zone admin)",
                "Rename, pick which pets spawn, or delete a zone",
            ),
            (
                "\u{1F4CD} Set arrival point",
                "Where new arrivals land in this zone (zone admin)",
            ),
            (
                "\u{2699} next to your zone",
                "Privacy, access list, invites, entry password",
            ),
            (
                "\u{1F464} next to your zone",
                "Grant or revoke zone-admins (its map, arrival point and pets)",
            ),
            (
                "A zone's map",
                "Drawn in Tiled and pushed to the server \u{2014} there is no in-game editor",
            ),
        ],
    ),
    (
        "Voice",
        &[
            (
                "\u{1F50A} Audio (top bar)",
                "Proximity voice \u{2014} louder the closer someone stands",
            ),
            ("M", "Mute / unmute your mic (while in voice)"),
            (
                "\u{1F3A7} Mumble (desktop app)",
                "A separate, persistent cross-zone voice channel",
            ),
        ],
    ),
    (
        "Conferencing & meetings",
        &[
            (
                "Click a conference monitor",
                "Join a video call (mic / cam / screen-share); click again to leave",
            ),
            (
                "Click a meeting-room kiosk",
                "Create your own room with a shareable link \u{2014} works without an account",
            ),
        ],
    ),
    (
        "Arcade",
        &[
            (
                "Click a cabinet",
                "Pick a game to play; some support a multiplayer lobby",
            ),
            ("Your progress", "Saves automatically, per game"),
        ],
    ),
    (
        "Your account",
        &[
            ("\u{2630} \u{2192} Settings", "Display name, password, agent token"),
            (
                "\u{2728} Create / \u{270f} Edit",
                "Your own avatar \u{2014} or start from a shared template",
            ),
            ("Sound / volume / labels", "Notification and display preferences"),
        ],
    ),
    (
        "Menu (\u{2630})",
        &[
            (
                "\u{2699} Settings \u{b7} \u{2753} Help",
                "This panel and your account settings",
            ),
            ("\u{1F6E1} Admin site", "Global admins only"),
            (
                "\u{1F3A8} Assets",
                "Edit the shared character & furniture galleries (admins)",
            ),
            ("\u{1F6AA} Log out", ""),
            (
                "\u{25a4} Collapse toolbar",
                "Tucks Space / Assets into \u{2630} on a small screen",
            ),
        ],
    ),
];

/// Whether Space and Assets live in ☰ instead of the bar (in memory only).
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct Toolbar {
    pub collapsed: bool,
}

/// One step of the exactly-one-popover rule: given the menus open last frame and now, which to
/// close. A menu that opened this frame wins; if several did, the last in [`ids::MENUS`] order.
pub fn menus_to_close(prev: &HashSet<String>, now: &[&'static str]) -> Vec<&'static str> {
    let fresh: Vec<&str> = now.iter().copied().filter(|m| !prev.contains(*m)).collect();
    let keep = match fresh.last() {
        Some(k) => *k,
        None => match now.last() {
            Some(k) if now.len() > 1 => *k,
            _ => return Vec::new(),
        },
    };
    now.iter().copied().filter(|m| *m != keep).collect()
}

/// The ☰ button toggles: off when any of more/settings/help is open, else `more`.
pub fn hamburger_target(panels: &Panels) -> Option<&'static str> {
    if [ids::MORE, ids::SETTINGS, ids::HELP].iter().any(|m| panels.is_open(m)) {
        None
    } else {
        Some(ids::MORE)
    }
}

pub struct MenusPlugin;

impl Plugin for MenusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Toolbar>().add_systems(
            EguiPrimaryContextPass,
            (outside_click, draw_bar, one_menu, draw_more, draw_help).chain(),
        );
    }
}

/// A pointer press on the world (not on any panel) closes the open popover.
fn outside_click(mut contexts: EguiContexts, mut panels: ResMut<Panels>) -> Result {
    let ctx = contexts.ctx_mut()?;
    if ctx.input(|i| i.pointer.any_pressed()) && !ctx.is_pointer_over_egui() {
        for m in ids::MENUS {
            panels.close(m);
        }
    }
    Ok(())
}

fn one_menu(mut panels: ResMut<Panels>, mut prev: Local<HashSet<String>>) {
    let now: Vec<&'static str> = ids::MENUS.iter().copied().filter(|m| panels.is_open(m)).collect();
    for m in menus_to_close(&prev, &now) {
        panels.close(m);
    }
    *prev = ids::MENUS
        .iter()
        .filter(|m| panels.is_open(m))
        .map(|m| m.to_string())
        .collect();
}

/// A bar button: icon + label, `.active` = bright text and a 3 px green bar under it.
fn bar_button(ui: &mut Ui, text: &str, active: bool, enabled: bool, tip: &str) -> egui::Response {
    let font = FontId::proportional(14.5);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), tok::TEXT);
    let size = Vec2::new(galley.size().x + 20.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let fill = if resp.hovered() && enabled {
        tok::SEGMENT_ON
    } else {
        tok::RAISED
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(tok::BUTTON_RADIUS),
        fill,
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::BUTTON_RADIUS);
    let color = if !enabled {
        tok::DIM
    } else if active {
        tok::TEXT_BRIGHT
    } else {
        tok::TEXT
    };
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, text, font, color);
    if active {
        let y = rect.bottom() + 2.5;
        ui.painter().line_segment(
            [egui::pos2(rect.left() + 8.0, y), egui::pos2(rect.right() - 8.0, y)],
            Stroke::new(3.0, tok::LIVE),
        );
    }
    resp.on_hover_text(tip)
}

/// The unread count on a bar button (MATRIX-04): a primary-red pill at the top-right corner,
/// `99+` past 99.
fn count_badge(ui: &Ui, button: egui::Rect, n: u32) {
    let text = if n > 99 { "99+".to_owned() } else { n.to_string() };
    let font = FontId::proportional(11.0);
    let galley = ui.painter().layout_no_wrap(text, font, tok::TEXT_BRIGHT);
    let w = (galley.size().x + 8.0).max(16.0);
    let rect = egui::Rect::from_center_size(egui::pos2(button.right() - 2.0, button.top() + 2.0), Vec2::new(w, 16.0));
    ui.painter().rect(
        rect,
        CornerRadius::same(255),
        tok::PRIMARY,
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Outside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, tok::TEXT_BRIGHT);
}

#[allow(clippy::too_many_arguments)]
fn draw_bar(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    zones: Res<Zones>,
    viewer: Res<Viewer>,
    toolbar: Res<Toolbar>,
    status: Res<StatusLine>,
    matrix_unread: Res<pa_client_core::MatrixUnread>,
    docks: Res<pa_client_core::Docks>,
    #[cfg(not(target_arch = "wasm32"))] mut exit: MessageWriter<AppExit>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let who = Who::of(&viewer);
    let screen = ctx.content_rect();
    egui::Area::new(Id::new("pa-social/menubar"))
        .order(Order::Middle)
        .fixed_pos(egui::pos2(0.75 * tok::REM + docks.left, 0.6 * tok::REM))
        .show(ctx, |ui| {
            ui.set_width(screen.width() - 1.5 * tok::REM - docks.left - docks.right);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.55 * tok::REM;
                let toggle = |panels: &mut Panels, id: &str| panels.toggle(id);
                if bar_button(ui, "\u{1F50A} Audio", panels.is_open(ids::AUDIO), true, "Audio").clicked() {
                    toggle(&mut panels, ids::AUDIO);
                }
                #[cfg(not(target_arch = "wasm32"))]
                if bar_button(ui, "\u{1F3A7} Mumble", panels.is_open(ids::MUMBLE), true, "Mumble").clicked() {
                    toggle(&mut panels, ids::MUMBLE);
                }
                let identity = !viewer.user_id.is_empty();
                let tip = if identity { "Matrix chat" } else { "Connecting\u{2026}" };
                let r = bar_button(ui, "\u{2709} Matrix", panels.is_open(ids::MATRIX), identity, tip);
                if matrix_unread.0 > 0 {
                    count_badge(ui, r.rect, matrix_unread.0);
                }
                if r.clicked() {
                    toggle(&mut panels, ids::MATRIX);
                }
                ui.add(egui::Separator::default().vertical().spacing(4.0));
                let zone = format!("\u{1F6AA} {} \u{25be}", zones.current_label());
                if bar_button(ui, &zone, panels.is_open(ids::ZONE), true, "Travel").clicked() {
                    toggle(&mut panels, ids::ZONE);
                }
                if !toolbar.collapsed {
                    if bar_button(ui, "\u{1F310} Space", panels.is_open(ids::SPACE), true, "Space").clicked() {
                        toggle(&mut panels, ids::SPACE);
                    }
                    if who.assets_admin()
                        && bar_button(ui, "\u{1F3A8} Assets", panels.is_open(ids::ASSETS), true, "Assets").clicked()
                    {
                        toggle(&mut panels, ids::ASSETS);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    #[cfg(not(target_arch = "wasm32"))]
                    if bar_button(ui, "\u{2715}", false, true, "Close app").clicked() {
                        exit.write(AppExit::Success);
                    }
                    let more_active = [ids::MORE, ids::SETTINGS, ids::HELP].iter().any(|m| panels.is_open(m));
                    if bar_button(ui, "\u{2630}", more_active, true, "Menu").clicked() {
                        match hamburger_target(&panels) {
                            Some(m) => panels.open(m),
                            None => {
                                for m in [ids::MORE, ids::SETTINGS, ids::HELP] {
                                    panels.close(m);
                                }
                            }
                        }
                    }
                    ui.allocate_ui(Vec2::new(16.0 * tok::REM, 30.0), |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            crate::hud::status_label(ui, &status.0);
                        });
                    });
                });
            });
        });
    Ok(())
}

/// A ☰ row: icon + label and an optional right-aligned sub.
fn more_row(ui: &mut Ui, label: &str, sub: Option<&str>, danger: bool) -> egui::Response {
    let r = kit::menu_row(ui, label, sub);
    if danger {
        let rect = r.rect;
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(tok::BUTTON_RADIUS),
            Stroke::new(1.0, tok::DANGER),
            egui::StrokeKind::Inside,
        );
    }
    r
}

fn draw_more(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    viewer: Res<Viewer>,
    mut toolbar: ResMut<Toolbar>,
    mut control: MessageWriter<AppControl>,
) -> Result {
    let mut open = panels.is_open(ids::MORE);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let who = Who::of(&viewer);
    let mut go: Option<&'static str> = None;
    let mut logout = false;
    common::popover(ctx, ids::MORE, "Menu", Side::Right, &mut open, |ui| {
        if !who.user_id.is_empty() {
            ui.horizontal(|ui| {
                let name = if who.username.is_empty() {
                    &who.user_id
                } else {
                    &who.username
                };
                ui.label(RichText::new(name).color(tok::TEXT_BRIGHT));
                if who.is_admin {
                    kit::chip(ui, "\u{2605} Admin", false);
                }
            });
            ui.label(RichText::new(format!("@{}", who.user_id)).size(12.5).color(tok::DIM));
            ui.add_space(4.0);
        }
        if toolbar.collapsed {
            if more_row(ui, "\u{1F310} Space", Some("Zones"), false).clicked() {
                go = Some(ids::SPACE);
            }
            if who.assets_admin() && more_row(ui, "\u{1F3A8} Assets", Some("Chars \u{b7} Furniture"), false).clicked() {
                go = Some(ids::ASSETS);
            }
        }
        if more_row(ui, "\u{2699} Settings", None, false).clicked() {
            go = Some(ids::SETTINGS);
        }
        if more_row(ui, "\u{2753} Help", None, false).clicked() {
            go = Some(ids::HELP);
        }
        if who.is_admin && more_row(ui, "\u{1F6E1} Admin site", None, false).clicked() {
            go = Some(ids::ADMIN);
        }
        if !who.user_id.is_empty() && more_row(ui, "\u{1F6AA} Log out", None, true).clicked() {
            logout = true;
        }
        ui.separator();
        let (label, sub) = if toolbar.collapsed {
            ("\u{25a4} Expand toolbar", "show all buttons")
        } else {
            ("\u{25a4} Collapse toolbar", "tools into \u{2630}")
        };
        if more_row(ui, label, Some(sub), false).clicked() {
            toolbar.collapsed = !toolbar.collapsed;
        }
    });
    panels.set(ids::MORE, open);
    if let Some(id) = go {
        panels.close(ids::MORE);
        panels.open(id);
    }
    // The browser goes to `/logout` (clears the cookie, lands on the sign-in); the desktop revokes
    // its bearer and comes back on its sign-in screen.
    if logout {
        control.write(AppControl::SignOut);
    }
    Ok(())
}

fn draw_help(mut contexts: EguiContexts, mut panels: ResMut<Panels>) -> Result {
    let mut open = panels.is_open(ids::HELP);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    common::popover(ctx, ids::HELP, "Controls", Side::Right, &mut open, |ui| {
        for (title, rows) in HELP_SECTIONS {
            common::group_label(ui, title);
            egui::Grid::new(("pa-social/help", *title))
                .num_columns(2)
                .min_col_width(9.5 * tok::REM)
                .spacing([0.6 * tok::REM, 5.0])
                .show(ui, |ui| {
                    for (k, v) in *rows {
                        ui.label(RichText::new(*k).size(13.5).color(tok::LINK));
                        ui.add(
                            egui::Label::new(RichText::new(*v).size(13.5).color(Color32::from_rgb(0xd7, 0xd9, 0xda)))
                                .wrap(),
                        );
                        ui.end_row();
                    }
                });
        }
    });
    panels.set(ids::HELP, open);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> HashSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn newest_menu_wins() {
        assert_eq!(menus_to_close(&set(&["zone"]), &["zone", "space"]), vec!["zone"]);
        assert_eq!(menus_to_close(&set(&[]), &["zone"]), Vec::<&str>::new());
        assert_eq!(menus_to_close(&set(&["zone"]), &["zone"]), Vec::<&str>::new());
        // Two opened at once: the last in MENUS order stays.
        assert_eq!(menus_to_close(&set(&[]), &["zone", "settings"]), vec!["zone"]);
    }

    #[test]
    fn hamburger_toggles() {
        let mut p = Panels::default();
        assert_eq!(hamburger_target(&p), Some(ids::MORE));
        p.open(ids::SETTINGS);
        assert_eq!(hamburger_target(&p), None);
    }

    #[test]
    fn help_table_shape() {
        assert_eq!(HELP_SECTIONS.len(), 8);
        let rows: usize = HELP_SECTIONS.iter().map(|s| s.1.len()).sum();
        assert_eq!(rows, 11 + 5 + 8 + 3 + 2 + 2 + 3 + 5);
    }
}
