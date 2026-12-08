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
use pa_client_core::egui::{self, Color32, CornerRadius, FontId, Id, Order, Rect, Sense, Stroke, Ui, Vec2};
use pa_client_core::emoji;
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

/// What one `.pa-btn` of the bar holds, in the order the original lays it out
/// (`mkBarBtn`: icon, label, then a caret or the live dot).
#[derive(Default, Clone, Copy)]
struct Btn<'a> {
    icon: &'a str,
    label: &'a str,
    caret: bool,
    dot: bool,
    active: bool,
    enabled: bool,
    /// `#pa-menu-more`: `min-width: 2.9rem`.
    min_w: f32,
    /// `.pa-close`: reddens on hover.
    close: bool,
}

const BAR_FONT: f32 = 1.05 * tok::REM;
const BAR_GAP: f32 = 0.45 * tok::REM;
const BAR_PAD_X: f32 = 0.8 * tok::REM;

/// A bar button: `.pa-btn` — 2 px border, bevel, 0.5 rem x 0.8 rem padding, 0.45 rem gaps, the
/// icon a picture where the original draws a colour emoji. `.active` is a 3 px green bar
/// straddling the bottom edge.
fn bar_button(ui: &mut Ui, b: Btn, tip: &str) -> egui::Response {
    let font = FontId::proportional(BAR_FONT);
    let caret_font = FontId::proportional(0.8 * tok::REM);
    let painter = ui.painter().clone();
    let w_of = |t: &str, f: &FontId| emoji::text_width(&painter, t, f, tok::TEXT);
    let mut content = w_of(b.icon, &font);
    if !b.label.is_empty() {
        content += BAR_GAP + w_of(b.label, &font);
    }
    if b.caret {
        content += BAR_GAP + w_of("\u{25be}", &caret_font);
    }
    if b.dot {
        content += BAR_GAP + 0.5 * tok::REM;
    }
    let w = (content + 2.0 * (BAR_PAD_X + tok::BORDER_W)).max(b.min_w);
    // The row is 46 high (the zone button's caret makes it so); a 45 px button sits one pixel down,
    // where the browser's pixel snapping puts it.
    let (slot, resp) = ui.allocate_exact_size(Vec2::new(w, 46.0), if b.enabled { Sense::click() } else { Sense::hover() });
    let rect = if b.caret { slot } else { Rect::from_min_max(slot.min + Vec2::new(0.0, 1.0), slot.max) };
    let hovered = resp.hovered() && b.enabled;
    let danger = hovered && b.close;
    let (fill, top, bottom) = if danger {
        (tok::DANGER, tok::DANGER_TOP, tok::DANGER_BOTTOM)
    } else if hovered {
        (tok::HOVER, tok::BEVEL_TOP, tok::BEVEL_BOTTOM)
    } else {
        (tok::RAISED, tok::BEVEL_TOP, tok::BEVEL_BOTTOM)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(tok::BAR_RADIUS),
        fill,
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    kit::paint_bevel(ui, rect, top, bottom, tok::BAR_RADIUS);
    let color = if danger {
        Color32::from_rgb(0xf6, 0xcd, 0xd4)
    } else if !b.enabled {
        tok::DIM
    } else if b.active {
        Color32::WHITE
    } else {
        tok::TEXT
    };
    let cy = rect.center().y;
    // Content is centred when `min_w` made the button wider than it needs to be.
    let mut x = rect.left() + (w - content) / 2.0;
    x += emoji::paint_text(ui.painter(), x, cy, b.icon, &font, color);
    if !b.label.is_empty() {
        x += BAR_GAP;
        // The browser puts a text run on a whole pixel; the headphones' width leaves ours on a fraction.
        let drawn = emoji::paint_text(ui.painter(), (x + 0.001).round(), cy, b.label, &font, color);
        x += drawn;
    }
    if b.caret {
        x += BAR_GAP;
        x += emoji::paint_text(ui.painter(), x, cy, "\u{25be}", &caret_font, tok::CARET);
    }
    if b.dot {
        x += BAR_GAP;
        ui.painter()
            .circle_filled(egui::pos2(x + 0.25 * tok::REM, cy), 0.25 * tok::REM, Color32::from_rgb(0x52, 0x55, 0x56));
    }
    if b.active {
        let y0 = rect.bottom() - tok::BORDER_W;
        ui.painter().rect_filled(
            Rect::from_min_max(
                egui::pos2(rect.left() + tok::BORDER_W + 8.0, y0),
                egui::pos2(rect.right() - tok::BORDER_W - 8.0, y0 + 3.0),
            ),
            CornerRadius::same(2),
            tok::LIVE,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, b.enabled, format!("{} {}", b.icon, b.label).trim()));
    resp.on_hover_text(tip)
}

/// `.pa-div`: 2 px x 1.9 rem, a 1 px dark edge on its left, 2 px of margin either side.
fn bar_divider(ui: &mut Ui) {
    let squeezed: bool = ui.ctx().data(|d| d.get_temp(Id::new("pa-social/bar-squeezed"))).unwrap_or(false);
    if squeezed {
        // Shrunk to no width at all; only its margins are left.
        ui.allocate_exact_size(Vec2::new(4.0, 1.9 * tok::REM), Sense::hover());
        return;
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(2.0 + 4.0, 1.9 * tok::REM), Sense::hover());
    let r = Rect::from_min_size(rect.min + Vec2::new(2.0, 0.0), Vec2::new(2.0, rect.height()));
    ui.painter().rect_filled(r, CornerRadius::same(1), tok::SEGMENT_ON);
    ui.painter()
        .rect_filled(Rect::from_min_size(r.min, Vec2::new(1.0, r.height())), CornerRadius::same(1), tok::BORDER);
}

/// The unread count on the Matrix bar button: `#pa-matrix-btn .mx-badge`, a primary-red pill 24 px
/// high and 36 wide for one digit (measured on the original: it is the room-list badge restyled,
/// `position:absolute; top/right .15rem` inside the button's border, so it lies over the label),
/// `99+` past 99. Wider counts add the text's own width to the one-digit size.
fn count_badge(ui: &Ui, button: egui::Rect, n: u32) {
    let text = if n > 99 { "99+".to_owned() } else { n.to_string() };
    let font = FontId::proportional(0.7 * tok::REM);
    let galley = ui.painter().layout_no_wrap(text, font.clone(), Color32::WHITE);
    let one = ui.painter().layout_no_wrap("7".to_owned(), font, Color32::WHITE).size().x;
    let w = 36.0 + (galley.size().x - one).max(0.0);
    let inset = tok::BORDER_W + 0.15 * tok::REM;
    let rect = egui::Rect::from_min_size(egui::pos2(button.right() - inset - w, button.top() + inset + 1.0), Vec2::new(w, 24.0));
    ui.painter().rect_filled(rect, CornerRadius::same(12), tok::PRIMARY);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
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
    probe_docks: Res<pa_client_core::ProbeDocks>,
    #[cfg(not(target_arch = "wasm32"))] mut exit: MessageWriter<AppExit>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let who = Who::of(&viewer);
    let screen = ctx.content_rect();
    let docks = probe_docks.0.unwrap_or(*docks);
    // The game's canvas is the column between the docks; what lies beside it is the page's own
    // background (#171514), under whatever the dock draws.
    if docks.left > 0.0 || docks.right > 0.0 {
        let col = docks.game_column(screen);
        let page = Color32::from_rgb(0x17, 0x15, 0x14);
        let p = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("pa-social/dock-cover")));
        p.rect_filled(Rect::from_min_max(screen.min, egui::pos2(col.left(), screen.bottom())), 0, page);
        p.rect_filled(Rect::from_min_max(egui::pos2(col.right(), screen.top()), screen.max), 0, page);
    }
    egui::Area::new(Id::new("pa-social/menubar"))
        .order(Order::Middle)
        .fixed_pos(egui::pos2(0.75 * tok::REM + docks.left, 0.6 * tok::REM))
        .show(ctx, |ui| {
            ui.set_width(screen.width() - 1.5 * tok::REM - docks.left - docks.right);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.55 * tok::REM;
                ui.spacing_mut().interact_size.y = 46.0;
                let toggle = |panels: &mut Panels, id: &str| panels.toggle(id);
                let on = |panels: &Panels, id: &str| panels.is_open(id);
                let base = Btn { enabled: true, ..Btn::default() };
                if bar_button(ui, Btn { icon: "\u{1F50A}", label: "Audio", dot: true, active: on(&panels, ids::AUDIO), ..base }, "Audio").clicked() {
                    toggle(&mut panels, ids::AUDIO);
                }
                #[cfg(not(target_arch = "wasm32"))]
                if bar_button(ui, Btn { icon: "\u{1F3A7}", label: "Mumble", active: on(&panels, ids::MUMBLE), ..base }, "Mumble").clicked() {
                    toggle(&mut panels, ids::MUMBLE);
                }
                let identity = !viewer.user_id.is_empty();
                let tip = if identity { "Matrix chat" } else { "Connecting\u{2026}" };
                let r = bar_button(
                    ui,
                    Btn { icon: "\u{2709}", label: "Matrix", active: on(&panels, ids::MATRIX), enabled: identity, ..base },
                    tip,
                );
                if matrix_unread.0 > 0 {
                    count_badge(ui, r.rect, matrix_unread.0);
                }
                if r.clicked() {
                    toggle(&mut panels, ids::MATRIX);
                }
                bar_divider(ui);
                let zone = zones.current_label();
                if bar_button(ui, Btn { icon: "\u{1F6AA}", label: &zone, caret: true, active: on(&panels, ids::ZONE), ..base }, "Travel").clicked() {
                    toggle(&mut panels, ids::ZONE);
                }
                if !toolbar.collapsed {
                    if bar_button(ui, Btn { icon: "\u{1F310}", label: "Space", active: on(&panels, ids::SPACE), ..base }, "Space").clicked() {
                        toggle(&mut panels, ids::SPACE);
                    }
                    if who.assets_admin()
                        && bar_button(ui, Btn { icon: "\u{1F3A8}", label: "Assets", active: on(&panels, ids::ASSETS), ..base }, "Assets").clicked()
                    {
                        toggle(&mut panels, ids::ASSETS);
                    }
                }
                // The right-hand group is the end of ONE row in the original: with less room than the whole
                // row needs it runs on past the dock instead of sitting on top of the buttons.
                // The spacer between the buttons and the group is an item of that row too: one more gap.
                let cursor = ui.cursor().min + Vec2::new(0.55 * tok::REM, 0.0);
                let right = ui.max_rect().right().max(cursor.x + RIGHT_GROUP_MIN_W);
                let group = Rect::from_min_max(cursor, egui::pos2(right, cursor.y + 46.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(group).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
                    #[cfg(not(target_arch = "wasm32"))]
                    if bar_button(ui, Btn { icon: "\u{2715}", close: true, ..base }, "Close app").clicked() {
                        exit.write(AppExit::Success);
                    }
                    // `OfficeScene` shows a DevTools toggle on desktop; here it flips egui's debug overlay.
                    // egui has that overlay in debug builds only, so in a release build the button
                    // is there for the bar's layout and does nothing.
                    #[cfg(not(target_arch = "wasm32"))]
                    if bar_button(ui, Btn { icon: "\u{1F6E0}", ..base }, "Toggle developer tools").clicked() {
                        #[cfg(debug_assertions)]
                        {
                            let c = ui.ctx().clone();
                            c.set_debug_on_hover(!c.debug_on_hover());
                        }
                    }
                    let more_active = [ids::MORE, ids::SETTINGS, ids::HELP].iter().any(|m| panels.is_open(m));
                    if bar_button(ui, Btn { icon: "\u{2630}", active: more_active, min_w: 2.9 * tok::REM, ..base }, "Menu").clicked() {
                        match hamburger_target(&panels) {
                            Some(m) => panels.open(m),
                            None => {
                                for m in [ids::MORE, ids::SETTINGS, ids::HELP] {
                                    panels.close(m);
                                }
                            }
                        }
                    }
                    crate::hud::status_label(ui, &status.0);
                });
            });
        });
    Ok(())
}

/// The width of ☰, the developer-tools button, ✕ and a status chip at its narrowest, gaps included.
const RIGHT_GROUP_MIN_W: f32 = 233.2;

/// A ☰ row: icon + label and an optional right-aligned sub.
fn more_row(ui: &mut Ui, label: &str, sub: Option<&str>, danger: bool) -> egui::Response {
    kit::pa_menurow(ui, label, sub, false, danger)
}

/// `.pa-whoami`: the name (bold, 1.15 rem) with the admin chip beside it, the `@id` handle under it
/// and a 1 px rule below, .7 rem of space either side of the rule.
fn whoami(ui: &mut Ui, name: &str, user_id: &str, is_admin: bool) {
    let font = FontId::proportional(1.15 * tok::REM);
    let w = emoji::text_width(ui.painter(), name, &font, tok::TEXT_BRIGHT) + 1.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    kit::paint_bold(ui.painter(), rect.left(), rect.center().y, name, &font, tok::TEXT_BRIGHT);
    if is_admin {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(
            egui::pos2(rect.left() + w + 0.5 * tok::REM, rect.top()),
            Vec2::new(120.0, 24.0),
        )));
        kit::admin_chip(&mut child, 0.78 * tok::REM);
    }
    ui.add_space(0.15 * tok::REM);
    let hf = FontId::proportional(0.85 * tok::REM);
    let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 17.0), Sense::hover());
    emoji::paint_text(ui.painter(), hr.left(), hr.center().y, &format!("@{user_id}"), &hf, tok::DIM);
    ui.add_space(0.7 * tok::REM);
    let (rr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rr, 0, common::SEPARATOR);
    ui.add_space(0.7 * tok::REM);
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
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if !who.user_id.is_empty() {
            let name = if who.username.is_empty() { &who.user_id } else { &who.username };
            whoami(ui, name, &who.user_id, who.is_admin);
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
        // `<div style="height:1px;background:#2c2a28;margin:.2rem 0 .6rem">`: 10 px of margin
        // already follows the row above, then the rule, then 12 px.
        let (rr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(rr, 0, common::SEPARATOR);
        ui.add_space(0.6 * tok::REM);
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

/// Greedy word wrap at `width`, the way the browser breaks a line: at a space (which is dropped) or
/// right after a hyphen that is followed by a letter (which stays on the line it ends).
fn wrap_words(painter: &egui::Painter, text: &str, font: &FontId, width: f32) -> Vec<String> {
    // (piece, followed by a space)
    let mut pieces: Vec<(String, bool)> = Vec::new();
    let mut word = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c == ' ' {
            pieces.push((std::mem::take(&mut word), true));
            continue;
        }
        word.push(c);
        if c == '-' && chars.get(i + 1).is_some_and(|n| n.is_alphabetic()) && word.chars().count() > 1 {
            pieces.push((std::mem::take(&mut word), false));
        }
    }
    pieces.push((word, false));
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut joint = false;
    for (piece, space_after) in pieces {
        let cand = if cur.is_empty() { piece.clone() } else { format!("{cur}{}{piece}", if joint { " " } else { "" }) };
        if cur.is_empty() || emoji::text_width(painter, &cand, font, tok::TEXT) <= width {
            cur = cand;
        } else {
            lines.push(std::mem::replace(&mut cur, piece));
        }
        joint = space_after;
    }
    lines.push(cur);
    lines
}

/// The height of one line of help text: 19 px, or what a fallback font's taller glyph makes of it
/// (measured in the original: a colour emoji 23, `☰` 22, the shield 32, `▤` 41).
fn help_line_h(line: &str) -> f32 {
    let mut h: f32 = 0.95 * tok::REM;
    for c in line.chars() {
        let v = match c {
            '\u{1F6E1}' => 32.0,
            '\u{25A4}' => 41.0,
            '\u{2630}' => 22.0,
            '\u{2753}' | '\u{2728}' => 23.0,
            c if (c as u32) >= 0x1F300 => 23.0,
            _ => 0.0,
        };
        h = h.max(v);
    }
    h
}

/// Where the text of a help line sits in its box: the middle of a plain 19 px line, and for a line
/// stretched by a fallback glyph the browser's own baseline, measured against the original.
fn help_text_cy(line_h: f32) -> f32 {
    match line_h as i32 {
        22 => 13.0,
        23 => 12.5,
        32 => 15.0,
        41 => 14.5,
        _ => line_h / 2.0,
    }
}

/// `.grouplbl`: 0.72 rem, 1 px letter spacing, upper case, dim.
fn paint_spaced(painter: &egui::Painter, x: f32, cy: f32, text: &str, font: &FontId, color: Color32) {
    let mut cx = x;
    emoji::record_text(painter, x, cy, &text.to_uppercase(), font);
    for ch in text.to_uppercase().chars() {
        cx += emoji::paint_text(painter, cx, cy, &ch.to_string(), font, color) + 1.0;
    }
}

/// Where the browser's rounding of a description run parts from ours, measured over every row of both help shots
/// (the key column needs none).
const ROW_TEXT_NUDGE: f32 = 0.3;

/// One `#pa-help-body .row`: a 9.5 rem key column and the description, 0.6 rem apart, padding
/// .32 / .1 rem, a 1 px rule under it. Each column wraps at its own width.
fn help_row(ui: &mut Ui, key: &str, desc: &str, snap: f32, nudge: f32, drift: &mut f32) {
    let font = FontId::proportional(0.95 * tok::REM);
    let pad_x = 0.1 * tok::REM;
    let pad_y = 0.32 * tok::REM;
    let key_w = 9.5 * tok::REM;
    let width = ui.available_width();
    let desc_w = width - 2.0 * pad_x - key_w - 0.6 * tok::REM;
    let painter = ui.painter().clone();
    let k_lines = wrap_words(&painter, key, &font, key_w);
    let d_lines = wrap_words(&painter, desc, &font, desc_w);
    let total = |ls: &[String]| ls.iter().map(|l| help_line_h(l)).sum::<f32>();
    let content = total(&k_lines).max(total(&d_lines));
    let (row, _) = ui.allocate_exact_size(Vec2::new(width, content + 2.0 * pad_y + 1.0), Sense::hover());
    // The browser lays rows out in 1/64 px units (6.4 px of padding is 6.390625), egui in 1/16:
    // a row is 0.016 px shorter there, which adds up to a third of a pixel over the panel and
    // decides which way the key column's text rounds. `drift` is that sum, kept for the keys.
    let key_drift = if nudge != 0.0 { *drift } else { 0.0 };
    *drift -= row.height() - (content + 2.0 * (pad_y * 64.0).floor() / 64.0 + 1.0);
    // The description's baseline sits a pixel lower than the key's in the browser (measured in
    // both the top and the end state of the panel).
    let draw = |x: f32, dy: f32, lines: &[String], color: Color32| {
        let mut y = row.top() + snap + pad_y + dy;
        for l in lines {
            let h = help_line_h(l);
            // A line stretched by ☰ sits a pixel higher in the description column than in the key column.
            let up = if color != tok::LINK && l.contains('\u{2630}') { 1.0 } else { 0.0 };
            emoji::paint_text(&painter, x, y + help_text_cy(h) - up, l, &font, color);
            y += h;
        }
    };
    draw(row.left() + pad_x, key_drift, &k_lines, tok::LINK);
    draw(row.left() + pad_x + key_w + 0.6 * tok::REM, -nudge, &d_lines, Color32::from_rgb(0xd7, 0xd9, 0xda));
    ui.painter().rect_filled(
        egui::Rect::from_min_size(egui::pos2(row.left(), row.bottom() - 1.0), Vec2::new(width, 1.0)),
        0,
        common::SEPARATOR,
    );
}

fn draw_help(mut contexts: EguiContexts, mut panels: ResMut<Panels>) -> Result {
    let mut open = panels.is_open(ids::HELP);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    kit::popover(ctx, ids::HELP, "Controls", true, &mut open, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // The browser scrolls by whole pixels, so every row keeps the fraction it has in the content;
        // ours scrolls by a fraction, which this takes back out.
        let origin = ui.cursor().top();
        let snap = origin.round() - origin;
        // Only measured with the content at rest at the top; at the far end the browser's own scroll
        // limit is a fraction and the rows land the other way (menus-help-end: no nudge fits).
        let nudge = if origin >= ui.clip_rect().top() - 0.5 { ROW_TEXT_NUDGE } else { 0.0 };
        let mut drift = 0.0;
        for (title, rows) in HELP_SECTIONS {
            // `.grouplbl`: margin .7 rem .15 rem .25 rem; 14.4 px type on a 15 px line.
            ui.add_space(0.7 * tok::REM);
            let font = FontId::proportional(0.72 * tok::REM);
            let (lr, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), if title.contains('\u{2630}') { 16.0 } else { 15.0 }),
                Sense::hover(),
            );
            // The browser snaps the line box to a whole pixel by rounding; the label sits mid-box.
            let cy = if lr.top().fract() < 0.5 { lr.top() + 7.5 } else { lr.top().floor() + 8.5 } + f32::from(title.contains('\u{2630}'));
            paint_spaced(ui.painter(), lr.left() + 0.15 * tok::REM, cy, title, &font, tok::DIM);
            ui.add_space(0.25 * tok::REM);
            for (k, v) in *rows {
                help_row(ui, k, v, snap, nudge, &mut drift);
            }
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
