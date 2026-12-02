//! Drawing the overlay: header, six tabs, the toast line and the tab bodies. Every decision is a
//! call into [`AdminState`]; this file only lays state out as the admin page does
//! (`client/src/admin/main.ts`, its stylesheet in [`crate::chrome`]).

use std::collections::BTreeSet;

use egui::{
    Align, Area, Color32, Context, CornerRadius, CursorIcon, Frame, Id, Key, Layout, Margin, Order,
    Pos2, Rect, Role, Sense, Shadow, Stroke, Ui, UiBuilder, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{BACKDROP, ButtonKind, RichText, SelectLook, TextHost, select, select_item};
use pa_text::Align as TAlign;

use crate::chrome::{
    self, CELL_PAD, ERR, INPUT_H, InputSpec, LINE, LOCK, PROBLEM, STATUS_OFF, WARN_TEXT, act_width,
    badge, body_row, bold, caps, code, hairline_box, head_row, header_button, heading, input,
    paint_field, para, rich, text, text_width, tick_row, widths,
};
use crate::lint::status_text;
use crate::model::{AdminZone, MeetingRoom};
use crate::state::{ADMINS_ONLY, AdminState, Body, Cabinets, OIDC_KEYS, ZoneDetail, source_line};
use crate::ui_util::button;
use crate::widgets::{AutocompleteOpts, login_autocomplete_in, zone_admins, zone_password};
use crate::{Intent, Tab};

/// The error colour of the toast (`#f0a6a2`).
pub const TOAST_ERR: Color32 = ERR;

/// The page's type sizes (`.92rem` cells, `.85rem` buttons and toast, `.88rem` list rows).
const CELL: f32 = 18.4;
const SMALL: f32 = 16.0;
/// A card's body text (`.muted` inherits the page's 1 rem).
const BODY: f32 = 20.0;

/// The dropdown of the page: `select{padding:.4rem .55rem;font-size:.9rem}`, both bevels, and the
/// browser's own chevron (the skin's `.pa-select` strips it, the page's `select` does not).
const PAGE_SELECT: SelectLook = SelectLook {
    height: 40.0,
    pad_x: 0.55 * REM,
    radius: 0.35 * REM,
    bottom_bevel: true,
    font: 18.0,
    chevron: true,
};
/// The width of a role dropdown: its longest entry, `Admin`.
const SELECT_W: f32 = 77.0;

/// Column shares of each table, read off the page's auto layout for its usual content.
const USERS_COLS: [f32; 6] = [114.8, 155.7, 109.1, 61.0, 147.4, 602.0];
const ZONES_COLS: [f32; 4] = [136.4, 185.8, 193.6, 674.2];
const FIELDS_COLS: [f32; 3] = [301.1, 246.7, 583.2];
const MEMBERS_COLS: [f32; 3] = [302.0, 416.3, 410.7];
const ROOMS_COLS: [f32; 7] = [103.6, 102.8, 224.5, 224.5, 105.9, 160.9, 267.9];

/// The overlay.
pub struct AdminOverlay;

impl AdminOverlay {
    /// Draws the overlay (and any confirm or prompt above it) and returns what it asks for.
    /// Esc and a click on the backdrop close it, but never while a dialog is open above it.
    pub fn show(ctx: &Context, state: &mut AdminState) -> Vec<Intent> {
        let mut out = state.start();
        let esc = !state.dialog_open() && ctx.input(|i| i.key_pressed(Key::Escape));
        let screen = ctx.content_rect();
        let w = (64.0 * REM).min(screen.width() * 0.94);
        let h = (50.0 * REM)
            .min(screen.height() * 0.90)
            .min(screen.height() * 0.94);
        let modal = egui::Modal::new(Id::unique("pa-admin/overlay"))
            .backdrop_color(BACKDROP)
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(DEEP_INSET)
                    .corner_radius(0.7 * REM)
                    .show(ui, |ui| {
                        ui.set_width(w);
                        ui.set_height(h);
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        shell(ui, state, &mut out);
                    });
            });
        let backdrop = modal.backdrop_response.clicked() && !state.dialog_open();
        if esc || backdrop {
            out.push(Intent::Close);
        }
        let mut kit = Vec::new();
        state.modals.show(ctx, &mut kit);
        out.extend(kit.into_iter().map(Intent::Kit));
        out.extend(state.poll_dialogs());
        if let Some(d) = state.next_flash_end() {
            ctx.request_repaint_after(d);
        }
        out
    }
}

fn shell(ui: &mut Ui, st: &mut AdminState, out: &mut Vec<Intent>) {
    let w = ui.available_width();
    // Header: `padding:.7rem 1.1rem`, brand, spacer, Close, Sign out, a hairline under it.
    let (head, _) = ui.allocate_exact_size(vec2(w, 73.0), Sense::hover());
    let top = CornerRadius {
        nw: (0.7 * REM) as u8,
        ne: (0.7 * REM) as u8,
        sw: 0,
        se: 0,
    };
    ui.painter().rect_filled(head, top, SURFACE);
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(head.left(), head.bottom() - 1.0),
            head.right_bottom(),
        ),
        0.0,
        LINE,
    );
    let inner = Rect::from_min_max(
        Pos2::new(head.left() + 22.0, head.top() + 14.0),
        Pos2::new(head.right() - 22.0, head.top() + 58.0),
    );
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt("pa-admin/head")
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c.spacing_mut().item_spacing.x = 16.0;
    heading(&mut c, "🛡 Administration", 21.0, TEXT);
    c.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        if header_button(ui, "Sign out", "Sign out").clicked() {
            out.push(Intent::SignOut);
        }
        if header_button(ui, "✕ Close", "Close").clicked() {
            out.push(Intent::Close);
        }
    });
    // Tabs: `padding:.7rem 1.1rem 0`, `gap:.3rem`.
    let (tabs, _) = ui.allocate_exact_size(vec2(w, 55.0), Sense::hover());
    ui.painter().rect_filled(tabs, 0.0, SURFACE);
    let mut x = tabs.left() + 22.0;
    for t in Tab::ALL {
        let (rect, clicked) = tab_button(ui, tabs, x, t.title(), st.tab == t);
        x = rect.right() + 6.0;
        if clicked && st.tab != t {
            out.extend(st.select_tab(t));
        }
    }
    // Toast: one line, replaced each time, never auto-cleared. 24 px empty, as tall as its line
    // and padding (29 px) once it says something.
    let toast_h = if st.toast.is_some() { 29.0 } else { 24.0 };
    let (toast, _) = ui.allocate_exact_size(vec2(w, toast_h), Sense::hover());
    if let Some(t) = &st.toast {
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-admin/toast")
                .max_rect(Rect::from_min_size(
                    Pos2::new(toast.left() + 22.0, toast.top() + 6.0),
                    vec2(w - 44.0, 17.0),
                ))
                .layout(Layout::left_to_right(Align::Min)),
        );
        text(&mut c, &t.text, 17.0, if t.err { TOAST_ERR } else { DIM });
    }
    egui::ScrollArea::vertical()
        .id_salt("pa-admin/body")
        .auto_shrink(false)
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: 22,
                    right: 22,
                    top: 8,
                    bottom: 40,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    body(ui, st, out);
                });
        });
}

/// A tab: flat text, `padding:.5rem .8rem`, a 2 px accent underline on the active one. Returns its
/// rectangle and whether it was clicked.
fn tab_button(ui: &mut Ui, strip: Rect, x: f32, label: &str, on: bool) -> (Rect, bool) {
    const FONT: f32 = 19.0;
    let host = TextHost::of(ui.ctx());
    let color = if on { TEXT } else { DIM };
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        FONT,
        FONT,
        color,
        None,
        TAlign::Start,
    );
    let (tw, th) = layout.size();
    let rect = Rect::from_min_size(
        Pos2::new(x, strip.top() + 14.0),
        vec2(tw.ceil() + 32.0, 41.0),
    );
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("pa-admin/tab", label)),
        Sense::click(),
    );
    resp.widget_info(|| {
        let mut w = WidgetInfo::labeled(Role::Tab, true, label);
        w.selected = Some(on);
        w
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    host.paint(
        ui.painter(),
        Pos2::new(rect.left() + 16.0, rect.top() + 10.0 + (FONT - th) / 2.0),
        &layout,
        None,
    );
    if on {
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.bottom() - 2.0),
                rect.right_bottom(),
            ),
            0.0,
            PRIMARY,
        );
    }
    (rect, resp.clicked())
}

/// `.pa-adm-card`: 1 px hairline, radius 0.7 rem, padding 1 rem 1.1 rem, an `h2` with 0.8 rem under
/// it, 1 rem between cards.
fn card(ui: &mut Ui, title: &str, f: impl FnOnce(&mut Ui)) {
    let w = ui.available_width();
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(0.7 * REM)
        .inner_margin(Margin {
            left: 22,
            right: 22,
            top: 20,
            bottom: 20,
        })
        .show(ui, |ui| {
            ui.set_width(w - 46.0);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            if !title.is_empty() {
                heading(ui, title, 20.0, TEXT);
                ui.add_space(16.0);
            }
            f(ui);
        });
    ui.add_space(20.0);
}

fn body(ui: &mut Ui, st: &mut AdminState, out: &mut Vec<Intent>) {
    match st.body {
        Body::Loading => {}
        Body::Forbidden => card(ui, "", |ui| {
            text(ui, ADMINS_ONLY, 20.0, TEXT);
        }),
        Body::Ready => match st.tab {
            Tab::Users => users_tab(ui, st, out),
            Tab::Zones => zones_tab(ui, st, out),
            Tab::Meetings => meetings_tab(ui, st, out),
            Tab::Arcade => arcade_tab(ui, st, out),
            Tab::Quotes => quotes_tab(ui, st, out),
            Tab::SignIn => signin_tab(ui, st, out),
        },
    }
}

/// A role dropdown showing `current` (an index into `Admin`, `User`); returns the picked index.
fn role_select(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    names: [&str; 2],
    current: usize,
) -> Option<usize> {
    let mut picked = None;
    let r = select(ui, salt, names[current], SELECT_W, PAGE_SELECT, |ui| {
        for (i, n) in names.iter().enumerate() {
            if select_item(ui, i == current, n) {
                picked = Some(i);
            }
        }
    });
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
    picked.filter(|i| *i != current)
}

// ---- Users -----------------------------------------------------------------------------------

fn users_tab(ui: &mut Ui, st: &mut AdminState, out: &mut Vec<Intent>) {
    card(ui, "Create account", |ui| {
        let w = ui.available_width();
        let (strip, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-admin/create")
                .max_rect(strip)
                .layout(Layout::left_to_right(Align::Center)),
        );
        c.spacing_mut().item_spacing.x = 10.0;
        input(
            &mut c,
            &mut st.create.0,
            InputSpec {
                placeholder: "login id",
                id: Some(Id::unique("pa-admin/create-id")),
                ..InputSpec::default()
            },
            196.0,
        );
        input(
            &mut c,
            &mut st.create.1,
            InputSpec {
                placeholder: "password",
                password: true,
                id: Some(Id::unique("pa-admin/create-pw")),
                ..InputSpec::default()
            },
            228.0,
        );
        // The order of the options is the order of `ROLE_LABEL`: User first when creating.
        if let Some(i) = role_select(
            &mut c,
            "pa-admin/create-role",
            "Role",
            ["User", "Admin"],
            st.create.2,
        ) {
            st.create.2 = i;
        }
        if button(&mut c, "Create", ButtonKind::Primary, true).clicked() {
            out.extend(st.create_user());
        }
    });
    let users = st.users.clone();
    card(ui, &format!("Accounts · {}", users.len()), |ui| {
        let cols = widths(ui.available_width(), &USERS_COLS);
        head_row(
            ui,
            &cols,
            &["Login", "Role", "Password", "2FA", "Status", "Actions"],
        );
        for u in &users {
            body_row(
                ui,
                ("user", &u.user_id),
                &cols,
                61.0,
                Sense::hover(),
                |i, c| match i {
                    0 => {
                        text(
                            c,
                            &format!("{}{}", u.user_id, if u.is_admin() { " ★" } else { "" }),
                            CELL,
                            TEXT,
                        );
                    }
                    1 => {
                        let sel = usize::from(!u.is_admin());
                        if let Some(p) = role_select(
                            c,
                            ("pa-admin/role", &u.user_id),
                            &format!("Role of {}", u.user_id),
                            ["Admin", "User"],
                            sel,
                        ) {
                            out.extend(
                                st.set_role(&u.user_id, if p == 0 { "admin" } else { "user" }),
                            );
                        }
                    }
                    2 => {
                        text(c, if u.has_password { "set" } else { "—" }, CELL, DIM);
                    }
                    3 => {
                        text(c, if u.totp { "on" } else { "—" }, CELL, DIM);
                    }
                    4 => {
                        if u.disabled {
                            text(c, "⛔ disabled", CELL, STATUS_OFF);
                        } else {
                            text(c, "active", CELL, DIM);
                        }
                    }
                    _ => {
                        if button(c, "Reset password", ButtonKind::Normal, true).clicked() {
                            st.prompt_reset_password(&u.user_id);
                        }
                        if u.totp && button(c, "Reset 2FA", ButtonKind::Danger, true).clicked() {
                            st.prompt_reset_totp(&u.user_id);
                        }
                        let (label, kind) = if u.disabled {
                            ("Enable", ButtonKind::Normal)
                        } else {
                            ("Disable", ButtonKind::Danger)
                        };
                        if button(c, label, kind, true).clicked() {
                            out.extend(st.toggle_disabled(u));
                        }
                        if button(c, "Delete", ButtonKind::Danger, true).clicked() {
                            st.prompt_delete_user(&u.user_id);
                        }
                    }
                },
            );
        }
    });
}

// ---- Zones -----------------------------------------------------------------------------------

enum ZAct {
    Take,
    SetOwner(String),
    Clear,
    TogglePrivate,
    AclAdd(String),
    AclRemove(String),
    CabSave(String),
    CabReset(String),
}

fn zones_tab(ui: &mut Ui, st: &mut AdminState, out: &mut Vec<Intent>) {
    card(ui, "Zones", |ui| {
        para(
            ui,
            "Click a zone to manage its owner, password, privacy, and access list. A password locks a zone — anyone but admins and its zone-admins must enter it; making it private is a stronger, identity-based lock (an access list instead of a shared secret). Ownership can be taken, transferred or cleared by an admin at any time.",
            BODY,
            DIM,
        );
    });
    let zones = st.zones.clone();
    card(ui, &format!("Zones · {}", zones.len()), |ui| {
        let total = ui.available_width();
        let cols = widths(total, &ZONES_COLS);
        head_row(ui, &cols, &["", "Zone", "Owner", "Status"]);
        for z in &zones {
            let open = st.open_zone.as_ref().is_some_and(|d| d.zone_id == z.id);
            let resp = body_row(
                ui,
                ("zone", &z.id),
                &cols,
                53.0,
                Sense::click(),
                |i, c| match i {
                    0 => {
                        text(c, if open { "▾" } else { "▸" }, CELL, DIM);
                    }
                    1 => {
                        text(c, &z.label, CELL, TEXT);
                    }
                    2 => {
                        text(c, z.owner_name.as_deref().unwrap_or("(none)"), CELL, DIM);
                    }
                    _ => {
                        c.spacing_mut().item_spacing.x = 8.0;
                        if z.locked {
                            badge(c, "🔒 password");
                        }
                        if z.private {
                            badge(c, "🔐 private");
                        }
                        if !z.locked && !z.private {
                            badge(c, "open");
                        }
                    }
                },
            );
            if resp.clicked() {
                out.extend(st.toggle_zone(&z.id));
            }
            if st.open_zone.as_ref().is_some_and(|d| d.zone_id == z.id) {
                zone_detail(ui, st, z, total, out);
            }
        }
    });
}

/// The detail row: `background:var(--panel2)`, padding 1 rem 1.1 rem, a 2 px rule under it.
fn zone_detail(ui: &mut Ui, st: &mut AdminState, z: &AdminZone, total: f32, out: &mut Vec<Intent>) {
    let Some(mut d) = st.open_zone.take() else {
        return;
    };
    let mut acts: Vec<ZAct> = Vec::new();
    let ac = st.ac_users();
    let shown = Frame::new()
        .fill(INSET)
        .inner_margin(Margin {
            left: 22,
            right: 22,
            top: 20,
            bottom: 22,
        })
        .show(ui, |ui| {
            ui.set_width(total - 44.0);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let inner = ui.available_width();
            // Field | Value | Actions
            let cols = widths(inner, &FIELDS_COLS);
            head_row(ui, &cols, &["Field", "Value", "Actions"]);
            let me = st.me.as_ref().map(|m| m.0.clone());
            let mut cancel_transfer = false;
            let mut menu_anchor: Option<Rect> = None;
            body_row(
                ui,
                ("owner", &z.id),
                &cols,
                58.0,
                Sense::hover(),
                |i, c| match i {
                    0 => {
                        text(c, "Owner", CELL, TEXT);
                    }
                    1 => {
                        if let Some(draft) = d.transfer.as_mut() {
                            login_autocomplete_in(
                                c,
                                &ac,
                                draft,
                                &AutocompleteOpts {
                                    id: Some(Id::unique(("pa-admin/transfer", &z.id))),
                                    placeholder: "login id".into(),
                                    max_utf16: None,
                                    width: Some(228.0),
                                },
                                true,
                            );
                        } else {
                            text(c, z.owner_name.as_deref().unwrap_or("(none)"), CELL, TEXT);
                        }
                    }
                    _ => {
                        if let Some(draft) = d.transfer.as_ref() {
                            if button(c, "Set owner", ButtonKind::Primary, true).clicked() {
                                acts.push(ZAct::SetOwner(draft.clone()));
                            }
                            if button(c, "Cancel", ButtonKind::Normal, true).clicked() {
                                cancel_transfer = true;
                            }
                        } else {
                            let r = button(c, "⋮ Actions", ButtonKind::Primary, true);
                            if r.clicked() {
                                d.menu_open = !d.menu_open;
                            }
                            menu_anchor = Some(r.rect);
                        }
                    }
                },
            );
            if cancel_transfer {
                d.transfer = None;
            }
            if let (true, Some(anchor)) = (d.menu_open, menu_anchor) {
                owner_menu(ui.ctx(), &mut d, z, me.as_deref(), anchor, &mut acts);
            }
            body_row(
                ui,
                ("privacy", &z.id),
                &cols,
                58.0,
                Sense::hover(),
                |i, c| match i {
                    0 => {
                        text(c, "Privacy", CELL, TEXT);
                    }
                    1 => {
                        text(
                            c,
                            if z.private { "🔐 private" } else { "public" },
                            CELL,
                            DIM,
                        );
                    }
                    _ => {
                        let label = if z.private {
                            "Make public"
                        } else {
                            "Make private"
                        };
                        if button(c, label, ButtonKind::Primary, true).clicked() {
                            acts.push(ZAct::TogglePrivate);
                        }
                    }
                },
            );
            section(ui, "Password");
            block(ui, Some((13, 16)), |ui| {
                out.extend(zone_password(ui, &mut d.password));
            });
            section(ui, "Zone admins");
            block(ui, Some((13, 16)), |ui| {
                out.extend(zone_admins(ui, &mut d.admins, &ac));
            });
            if z.private {
                section(ui, "Who has access");
                block(ui, None, |ui| members_block(ui, &mut d, &ac, &mut acts));
            }
            section(ui, "Arcade cabinets");
            block(ui, Some((13, 16)), |ui| {
                cabinets_block(ui, st, &mut d, &z.id, &mut acts);
            });
        });
    let r = shown.response.rect;
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(r.left(), r.bottom() - 2.0), r.right_bottom()),
        0.0,
        LINE,
    );
    st.open_zone = Some(d);
    for a in acts {
        match a {
            ZAct::Take => out.extend(st.take_ownership(z)),
            ZAct::SetOwner(input) => out.extend(st.set_owner(z, &input)),
            ZAct::Clear => out.extend(st.clear_owner(z)),
            ZAct::TogglePrivate => out.extend(st.toggle_private(z)),
            ZAct::AclAdd(input) => out.extend(st.acl_add(&z.id, &input)),
            ZAct::AclRemove(u) => out.extend(st.acl_remove(&z.id, &u)),
            ZAct::CabSave(k) => out.extend(st.save_cabinet(&z.id, &k)),
            ZAct::CabReset(k) => out.extend(st.reset_cabinet(&z.id, &k)),
        }
    }
}

/// `.section-title`: 0.75 rem, upper case, letter-spacing .5 px, 1.1 rem above and 0.4 rem below.
fn section(ui: &mut Ui, title: &str) {
    ui.add_space(22.0);
    caps(ui, title, 15.0, DIM, 0.5, true);
    ui.add_space(8.0);
}

/// `.table-block`: a 1 px hairline, radius 0.6 rem, optionally padded (`.65rem .8rem`).
fn block(ui: &mut Ui, pad: Option<(i8, i8)>, f: impl FnOnce(&mut Ui)) {
    let w = ui.available_width();
    let (py, px) = pad.unwrap_or((0, 0));
    Frame::new()
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(0.6 * REM)
        .inner_margin(Margin::symmetric(px + 1, py + 1))
        .show(ui, |ui| {
            ui.set_width(w - 2.0 - 2.0 * f32::from(px));
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            f(ui);
        });
}

/// The owner's `⋮ Actions` menu (`.menu-dropdown`): 11 rem wide at least, right-aligned under the
/// button with 4 px between, entries padded 0.55 by 0.8 rem. The danger entry keeps the page's
/// `button.danger` fill, which `.menu-item` does not override.
fn owner_menu(
    ctx: &Context,
    d: &mut ZoneDetail,
    z: &AdminZone,
    me: Option<&str>,
    anchor: Rect,
    acts: &mut Vec<ZAct>,
) {
    const W: f32 = 220.0;
    let take_ok = me.is_some() && z.owner_id.as_deref() != me;
    let has_owner = z.owner_id.is_some();
    let pos = Pos2::new((anchor.right() - W).max(4.0), anchor.bottom() + 4.0);
    let area = Area::new(Id::unique(("pa-admin/owner-menu", &z.id)))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            Frame::new()
                .fill(SURFACE)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(0.5 * REM)
                .shadow(Shadow {
                    offset: [0, 10],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(102),
                })
                .show(ui, |ui| {
                    ui.set_width(W - 2.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    if menu_item(ui, "👑 Take ownership", take_ok, false, false).clicked() {
                        acts.push(ZAct::Take);
                        d.menu_open = false;
                    }
                    if menu_item(ui, "🔁 Transfer owner…", true, false, false).clicked() {
                        d.transfer = Some(String::new());
                        d.menu_open = false;
                    }
                    if menu_item(ui, "✕ Clear owner", has_owner, true, true).clicked() {
                        acts.push(ZAct::Clear);
                        d.menu_open = false;
                    }
                });
        });
    let dismissed = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !area.response.rect.contains(p) && !anchor.contains(p))
    });
    if dismissed {
        d.menu_open = false;
    }
}

/// One `.menu-item`: 0.88 rem type, padding 0.55 by 0.8 rem.
fn menu_item(ui: &mut Ui, label: &str, enabled: bool, danger: bool, last: bool) -> egui::Response {
    const FONT: f32 = 17.6;
    let host = TextHost::of(ui.ctx());
    let color = if danger { ERR } else { TEXT };
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        FONT,
        FONT,
        color,
        None,
        TAlign::Start,
    );
    let (_, th) = layout.size();
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), 42.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let corner = CornerRadius {
            nw: 0,
            ne: 0,
            sw: if last { 9 } else { 0 },
            se: if last { 9 } else { 0 },
        };
        let p = ui.painter();
        if danger {
            p.rect_filled(rect, corner, DANGER);
            p.rect_filled(
                Rect::from_min_size(rect.min, vec2(rect.width(), 2.0)),
                0.0,
                DANGER_TOP,
            );
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(rect.left(), rect.bottom() - 3.0),
                    rect.right_bottom(),
                ),
                corner,
                DANGER_BOTTOM,
            );
        } else if resp.hovered() && enabled {
            p.rect_filled(rect, corner, INSET);
        }
        let tint = if enabled {
            None
        } else {
            Some(Color32::from_white_alpha(102))
        };
        host.paint(
            p,
            Pos2::new(rect.left() + 16.0, rect.center().y - th / 2.0),
            &layout,
            tint,
        );
    }
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn members_block(
    ui: &mut Ui,
    d: &mut ZoneDetail,
    ac: &[crate::widgets::AcUser],
    acts: &mut Vec<ZAct>,
) {
    // The toolbar above the table: `padding:.55rem .65rem`, the add input taking what the button
    // leaves, a hairline under it.
    let w = ui.available_width();
    let btn_w = act_width(ui, "+ Add to access list");
    let (bar, _) = ui.allocate_exact_size(vec2(w, 61.0), Sense::hover());
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(bar.left(), bar.bottom() - 1.0),
            bar.right_bottom(),
        ),
        0.0,
        LINE,
    );
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt("pa-admin/members-bar")
            .max_rect(Rect::from_min_size(
                Pos2::new(bar.left() + 13.0, bar.top() + 11.0),
                vec2(w - 26.0, 38.0),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    c.spacing_mut().item_spacing.x = 10.0;
    login_autocomplete_in(
        &mut c,
        ac,
        &mut d.acl_draft,
        &AutocompleteOpts {
            id: Some(Id::unique(("pa-admin/acl", &d.zone_id))),
            placeholder: "login id to add".into(),
            max_utf16: None,
            width: Some(w - 26.0 - 10.0 - btn_w),
        },
        true,
    );
    if button(&mut c, "+ Add to access list", ButtonKind::Primary, true).clicked() {
        acts.push(ZAct::AclAdd(d.acl_draft.clone()));
    }
    let Some(m) = d.members.clone() else {
        return;
    };
    let cols = widths(w, &MEMBERS_COLS);
    head_row(ui, &cols, &["Name", "Role", "Actions"]);
    if let Some(o) = &m.owner {
        body_row(ui, "owner", &cols, 42.0, Sense::hover(), |i, c| match i {
            0 => {
                text(
                    c,
                    &format!("{}{}", if o.is_admin { "★ " } else { "" }, o.name),
                    CELL,
                    TEXT,
                );
            }
            1 => {
                text(c, "👑 Owner", CELL, DIM);
            }
            _ => {}
        });
    }
    for a in &m.acl {
        body_row(
            ui,
            ("acl", &a.user_id),
            &cols,
            58.0,
            Sense::hover(),
            |i, c| match i {
                0 => {
                    text(
                        c,
                        &format!("{}{}", if a.is_admin { "★ " } else { "" }, a.name),
                        CELL,
                        TEXT,
                    );
                }
                1 => {
                    text(c, "✓ Access list", CELL, DIM);
                }
                _ => {
                    if button(c, "Remove", ButtonKind::Danger, true).clicked() {
                        acts.push(ZAct::AclRemove(a.user_id.clone()));
                    }
                }
            },
        );
    }
    if m.owner.is_none() && m.acl.is_empty() {
        let (rect, _) = ui.allocate_exact_size(vec2(w, 42.0), Sense::hover());
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-admin/members-empty")
                .max_rect(rect.shrink2(vec2(CELL_PAD, 0.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        text(&mut c, "No one has special access yet.", CELL, DIM);
    }
}

fn cabinets_block(
    ui: &mut Ui,
    st: &AdminState,
    d: &mut ZoneDetail,
    zone: &str,
    acts: &mut Vec<ZAct>,
) {
    let Cabinets::Loaded(rows) = &mut d.cabinets else {
        return;
    };
    if rows.is_empty() {
        text(
            ui,
            "No arcade cabinets in this zone's saved layout.",
            17.0,
            DIM,
        );
        return;
    }
    let n = rows.len();
    for (idx, row) in rows.iter_mut().enumerate() {
        let name = row.cab.label();
        let w = ui.available_width();
        Frame::new()
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(0.5 * REM)
            .inner_margin(Margin::symmetric(15, 12))
            .show(ui, |ui| {
                ui.set_width(w - 2.0 - 28.0);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let (strip, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
                let mut c = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("pa-admin/cab-head", zone, &row.cab.key))
                        .max_rect(strip)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                c.spacing_mut().item_spacing.x = 10.0;
                if button(&mut c, "Edit", ButtonKind::Normal, true).clicked() {
                    row.open = !row.open;
                }
                text(
                    &mut c,
                    &format!(
                        "{}/{} games ({})",
                        row.cab.effective.len(),
                        st.games.len(),
                        if row.cab.override_games.is_some() {
                            "custom"
                        } else {
                            "default"
                        }
                    ),
                    17.0,
                    DIM,
                );
                c.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    text(ui, &format!("🕹 {name}"), 17.0, TEXT);
                });
                if row.open {
                    ui.add_space(12.0);
                    chk_list(ui, &st.games, &mut row.checked);
                    let (strip, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
                    let mut c = ui.new_child(
                        UiBuilder::new()
                            .id_salt(("pa-admin/cab-actions", zone, &row.cab.key))
                            .max_rect(strip)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    c.spacing_mut().item_spacing.x = 16.0;
                    if button(&mut c, "Save", ButtonKind::Primary, true).clicked() {
                        acts.push(ZAct::CabSave(row.cab.key.clone()));
                    }
                    if button(
                        &mut c,
                        "Use default",
                        ButtonKind::Normal,
                        row.cab.override_games.is_some(),
                    )
                    .clicked()
                    {
                        acts.push(ZAct::CabReset(row.cab.key.clone()));
                    }
                    if let Some(t) = st.flash_of(&format!("cab:{zone}:{}", row.cab.key)) {
                        text(&mut c, t, 17.0, LIVE);
                    }
                }
            });
        if idx + 1 < n {
            ui.add_space(12.0);
        }
    }
}

/// `.chk-list`: the games as browser tick boxes in rows of a hairline box, 0.5 rem apart from what is
/// around it.
fn chk_list(ui: &mut Ui, games: &[crate::ArcadeGame], checked: &mut BTreeSet<String>) {
    const ROW: f32 = 38.0;
    let w = ui.available_width();
    let h = ROW * games.len() as f32 - 1.0 + 2.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h.max(2.0)), Sense::hover());
    hairline_box(ui.painter(), rect, 0.5 * REM, Color32::TRANSPARENT);
    for (i, g) in games.iter().enumerate() {
        let top = rect.top() + 1.0 + ROW * i as f32;
        let last = i + 1 == games.len();
        let row = Rect::from_min_size(
            Pos2::new(rect.left() + 1.0, top),
            vec2(w - 2.0, if last { ROW - 1.0 } else { ROW }),
        );
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt(("pa-admin/chk", &g.id))
                .max_rect(Rect::from_min_max(
                    Pos2::new(row.left() + 14.0, row.top()),
                    Pos2::new(row.right(), row.bottom() - if last { 0.0 } else { 1.0 }),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let mut on = checked.contains(&g.id);
        if tick_row(&mut c, &mut on, &g.title, 17.6, 11.0, row.height() - 1.0).changed() {
            if on {
                checked.insert(g.id.clone());
            } else {
                checked.remove(&g.id);
            }
        }
        if !last {
            ui.painter().rect_filled(
                Rect::from_min_max(
                    Pos2::new(row.left(), row.bottom() - 1.0),
                    row.right_bottom(),
                ),
                0.0,
                LINE,
            );
        }
    }
    ui.add_space(12.0);
}

// ---- Meetings --------------------------------------------------------------------------------

fn meetings_tab(ui: &mut Ui, st: &mut AdminState, out: &mut Vec<Intent>) {
    card(ui, "Meeting rooms", |ui| {
        para(
            ui,
            "Ad-hoc video-call rooms minted from the \"Meeting Room Kiosk\" furniture — anyone with the link (and password, if set) can join at /meet/<slug>, no account needed. Expired rooms are pruned automatically; delete one here to end it early.",
            BODY,
            DIM,
        );
    });
    let rooms = st.rooms.clone();
    card(ui, &format!("Rooms · {}", rooms.len()), |ui| {
        if rooms.is_empty() {
            text(ui, "No meeting rooms have been created yet.", BODY, DIM);
            return;
        }
        let cols = widths(ui.available_width(), &ROOMS_COLS);
        head_row(
            ui,
            &cols,
            &[
                "Owner", "Label", "Created", "Expires", "Password", "Status", "Actions",
            ],
        );
        for m in &rooms {
            meeting_row(ui, st, m, &cols, out);
        }
    });
}

fn meeting_row(
    ui: &mut Ui,
    st: &mut AdminState,
    m: &MeetingRoom,
    cols: &[f32],
    out: &mut Vec<Intent>,
) {
    body_row(
        ui,
        ("room", &m.slug),
        cols,
        58.0,
        Sense::hover(),
        |i, c| match i {
            0 => {
                text(
                    c,
                    &format!(
                        "{}{}",
                        m.owner_name,
                        if m.owner_disabled { " ⛔" } else { "" }
                    ),
                    CELL,
                    TEXT,
                );
            }
            1 => {
                let l = m.label.as_deref().filter(|l| !l.is_empty()).unwrap_or("—");
                text(c, l, CELL, DIM);
            }
            2 => {
                text(c, &crate::fmt_date(m.created_at), CELL, TEXT);
            }
            3 => {
                text(c, &crate::fmt_date(m.expires_at), CELL, TEXT);
            }
            4 => {
                if m.has_password {
                    text(c, "🔒 set", CELL, LOCK);
                } else {
                    text(c, "—", CELL, DIM);
                }
            }
            5 => {
                let status = m.status();
                let color = if status == "active" {
                    TEXT
                } else if m.owner_disabled {
                    STATUS_OFF
                } else {
                    DIM
                };
                text(c, status, CELL, color);
            }
            _ => {
                if button(c, "Copy link", ButtonKind::Normal, true).clicked() {
                    out.extend(st.copy_link(&m.slug));
                }
                if button(c, "Delete", ButtonKind::Danger, true).clicked() {
                    st.prompt_end_room(m);
                }
            }
        },
    );
}

// ---- Arcade ----------------------------------------------------------------------------------

fn arcade_tab(ui: &mut Ui, st: &mut AdminState, out: &mut Vec<Intent>) {
    if !st.arcade_ready() {
        return;
    }
    let games = st.games.clone();
    let flash = st.flash_of("defaults").map(str::to_owned);
    card(ui, "Default games", |ui| {
        para(
            ui,
            "Games a newly placed arcade cabinet offers, unless it's given its own list under a zone's Arcade cabinets section. Saving here immediately updates every cabinet that still follows the default.",
            BODY,
            DIM,
        );
        if games.is_empty() {
            text(ui, "No games in the arcade catalog.", BODY, DIM);
            return;
        }
        ui.add_space(12.0);
        if let Some(set) = st.default_games.as_mut() {
            chk_list(ui, &games, set);
        }
        let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-admin/defaults-actions")
                .max_rect(strip)
                .layout(Layout::left_to_right(Align::Center)),
        );
        c.spacing_mut().item_spacing.x = 16.0;
        if button(&mut c, "Save", ButtonKind::Primary, true).clicked() {
            out.extend(st.save_default_games());
        }
        if let Some(t) = &flash {
            text(&mut c, t, 17.0, LIVE);
        }
    });
}

// ---- Quotes ----------------------------------------------------------------------------------

fn quotes_tab(ui: &mut Ui, st: &mut AdminState, out: &mut Vec<Intent>) {
    let flash = st.flash_of("quotes").map(str::to_owned);
    let Some(q) = st.quotes.as_mut() else {
        return;
    };
    let intro = format!(
        "What every talking object in every zone says between the hours — one line at a random moment every 20 to 60 minutes, each line once before any comes again. One quote per line, at most {} characters (where the speech bubble cuts off). Blank lines are ignored and a line starting with # is a comment. Saving takes effect in every zone at once.",
        q.max_quote
    );
    let mut save = false;
    let mut revert = false;
    card(ui, "Talking-object quotes", |ui| {
        para(ui, &intro, BODY, DIM);
        ui.add_space(14.0);
        let changed = quotes_area(ui, &mut q.text);
        if changed {
            pa_kit::truncate_utf16(&mut q.text, q.max_text);
            q.relint();
        }
        ui.add_space(10.0);
        let problems: Vec<String> = q
            .problems()
            .iter()
            .map(crate::lint::Rejected::display)
            .collect();
        if !problems.is_empty() {
            ui.add_space(4.0);
            for (i, p) in problems.iter().enumerate() {
                if i > 0 {
                    ui.add_space(3.0);
                }
                list_item(ui, p, 17.0, PROBLEM);
            }
            ui.add_space(12.0);
        }
        let dirty = q.dirty();
        let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-admin/quotes-actions")
                .max_rect(strip)
                .layout(Layout::left_to_right(Align::Center)),
        );
        c.spacing_mut().item_spacing.x = 16.0;
        if button(&mut c, "Save", ButtonKind::Primary, q.can_save()).clicked() {
            save = true;
        }
        if button(&mut c, "Revert", ButtonKind::Normal, dirty).clicked() {
            revert = true;
        }
        text(&mut c, &status_text(q.check.count, dirty), BODY, DIM);
        if let Some(t) = &flash {
            text(&mut c, t, 17.0, LIVE);
        }
    });
    if save {
        out.extend(st.save_quotes());
    }
    if revert {
        st.revert_quotes();
    }
}

/// An `li` of `.quote-problems`: a bullet, 1.1 rem in, wrapping inside.
fn list_item(ui: &mut Ui, s: &str, size: f32, color: Color32) {
    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(w, size), Sense::hover());
    ui.painter()
        .circle_filled(Pos2::new(row.left() + 9.0, row.center().y), 2.5, color);
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt(("pa-admin/li", s))
            .max_rect(Rect::from_min_max(
                Pos2::new(row.left() + 22.0, row.top()),
                row.right_bottom(),
            ))
            .layout(Layout::left_to_right(Align::Min)),
    );
    para(&mut c, s, size, color);
}

/// `textarea.quotes`: 22 rem tall at least, 0.88 rem type on a 1.45 line, padding 0.5 by 0.6 rem, the
/// page's input box with the accent border while focused. Returns whether the text changed.
fn quotes_area(ui: &mut Ui, value: &mut String) -> bool {
    const FONT: f32 = 17.6;
    const LINE_H: f32 = FONT * 1.45;
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 22.0 * REM), Sense::hover());
    ui.painter()
        .rect_filled(rect, chrome::radius(0.35 * REM), INSET);
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + 2.0 + 12.0, rect.top() + 2.0 + 10.0),
        Pos2::new(rect.right() - 2.0 - 12.0, rect.bottom() - 2.0 - 10.0),
    );
    let id = Id::unique("pa-admin/quotes-area");
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt("pa-admin/quotes-clip")
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap: f32| {
        let mut job = egui::text::LayoutJob::simple(
            text.as_str().to_owned(),
            egui::FontId::new(FONT, egui::FontFamily::Proportional),
            TEXT,
            wrap,
        );
        for s in &mut job.sections {
            s.format.line_height = Some(LINE_H);
        }
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let r = egui::ScrollArea::vertical()
        .id_salt("pa-admin/quotes-scroll")
        .auto_shrink(false)
        .show(&mut c, |ui| {
            egui::TextEdit::multiline(value)
                .id(id)
                .frame(egui::Frame::NONE)
                .desired_width(inner.width())
                .desired_rows(((inner.height() / LINE_H).floor() as usize).max(1))
                .layouter(&mut layouter)
                .text_color(TEXT)
                .hint_text(
                    egui::RichText::new("# a comment\nThe first quote.\nThe second one.")
                        .color(Color32::from_rgb(0x75, 0x75, 0x75))
                        .size(FONT),
                )
                .show(ui)
        });
    let resp = r.inner.response;
    ui.ctx()
        .accesskit_node_builder(id, |n| n.set_label("Talking-object quotes"));
    paint_field(ui.painter(), rect, 0.35 * REM, resp.has_focus());
    resp.changed()
}

// ---- Sign-in ---------------------------------------------------------------------------------

const OIDC_SPECS: [(&str, &str, &str); 5] = [
    (
        "Issuer URL",
        "https://your-instance.zitadel.cloud",
        "The provider's base URL. Its /.well-known/openid-configuration is what this server reads. https, unless it is localhost.",
    ),
    (
        "Client id",
        "123456789@your_project",
        "The application id from the provider.",
    ),
    ("Redirect URI", "", ""),
    (
        "Scopes",
        "openid profile email",
        "Space-separated. \"openid\" is always included. Scopes decide which claims come back — including the one that carries roles, so if an admin role is mapped below, the scope that delivers it has to be here (in Zitadel that means enabling the project's role assertion, or adding its …:aud scope). Remove it and the next sign-in reports no roles, which revokes admin from everyone but the last one left.",
    ),
    (
        "Admin role",
        "admin",
        "A user with this role in the directory becomes an admin here on their next sign-in — and loses it when the role is taken away. Leave it empty and the directory says nothing about admin: the flag stays whatever it is set to here. The last usable admin is never revoked, so a wrong role name cannot lock everyone out. Zitadel has to be asserting roles for the name to arrive at all (see Scopes above); the server logs the roles it saw on each sign-in.",
    ),
];

fn signin_tab(ui: &mut Ui, st: &mut AdminState, out: &mut Vec<Intent>) {
    let conn_flash = st.flash_of("conn").map(str::to_owned);
    let pres_flash = st.flash_of("pres").map(str::to_owned);
    let Some(o) = st.oidc.as_mut() else {
        return;
    };
    let data = o.data.clone();
    let mut save_conn = false;
    let mut save_pres = false;
    card(ui, "Provider connection", |ui| {
        para(
            ui,
            "Which OpenID Connect provider (Zitadel, Keycloak, …) this world signs people in with. Saved here, these override the server environment and take effect on the next sign-in — nothing to restart. Leave a field empty to use the deployment's own value.",
            BODY,
            DIM,
        );
        if !data.configured {
            warn(
                ui,
                "Single sign-on is off: all three fields below need a value, from here or from the environment. Until then the sign-in screens offer login id + password only.",
            );
        }
        if data.secret.configured && !data.secret.active {
            warn(
                ui,
                "The deployment's client secret is NOT in use, because the issuer or the client id is overridden here. The sign-in then authenticates as a public client with PKCE — which most providers support, but the application must be configured for it. Clear both overrides to use the secret again.",
            );
        }
        let fields = [
            &data.connection.issuer,
            &data.connection.client_id,
            &data.connection.redirect_uri,
            &data.connection.scopes,
            &data.connection.admin_role,
        ];
        for (i, f) in fields.iter().enumerate() {
            let (name, sample, hint_text) = OIDC_SPECS[i];
            let (sample, hint_text) = if i == 2 {
                (
                    format!("https://this-server.example.com{}", data.callback_path),
                    format!(
                        "Must end in {} and be registered with the provider exactly as written here.",
                        data.callback_path
                    ),
                )
            } else {
                (sample.to_owned(), hint_text.to_owned())
            };
            let last = i + 1 == fields.len();
            // `.conn-field`: padding .65rem 0, a hairline under it except on the last.
            let top = ui.cursor().top();
            ui.add_space(13.0);
            caps(ui, name, 15.6, DIM, 0.6, false);
            ui.add_space(6.0);
            let reset = !f.override_value.is_empty() && !f.env.is_empty();
            let width = if reset {
                ui.available_width() - 10.0 - act_width(ui, "Use deployment's")
            } else {
                ui.available_width()
            };
            let (strip, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), INPUT_H), Sense::hover());
            let mut c = ui.new_child(
                UiBuilder::new()
                    .id_salt(("pa-admin/oidc-row", OIDC_KEYS[i]))
                    .max_rect(strip)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            c.spacing_mut().item_spacing.x = 10.0;
            let resp = input(
                &mut c,
                &mut o.inputs[i],
                InputSpec {
                    placeholder: if f.env.is_empty() { &sample } else { &f.env },
                    label: name,
                    id: Some(Id::unique(("pa-admin/oidc", OIDC_KEYS[i]))),
                    ..InputSpec::default()
                },
                width,
            );
            if o.focus == Some(i) {
                resp.request_focus();
                o.focus = None;
            }
            // Only offered when there is something to fall back TO.
            if reset && button(&mut c, "Use deployment's", ButtonKind::Normal, true).clicked() {
                o.inputs[i].clear();
            }
            if !hint_text.is_empty() {
                ui.add_space(5.0);
                para(ui, &hint_text, SMALL, DIM);
            } else {
                ui.add_space(0.0);
            }
            ui.add_space(5.0);
            source(ui, &o.inputs[i], &f.env);
            ui.add_space(13.0);
            if !last {
                let y = ui.cursor().top();
                let x = ui.min_rect().left();
                ui.painter().rect_filled(
                    Rect::from_min_size(Pos2::new(x, y), vec2(ui.available_width(), 1.0)),
                    0.0,
                    LINE,
                );
                ui.add_space(1.0);
            }
            let _ = top;
        }
        let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-admin/conn-actions")
                .max_rect(strip)
                .layout(Layout::left_to_right(Align::Center)),
        );
        c.spacing_mut().item_spacing.x = 16.0;
        if button(
            &mut c,
            "Save connection",
            ButtonKind::Primary,
            !o.saving_conn,
        )
        .clicked()
        {
            save_conn = true;
        }
        if let Some(t) = &conn_flash {
            text(&mut c, t, 17.0, LIVE);
        }
    });
    let env_label = data
        .environment
        .as_ref()
        .map_or_else(|| "Zitadel".to_owned(), |e| e.env_label.clone());
    card(ui, "Sign-in button", |ui| {
        para(
            ui,
            "How the provider is offered on the sign-in screens, in the browser and in the desktop app. Takes effect on the next page load.",
            BODY,
            DIM,
        );
        setting(
            ui,
            "Offer the sign-in button",
            "Shows \"Sign in with …\" on the login, create-account and desktop sign-in screens. Turning it off hides the button; it does not close the flow for anyone holding the link.",
            &mut o.show_button,
        );
        // The label setting: no box, the input inline after its label.
        ui.add_space(12.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), INPUT_H), Sense::hover());
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-admin/label-row")
                .max_rect(row)
                .layout(Layout::left_to_right(Align::Center)),
        );
        c.spacing_mut().item_spacing.x = 0.0;
        text(&mut c, "Button label", CELL, TEXT);
        input(
            &mut c,
            &mut o.label,
            InputSpec {
                placeholder: &env_label,
                label: "Button label",
                max_utf16: Some(data.max_label_length),
                id: Some(Id::unique("pa-admin/oidc-label")),
                ..InputSpec::default()
            },
            228.0,
        );
        ui.add_space(3.0);
        text(
            ui,
            &format!(
                "What the button says: \"Sign in with <label>\". Leave empty to use the server's own setting (\"{env_label}\")."
            ),
            16.4,
            DIM,
        );
        ui.add_space(12.0);
        rule(ui);
        setting(
            ui,
            "Send new visitors straight to the provider",
            "An unauthenticated page visit goes to the provider instead of showing the login page. The password form stays reachable at /login — keep it in mind if the provider is ever down.",
            &mut o.auto_redirect,
        );
        let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-admin/pres-actions")
                .max_rect(strip)
                .layout(Layout::left_to_right(Align::Center)),
        );
        c.spacing_mut().item_spacing.x = 16.0;
        if button(&mut c, "Save", ButtonKind::Primary, !o.saving_pres).clicked() {
            save_pres = true;
        }
        if let Some(t) = &pres_flash {
            text(&mut c, t, 17.0, LIVE);
        }
    });
    card(ui, "Deployment settings", |ui| {
        para(
            ui,
            "Set in the server environment and shown here to check against. Not editable from this panel: each one decides who becomes an admin, or whose existing account a directory username may take over. The client secret is never sent to this page at all.",
            BODY,
            DIM,
        );
        ui.add_space(12.0);
        let secret = if data.secret.configured {
            if data.secret.active {
                "set and in use (confidential client)"
            } else {
                "set, but NOT in use — the connection above is overridden, so the flow is a public/PKCE client"
            }
        } else {
            "not set (public client, PKCE only)"
        };
        kv(ui, "Client secret", secret, true);
        if let Some(e) = &data.environment {
            kv(
                ui,
                "Roles claim",
                &format!(
                    "{} (Zitadel's project-scoped variants are read too)",
                    e.roles_claim
                ),
                false,
            );
            kv(
                ui,
                "Adopt matching accounts",
                if e.claim_existing {
                    "yes — a first sign-in takes over the local account with the same login id"
                } else {
                    "no — a colliding login id gets a new account with a suffix"
                },
                false,
            );
            kv(
                ui,
                "Sign out at provider",
                if e.end_session {
                    "yes — /logout also ends the provider session"
                } else {
                    "no — only the local session is dropped"
                },
                false,
            );
        } else {
            para(
                ui,
                "The environment names no provider at all, so these fall back to their defaults: the standard Zitadel roles claim, and matching local accounts adopted on a first sign-in. Set PIXEL_OIDC_* to change them — see .env.example.",
                BODY,
                DIM,
            );
        }
    });
    if save_conn {
        out.extend(st.save_connection());
    }
    if save_pres {
        out.extend(st.save_presentation());
    }
}

/// `.src`: where a field's current value comes from, with the value in bold.
fn source(ui: &mut Ui, typed: &str, env: &str) {
    let line = source_line(typed, env);
    let t = pa_shared::js::trim(typed);
    let mut rt = RichText::default();
    // `In use: <b>x</b> (overrides the deployment)` / `From the deployment: <b>x</b>`.
    let value = if !t.is_empty() {
        Some(t)
    } else if !env.is_empty() {
        Some(env)
    } else {
        None
    };
    match value.and_then(|v| line.find(v).map(|at| (v, at))) {
        Some((v, at)) => {
            rt.push(&line[..at], pa_text::SpanStyle::default());
            rt.push(v, bold());
            rt.push(&line[at + v.len()..], pa_text::SpanStyle::default());
        }
        None => {
            rt.push(&line, pa_text::SpanStyle::default());
        }
    }
    // The label reads as the plain line (tests and screen readers); the bold run is paint only.
    rich(ui, rt, SMALL, DIM, true);
}

/// `.warn`: a 1 px border in the warn colour, a faint fill of it, 0.7 rem above.
fn warn(ui: &mut Ui, s: &str) {
    ui.add_space(14.0);
    let w = ui.available_width();
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(168, 106, 46, 31))
        .stroke(Stroke::new(1.0, WARN))
        .corner_radius(0.5 * REM)
        .inner_margin(Margin::symmetric(15, 13))
        .show(ui, |ui| {
            ui.set_width(w - 32.0);
            para(ui, s, 17.4, WARN_TEXT);
        });
}

/// One `.setting`: a tick box, its label and a hint under it, padding 0.6 rem, a hairline under it.
fn setting(ui: &mut Ui, title: &str, hint_text: &str, on: &mut bool) {
    ui.add_space(12.0);
    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(w, 39.0), Sense::hover());
    // The box sits 0.2 rem below the top of the row; the body starts after 0.6 rem of gap.
    let box_at = Rect::from_min_size(Pos2::new(row.left(), row.top() + 4.0), vec2(13.0, 13.0));
    let resp = ui.interact(
        Rect::from_min_max(
            row.min,
            Pos2::new(
                row.left() + 25.0 + text_width(ui, title, CELL),
                row.top() + 22.0,
            ),
        ),
        ui.scope_id().with(("pa-admin/setting", title)),
        Sense::click(),
    );
    if resp.clicked() {
        *on = !*on;
    }
    let checked = *on;
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, checked, title));
    chrome::tick_box(ui, box_at, checked);
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt(("pa-admin/setting-body", title))
            .max_rect(Rect::from_min_max(
                Pos2::new(row.left() + 25.0, row.top()),
                row.right_bottom(),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    c.spacing_mut().item_spacing = vec2(0.0, 0.0);
    c.add_space(1.0);
    text(&mut c, title, CELL, TEXT);
    c.add_space(4.0);
    text(&mut c, hint_text, 16.4, DIM);
    ui.add_space(12.0);
    rule(ui);
}

fn rule(ui: &mut Ui) {
    let y = ui.cursor().top();
    ui.painter().rect_filled(
        Rect::from_min_size(
            Pos2::new(ui.min_rect().left(), y),
            vec2(ui.available_width(), 1.0),
        ),
        0.0,
        LINE,
    );
    ui.add_space(1.0);
}

/// One row of `.kv`: a 14 rem key column, 0.8 rem, the value in the browser's monospace.
fn kv(ui: &mut Ui, key: &str, value: &str, first: bool) {
    if !first {
        ui.add_space(7.0);
    }
    let w = ui.available_width();
    let val_w = w - 280.0 - 16.0;
    let val_lines = {
        let host = TextHost::of(ui.ctx());
        let mut t = RichText::default();
        t.push(value, code());
        let l = host.layout(ui.ctx(), &t, 17.0, 23.0, TEXT, Some(val_w), TAlign::Start);
        l.size().1.ceil().max(23.0)
    };
    let (row, _) = ui.allocate_exact_size(vec2(w, val_lines), Sense::hover());
    let mut k = ui.new_child(
        UiBuilder::new()
            .id_salt(("pa-admin/kv-key", key))
            .max_rect(Rect::from_min_size(row.min, vec2(280.0, 23.0)))
            .layout(Layout::left_to_right(Align::Min)),
    );
    k.add_space(0.0);
    text(&mut k, key, 17.6, DIM);
    let mut v = ui.new_child(
        UiBuilder::new()
            .id_salt(("pa-admin/kv-val", key))
            .max_rect(Rect::from_min_max(
                Pos2::new(row.left() + 296.0, row.top()),
                row.right_bottom(),
            ))
            .layout(Layout::left_to_right(Align::Min)),
    );
    let mut t = RichText::default();
    t.push(value, code());
    rich(&mut v, t, 17.0, TEXT, true);
}
