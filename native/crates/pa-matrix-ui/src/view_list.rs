//! The root of the panel: the body dispatch, the room list with its tabs, filter, invitations and
//! rows (MATRIX-37, 39, 40, 41), the three dialogs of the foot and the preferences.

use egui::{
    Align, Color32, Frame, Layout, Margin, Rect, Role, ScrollArea, Sense, Ui, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{ButtonKind, FieldLayout, KitIntent, TextField, btn, seg_sized};
use pa_matrix_model::vm::{Membership, RoomRowVm};
use pa_matrix_session::Intent as S;
use pa_matrix_session::storage::DevicePrefs;
use pa_matrix_session::views::encryption_dialogs;
use pa_matrix_timeline::fmt::fmt_relative;

use crate::env::PanelEnv;
use crate::intent::Intent;
use crate::join::{is_mxid, parse_join};
use crate::model::{Tab, display_name, invite_line, list_model};
use crate::nav::View;
use crate::panel::{MatrixPanel, SEARCH_DEBOUNCE_SECS};
use crate::texts;
use crate::widgets::{
    avatar, back_bar, bevel_button, check_row, grouplbl, grouplbl_colored, list_row, notice, para,
    remote,
};

/// A `.pa-list-row`'s box: `padding:0.5rem 0.15rem; gap:0.55rem`, and `0.35rem 0.1rem; 0.4rem` in a
/// compact window (`.pa-compact .pa-list-row`).
#[derive(Clone, Copy)]
struct RowBox {
    pad_x: f32,
    pad_y: f32,
    gap: f32,
}

impl RowBox {
    fn of(compact: bool) -> RowBox {
        if compact {
            RowBox {
                pad_x: 2.0,
                pad_y: 7.0,
                gap: 8.0,
            }
        } else {
            RowBox {
                pad_x: 3.0,
                pad_y: 10.0,
                gap: 11.0,
            }
        }
    }

    /// A room row: the 2.1 rem avatar and its borders, between the paddings, and the 1 px rule.
    fn room_h(self) -> f32 {
        2.0 * self.pad_y + 46.0 + 1.0
    }

    /// An invitation: the row wraps, so the two answers (37 px) sit under the avatar.
    fn invite_h(self) -> f32 {
        self.room_h() + self.gap + 37.0
    }

    /// The row's content box, under its padding and above the rule.
    fn inner(self, rect: Rect) -> Rect {
        Rect::from_min_max(
            rect.min + vec2(self.pad_x, self.pad_y),
            egui::pos2(rect.right() - self.pad_x, rect.bottom() - self.pad_y - 1.0),
        )
    }
}
/// A row's `<small>`: the browser's `smaller` of the 20 px row (16.67 px).
const SMALL_FONT: f32 = 16.7;

/// `#pa-mx > section` padding: `0.6rem 0.7rem 0.8rem`, and `0.45rem 0.5rem 0.6rem` compact.
pub(crate) fn section_margin(compact: bool) -> Margin {
    if compact {
        Margin {
            left: 10,
            right: 10,
            top: 9,
            bottom: 12,
        }
    } else {
        Margin {
            left: 14,
            right: 14,
            top: 12,
            bottom: 16,
        }
    }
}

/// `.mx-badge`: 24 px tall, measured 36 px wide for one digit, `padding:0 0.3rem`, 0.7 rem digits.
fn badge_width(ui: &Ui, n: u32) -> f32 {
    (crate::look::text_w(ui, &n.to_string(), 14.0, false) + 12.0).max(36.0)
}

/// The unread badge: muted grey, the primary red when a message mentions you.
fn paint_badge(ui: &Ui, r: Rect, n: u32, highlight: bool) {
    if highlight {
        pa_kit::bevel_colored(ui.painter(), r, 12.0, PRIMARY, PRIMARY_TOP, PRIMARY_BOTTOM);
    } else {
        ui.painter().rect_filled(r, 12.0, SEGMENT_ON);
    }
    let t = n.to_string();
    let w = crate::look::text_w(ui, &t, 14.0, false);
    crate::look::paint_text(
        ui,
        egui::pos2(r.center().x - w / 2.0, r.center().y - 7.0),
        &t,
        14.0,
        if highlight { Color32::WHITE } else { MUTED },
        false,
    );
}

/// `.mx-subhead` of a page that names itself: the `◀` button (46.4 x 40) and the title at the
/// type size of the page, padded `0.5rem 0.6rem`, a 2 px rule under it and the 1 px `#2c2a28`
/// glow above that. Returns true when `◀` was pressed.
pub(crate) fn subhead_bar(
    ui: &mut Ui,
    compact: bool,
    back_name: &str,
    icon: Option<crate::widgets::TitleIcon>,
    title: &str,
) -> bool {
    let (pad_x, pad_y, gap) = if compact {
        (9.0, 8.0, 7.0)
    } else {
        (12.0, 10.0, 10.0)
    };
    let h = 2.0 * pad_y + 40.0 + BORDER_WIDTH;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(
        Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - BORDER_WIDTH),
            rect.right_bottom(),
        ),
        0.0,
        BORDER,
    );
    p.rect_filled(
        Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - BORDER_WIDTH - 1.0),
            egui::pos2(rect.right(), rect.bottom() - BORDER_WIDTH),
        ),
        0.0,
        pa_kit::SEPARATOR,
    );
    let b = Rect::from_min_size(rect.min + vec2(pad_x, pad_y), vec2(46.4, 40.0));
    let resp = ui.interact(b, ui.scope_id().with("mx-subhead-back"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, back_name));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    crate::widgets::paint_back(ui, b, resp.hovered());
    let mut x = (b.right() + gap).ceil();
    let x0 = x;
    let Some(icon) = icon else {
        crate::look::paint_text(
            ui,
            egui::pos2(x, b.center().y - 10.0),
            title,
            20.0,
            TEXT,
            false,
        );
        return resp.on_hover_text(back_name).clicked();
    };
    x += crate::widgets::paint_title_icon(ui, egui::pos2(x, b.center().y), icon);
    // The page's title is read as the original's one text: the pictogram and its words.
    let name = format!("{} {title}", icon.glyph());
    crate::look::announce(
        ui,
        Rect::from_min_max(
            egui::pos2(x0, b.top()),
            egui::pos2(rect.right(), b.bottom()),
        ),
        &name,
    );
    crate::look::paint_glyph(
        ui,
        egui::pos2(x, b.center().y - 10.0 + 1.0),
        title,
        20.0,
        TEXT,
    );
    resp.on_hover_text(back_name).clicked()
}

/// One of the views that is a `<section>` of the window: padded `0.6rem 0.7rem 0.8rem`, its blocks
/// `0.5rem` apart, and scrolling as a whole when they do not fit.
pub(crate) fn section_page<R>(ui: &mut Ui, compact: bool, body: impl FnOnce(&mut Ui) -> R) -> R {
    let gap = if compact { 8.0 } else { 10.0 };
    // Chromium's classic scroll bar: 15 px, nothing around it.
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.bar_width = 15.0;
    scroll.bar_inner_margin = 0.0;
    scroll.bar_outer_margin = 0.0;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(section_margin(compact))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = vec2(0.0, gap);
                    body(ui)
                })
                .inner
        })
        .inner
}

impl MatrixPanel {
    pub(crate) fn show_body(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        if !self.signed_in {
            Frame::new()
                .inner_margin(section_margin(compact))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let intents = crate::chrome::login_form(
                        ui,
                        &self.login,
                        &mut self.login_drafts,
                        &mut self.login_local,
                    );
                    out.extend(intents.into_iter().map(Intent::Session));
                });
            return;
        }
        let strip = crate::chrome::strip(ui, &self.strip);
        for i in strip {
            match i {
                S::OpenEncryption => self.nav.toggle_root_view(View::Encryption),
                S::OpenNotifications => self.nav.toggle_root_view(View::Notifications),
                other => out.push(Intent::Session(other)),
            }
        }
        match self.nav.top().view {
            View::Rooms => self.view_rooms(ui, env, compact, out),
            View::Room => self.view_room(ui, env, compact, out),
            View::Members => self.view_members(ui, env, compact, out),
            View::Media => self.view_media(ui, env, compact, out),
            View::Threads => self.view_threads(ui, env, compact, out),
            View::Info => self.view_info(ui, env, compact, out),
            View::NewDm => self.view_new_dm(ui, env, compact, out),
            View::NewGroup => self.view_new_group(ui, compact, out),
            View::Join => self.view_join(ui, compact, out),
            View::Encryption => self.view_encryption(ui, out),
            View::Notifications => self.view_notifications(ui, compact, out),
        }
    }

    fn view_encryption(&mut self, ui: &mut Ui, out: &mut Vec<Intent>) {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Frame::new().inner_margin(Margin::same(10)).show(ui, |ui| {
                    let intents = encryption_dialogs(ui, &self.encryption, &mut self.enc_drafts);
                    for i in intents {
                        match i {
                            S::Back => self.go_root(),
                            other => out.push(Intent::Session(other)),
                        }
                    }
                });
            });
    }

    // ---- the room list ------------------------------------------------------------------

    fn view_rooms(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        let model = list_model(&self.rooms, self.tab, &self.filter);
        // `#pa-mx > section{gap:0.5rem}` (0.4 rem compact) between the four blocks.
        let gap = if compact { 8.0 } else { 10.0 };
        Frame::new()
            .inner_margin(section_margin(compact))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                let people = format!("People ({})", model.people);
                let groups = format!("Groups ({})", model.groups);
                let sel = usize::from(self.tab == Tab::Groups);
                // `.mx-rooms-head`: the tabs take what `✓ Read all` leaves, which is offered while
                // any joined room (in either tab) has something unread. Invitations are not rooms
                // you can read yet.
                let any_unread = self.rooms.iter().any(|r| {
                    r.membership == Membership::Join && (r.unread > 0 || r.highlight > 0)
                });
                let show_read_all = any_unread || self.read_all.busy;
                let (btn_w, btn_gap) = if show_read_all { (116.0, 8.0) } else { (0.0, 0.0) };
                let head = ui.available_rect_before_wrap();
                let seg_rect = Rect::from_min_size(
                    head.min,
                    vec2((head.width() - btn_w - btn_gap).max(40.0), head.height()),
                );
                let picked = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(seg_rect), |ui| {
                        seg_sized(
                            ui,
                            &[people.as_str(), groups.as_str()],
                            sel,
                            19.0,
                            37.0,
                            &[],
                        )
                    })
                    .inner;
                if let Some(i) = picked {
                    self.tab = if i == 0 { Tab::People } else { Tab::Groups };
                }
                if show_read_all {
                    let seg_h = 37.0 + 2.0 * (4.0 + BORDER_WIDTH);
                    let r = Rect::from_min_size(
                        egui::pos2(head.right() - btn_w, head.top()),
                        vec2(btn_w, seg_h),
                    );
                    let busy = self.read_all.busy;
                    let label = if busy { texts::READ_ALL_BUSY } else { texts::READ_ALL };
                    let resp = bevel_button(ui, r, label, ButtonKind::Normal, 17.0, !busy);
                    resp.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, !busy, texts::READ_ALL_NAME)
                    });
                    if resp.on_hover_text(texts::READ_ALL_NAME).clicked() && !busy {
                        self.read_all.busy = true;
                        self.read_all.err.clear();
                        out.push(Intent::MarkAllRead);
                    }
                }
                // `.pa-seg{margin-bottom:0.85rem}` and the gap.
                ui.add_space(17.0 + gap);
                if !self.read_all.err.is_empty() {
                    crate::chrome::err_box(ui, &self.read_all.err);
                    ui.add_space(gap);
                }
                let field = TextField {
                    placeholder: texts::FILTER_PLACEHOLDER.to_owned(),
                    max_utf16: None,
                    password: false,
                    label: texts::FILTER_NAME.to_owned(),
                };
                field.show_look(
                    ui,
                    &mut self.filter,
                    pa_kit::FieldLayout::default(),
                    crate::chrome::INPUT,
                );
                ui.add_space(gap);
                // `.mx-rooms-foot`: `padding-top:0.3rem`, the wide button (52 px), 0.5 rem, a row of 40.
                let foot_h = 6.0 + 52.0 + 10.0 + 40.0;
                let avail = ui.available_rect_before_wrap();
                let list = Rect::from_min_max(
                    avail.min,
                    egui::pos2(
                        avail.right(),
                        (avail.bottom() - foot_h - gap).max(avail.top()),
                    ),
                );
                let foot =
                    Rect::from_min_max(egui::pos2(avail.left(), list.bottom() + gap), avail.max);
                ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
                    // Chromium's classic scroll bar, with its track and arrows.
                    let area = ui.max_rect();
                    pa_matrix_timeline::ui_util::classic_scroll_area(
                        ui,
                        area,
                        ScrollArea::vertical().auto_shrink([false, false]),
                        |ui, viewport| {
                            ui.set_width(ui.available_width());
                            self.rooms_list(ui, env, compact, &model, viewport, out);
                        },
                    );
                });
                ui.scope_builder(egui::UiBuilder::new().max_rect(foot), |ui| {
                    self.rooms_foot(ui);
                });
                ui.allocate_rect(foot, Sense::hover());
            });
    }

    fn rooms_foot(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let wide = Rect::from_min_size(egui::pos2(r.left(), r.top() + 6.0), vec2(r.width(), 52.0));
        if bevel_button(ui, wide, texts::NEW_CHAT, ButtonKind::Primary, 20.0, true).clicked() {
            self.dm_view_opened();
            self.nav.push_root_view(View::NewDm);
        }
        let half = (r.width() - 10.0) / 2.0;
        let y = wide.bottom() + 10.0;
        let a = Rect::from_min_size(egui::pos2(r.left(), y), vec2(half, 40.0));
        let b = Rect::from_min_size(egui::pos2(r.left() + half + 10.0, y), vec2(half, 40.0));
        if bevel_button(ui, a, texts::NEW_GROUP, ButtonKind::Normal, 17.0, true).clicked() {
            self.group.name.clear();
            self.group.alias.clear();
            self.group.err.clear();
            self.nav.push_root_view(View::NewGroup);
        }
        if bevel_button(ui, b, texts::JOIN_ROOM, ButtonKind::Normal, 17.0, true).clicked() {
            self.join.err.clear();
            self.nav.push_root_view(View::Join);
        }
    }

    fn rooms_list(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        model: &crate::model::ListModel,
        viewport: egui::Rect,
        out: &mut Vec<Intent>,
    ) {
        let origin_y = ui.min_rect().top();
        if self.strip.status == pa_matrix_session::ConnStatus::Syncing && self.rooms.is_empty() {
            // Three empty `.pa-list-row`s at 40 % opacity: padding and the rule, no content.
            for _ in 0..3 {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
                ui.painter().rect_filled(
                    Rect::from_min_max(
                        egui::pos2(rect.left(), rect.bottom() - 1.0),
                        rect.right_bottom(),
                    ),
                    0.0,
                    pa_kit::SEPARATOR.gamma_multiply(0.4),
                );
            }
            return;
        }
        if !model.invites.is_empty() {
            grouplbl_colored(
                ui,
                &texts::invitations_label(model.invites.len()),
                HIGHLIGHT,
            );
            for room in &model.invites {
                self.invite_row(ui, env, compact, room, out);
                if let Some(e) = self.invite_error.get(&room.room_id) {
                    ui.add_space(10.0);
                    crate::chrome::err_box(ui, e);
                }
            }
            // An invitation is something to show: nothing follows it when the tab is empty.
            if model.rows.is_empty() {
                return;
            }
            grouplbl(
                ui,
                if self.tab == Tab::People {
                    "People"
                } else {
                    "Groups"
                },
                false,
            );
        }
        if model.rows.is_empty() {
            if !self.filter.is_empty() {
                notice(ui, &texts::no_rooms_match(&self.filter));
            } else if model.pool_empty && self.tab == Tab::People {
                notice(ui, texts::NO_ROOMS_YET);
                let r = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 52.0));
                ui.allocate_rect(r, Sense::hover());
                if bevel_button(ui, r, texts::NEW_CHAT, ButtonKind::Primary, 20.0, true).clicked() {
                    self.dm_view_opened();
                    self.nav.push_root_view(View::NewDm);
                }
            } else {
                notice(ui, texts::NO_ROOMS_YET);
            }
            return;
        }
        let here = self.nav.current_room().map(str::to_owned);
        // Only the rows in view are built (a list of hundreds is a list of a dozen per frame).
        let n = model.rows.len();
        let rh = RowBox::of(compact).room_h();
        let y0 = ui.cursor().top() - origin_y;
        let first = (((viewport.top() - y0) / rh).floor().max(0.0) as usize).min(n);
        let last = ((((viewport.bottom() - y0) / rh).ceil().max(0.0) as usize) + 2).min(n);
        ui.add_space(first as f32 * rh);
        for room in &model.rows[first..last] {
            let resp = self.room_row(
                ui,
                env,
                compact,
                room,
                here.as_deref() == Some(&room.room_id),
            );
            if resp.clicked() {
                self.open_room(&room.room_id);
                ui.ctx().request_repaint();
            }
        }
        ui.add_space((n - last) as f32 * rh);
        let _ = out;
    }

    fn lock_warn(&self) -> bool {
        self.strip.crypto.lock_is_warning()
    }

    /// What a row's `<small>` says: the lock of an encrypted room, else how long ago.
    fn small_text(&self, env: &PanelEnv<'_>, room: &RoomRowVm) -> Option<(String, Color32)> {
        if room.encrypted {
            let warn = self.lock_warn();
            Some(("\u{1f512}".to_owned(), if warn { WARN } else { DIM }))
        } else if room.last_ts > 0 {
            let t = fmt_relative(
                i64::try_from(room.last_ts).unwrap_or(0),
                env.now_ms,
                env.clock,
            );
            Some((t, DIM))
        } else {
            None
        }
    }

    /// One `.pa-list-row.mx-room` (67 px): avatar, name over preview, the time, the badge.
    fn room_row(
        &self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        room: &RoomRowVm,
        here: bool,
    ) -> egui::Response {
        let b = RowBox::of(compact);
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), b.room_h()), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, display_name(room)));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        let inner = b.inner(rect);
        ui.painter().rect_filled(
            Rect::from_min_max(
                egui::pos2(rect.left(), rect.bottom() - 1.0),
                rect.right_bottom(),
            ),
            0.0,
            pa_kit::SEPARATOR,
        );
        let tex = room
            .avatar_mxc
            .as_deref()
            .and_then(|m| env.host.mxc_picture(m));
        crate::widgets::avatar_box(
            ui,
            Rect::from_min_size(inner.min, vec2(46.0, 46.0)),
            0.35 * REM,
            16.0,
            &room.room_id,
            display_name(room),
            tex,
        );
        // The flex row: avatar, main (grows), `<small>` (at most 40 %, 28 % compact), badge.
        let gap = b.gap;
        let mut right = inner.right();
        if room.unread > 0 {
            let w = badge_width(ui, room.unread);
            let b = Rect::from_min_size(
                egui::pos2(right - w, inner.center().y - 12.0),
                vec2(w, 24.0),
            );
            paint_badge(ui, b, room.unread, room.highlight > 0);
            ui.interact(b, resp.id.with("badge"), Sense::hover())
                .widget_info(|| {
                    WidgetInfo::labeled(Role::Label, true, texts::unread_name(room.unread))
                });
            right -= w + gap;
        }
        let small = self.small_text(env, room);
        let cap = inner.width() * if compact { 0.28 } else { 0.4 };
        if let Some((t, color)) = &small {
            let w = crate::look::text_w(ui, t, SMALL_FONT, false).min(cap);
            let at = egui::pos2(right - w, inner.center().y - 6.5);
            if room.encrypted {
                // The lock names itself: its tooltip is what a screen reader hears.
                let warn = self.lock_warn();
                let lr = Rect::from_min_size(at, vec2(w, 17.0));
                crate::look::paint_glyph(ui, at, t, SMALL_FONT, *color);
                let r = ui.interact(lr, resp.id.with("lock"), Sense::hover());
                r.widget_info(|| WidgetInfo::labeled(Role::Label, true, texts::lock_title(warn)));
                r.on_hover_text(texts::lock_title(warn));
            } else {
                crate::look::paint_line(ui, at, t, SMALL_FONT, *color, false, w);
            }
            right -= w + gap;
        } else {
            right -= gap;
        }
        let main_x = inner.left() + 46.0 + gap;
        let main_w = (right - main_x).max(8.0);
        let (name_color, bold) = if here {
            (HIGHLIGHT, false)
        } else if room.unread > 0 {
            (TEXT_BRIGHT, true)
        } else {
            (Color32::from_rgb(0xf0, 0xee, 0xea), false) // `.pa-list-row .nm` #f0eeea
        };
        if compact {
            let at = egui::pos2(main_x, inner.center().y - 10.0);
            crate::look::paint_line(ui, at, display_name(room), 20.0, name_color, bold, main_w);
        } else {
            let at = egui::pos2(main_x, inner.top() + 4.0);
            crate::look::paint_line(ui, at, display_name(room), 20.0, name_color, bold, main_w);
            crate::look::paint_line(
                ui,
                egui::pos2(main_x, at.y + 22.0),
                &room.preview,
                16.0,
                DIM,
                false,
                main_w,
            );
        }
        resp.on_hover_text(display_name(room))
    }

    /// An invitation (`.mx-room.mx-invite`): avatar, who, and the two answers on a line of their own.
    fn invite_row(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        room: &RoomRowVm,
        out: &mut Vec<Intent>,
    ) {
        let busy = self.invite_busy.contains(&room.room_id);
        let line = invite_line(room);
        let b = RowBox::of(compact);
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), b.invite_h()), Sense::hover());
        let inner = b.inner(rect);
        ui.painter().rect_filled(
            Rect::from_min_max(
                egui::pos2(rect.left(), rect.bottom() - 1.0),
                rect.right_bottom(),
            ),
            0.0,
            pa_kit::SEPARATOR,
        );
        let tex = room
            .avatar_mxc
            .as_deref()
            .and_then(|m| env.host.mxc_picture(m));
        crate::widgets::avatar_box(
            ui,
            Rect::from_min_size(inner.min, vec2(46.0, 46.0)),
            0.35 * REM,
            16.0,
            &room.room_id,
            display_name(room),
            tex,
        );
        // The row's own `<small>` is empty for an invitation, but it still takes its gap.
        let main_x = inner.left() + 46.0 + b.gap;
        let main_w = (inner.right() - b.gap - main_x).max(8.0);
        let nm = egui::pos2(main_x, inner.top() + 4.0);
        crate::look::paint_line(ui, nm, display_name(room), 20.0, TEXT_BRIGHT, true, main_w);
        crate::look::paint_line(ui, nm + vec2(0.0, 22.0), &line, 16.0, MUTED, false, main_w);
        // `.mx-inv-acts`: padding-left 2.65 rem, two equal buttons 0.5 rem apart.
        let y = inner.top() + 46.0 + b.gap;
        let x0 = inner.left() + 53.0;
        let w = (inner.right() - x0 - 10.0) / 2.0;
        let a = Rect::from_min_size(egui::pos2(x0, y), vec2(w, 37.0));
        let d = Rect::from_min_size(egui::pos2(x0 + w + 10.0, y), vec2(w, 37.0));
        let accept = bevel_button(ui, a, texts::ACCEPT, ButtonKind::Primary, 17.0, !busy).clicked();
        let decline =
            bevel_button(ui, d, texts::DECLINE, ButtonKind::Danger, 17.0, !busy).clicked();
        if (accept || decline) && !busy {
            self.invite_busy.insert(room.room_id.clone());
            self.invite_error.remove(&room.room_id);
            out.push(if accept {
                Intent::Accept {
                    room_id: room.room_id.clone(),
                    inviter_id: room.inviter_id.clone(),
                    is_direct: room.invite_is_direct,
                }
            } else {
                Intent::Decline {
                    room_id: room.room_id.clone(),
                }
            });
        }
        let _ = Membership::Invite;
    }

    // ---- new chat (MATRIX-87) -----------------------------------------------------------

    fn dm_view_opened(&mut self) {
        // The input and the results persist between openings; nothing to reset.
    }

    /// Focuses `id` once, on the frame after its view was entered (`showView` focuses the field).
    fn focus_entry(&mut self, ui: &Ui, id: egui::Id) {
        if self.focus_field == 0 {
            return;
        }
        // Asked on a few frames until the field really has it: a request made before the widget
        // existed is withdrawn by egui at the end of that pass.
        if ui.memory(|m| m.has_focus(id)) {
            self.focus_field = 0;
        } else {
            self.focus_field -= 1;
            ui.memory_mut(|m| m.request_focus(id));
            ui.ctx().request_repaint();
        }
    }

    fn view_new_dm(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        let mut chosen: Option<String> = None;
        let id = egui::Id::unique("pa-matrix-ui/dm-search");
        section_page(ui, compact, |ui| {
            if back_bar(ui, texts::BACK_TO_CHATS) {
                self.go_root();
            }
            let field = TextField {
                placeholder: texts::DM_SEARCH_PLACEHOLDER.to_owned(),
                max_utf16: None,
                password: false,
                label: texts::DM_SEARCH_PLACEHOLDER.to_owned(),
            };
            let before = self.dm.input.clone();
            self.focus_entry(ui, id);
            field.show_look(
                ui,
                &mut self.dm.input,
                FieldLayout {
                    id: Some(id),
                    width: None,
                },
                crate::chrome::INPUT,
            );
            if self.dm.input != before {
                self.dm.edited_at = Some(self.now_secs);
            }
            // The 300 ms debounce, then one request per settled term; stale answers are discarded.
            if let Some(at) = self.dm.edited_at {
                let due = at + SEARCH_DEBOUNCE_SECS;
                if self.now_secs >= due {
                    self.dm.edited_at = None;
                    let term = pa_matrix_timeline::js::trim(&self.dm.input).to_owned();
                    self.dm.seq += 1;
                    if term.is_empty() {
                        self.dm.results.clear();
                        self.dm.searching = false;
                        self.dm.error.clear();
                    } else if term != self.dm.answered || self.dm.results.is_empty() {
                        self.dm.searching = true;
                        self.dm.error.clear();
                        out.push(Intent::SearchUsers {
                            term: term.clone(),
                            seq: self.dm.seq,
                        });
                    }
                    self.dm.answered = term;
                } else if env.window_visible {
                    let ms = ((due - self.now_secs) * 1000.0).ceil().max(1.0);
                    out.push(Intent::Kit(KitIntent::RepaintAfter(ms as u32)));
                }
            }
            let term = pa_matrix_timeline::js::trim(&self.dm.input).to_owned();
            if term.is_empty() {
                para(ui, texts::DM_HINT, 20.0, DIM);
                return;
            }
            let mut rows = 0;
            if is_mxid(&term) {
                rows += 1;
                let label = texts::start_chat_with(&term);
                let (r, ()) = list_row(ui, true, false, |ui| {
                    avatar(ui, 46.0, &term, &term, None);
                    remote(
                        ui,
                        &label,
                        20.0,
                        Color32::from_rgb(0xf0, 0xee, 0xea),
                        false,
                        &mut Vec::new(),
                    );
                });
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
                if r.clicked() && self.dm.starting.is_none() {
                    chosen = Some(term.clone());
                }
            }
            for hit in &self.dm.results {
                rows += 1;
                let starting = self.dm.starting.as_deref() == Some(hit.user_id.as_str());
                list_row(ui, false, false, |ui| {
                    let tex = hit
                        .avatar_mxc
                        .as_deref()
                        .and_then(|m| env.host.mxc_picture(m));
                    avatar(ui, 46.0, &hit.user_id, &hit.display_name, tex);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        remote(
                            ui,
                            &hit.display_name,
                            20.0,
                            Color32::from_rgb(0xf0, 0xee, 0xea),
                            false,
                            &mut Vec::new(),
                        );
                        remote(ui, &hit.user_id, SMALL_FONT, DIM, false, &mut Vec::new());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(self.dm.starting.is_none(), |ui| {
                            let label = if starting {
                                texts::STARTING
                            } else {
                                texts::CHAT
                            };
                            if btn(ui, label, ButtonKind::Normal, false).clicked() {
                                chosen = Some(hit.user_id.clone());
                            }
                        });
                    });
                });
            }
            // error -> Searching… (only without rows) -> No matches.
            if !self.dm.error.is_empty() {
                crate::chrome::err_box(ui, &self.dm.error);
            } else if self.dm.searching && rows == 0 {
                notice(ui, texts::DM_SEARCHING);
            } else if rows == 0 {
                notice(ui, texts::DM_NO_MATCHES);
            }
        });
        if let Some(user) = chosen {
            self.dm.starting = Some(user.clone());
            out.push(Intent::StartChat { user_id: user });
        }
    }

    // ---- new group (MATRIX-88) ----------------------------------------------------------

    fn view_new_group(&mut self, ui: &mut Ui, compact: bool, out: &mut Vec<Intent>) {
        let id = egui::Id::unique("pa-matrix-ui/group-name");
        section_page(ui, compact, |ui| {
            if back_bar(ui, texts::BACK_TO_CHATS) {
                self.go_root();
            }
            let busy = self.group.busy;
            ui.add_enabled_ui(!busy, |ui| {
                // `add_enabled_ui` opens a child ui: the section's block gap goes with it.
                ui.spacing_mut().item_spacing.y = if compact { 8.0 } else { 10.0 };
                self.focus_entry(ui, id);
                TextField {
                    placeholder: "Name".to_owned(),
                    max_utf16: None,
                    password: false,
                    label: "Name".to_owned(),
                }
                .show_look(
                    ui,
                    &mut self.group.name,
                    FieldLayout {
                        id: Some(id),
                        width: None,
                    },
                    crate::chrome::INPUT,
                );
                let sel = usize::from(self.group.public);
                if let Some(i) = seg_sized(ui, &["Private", "Public"], sel, 19.0, 37.0, &[]) {
                    self.group.public = i == 1;
                }
                // `.pa-seg{margin-bottom:0.85rem}`.
                ui.add_space(17.0);
                para(ui, texts::GROUP_HINT, 20.0, DIM);
                if self.group.public {
                    TextField {
                        placeholder: texts::ADDRESS_OPTIONAL.to_owned(),
                        max_utf16: None,
                        password: false,
                        label: texts::ADDRESS_OPTIONAL.to_owned(),
                    }
                    .show_look(
                        ui,
                        &mut self.group.alias,
                        FieldLayout::default(),
                        crate::chrome::INPUT,
                    );
                }
                // No Enter-to-submit: the button only.
                if btn(ui, texts::CREATE, ButtonKind::Primary, true).clicked() {
                    let name = pa_matrix_timeline::js::trim(&self.group.name).to_owned();
                    if name.is_empty() {
                        self.group.err = texts::NAME_REQUIRED.to_owned();
                    } else {
                        self.group.err.clear();
                        self.group.busy = true;
                        let alias = pa_matrix_timeline::js::trim(&self.group.alias).to_owned();
                        out.push(Intent::CreateGroup {
                            name,
                            public: self.group.public,
                            alias: (self.group.public && !alias.is_empty()).then_some(alias),
                        });
                    }
                }
            });
            if !self.group.err.is_empty() {
                crate::chrome::err_box(ui, &self.group.err);
            }
        });
    }

    // ---- join (MATRIX-89) ------------------------------------------------------------------

    fn view_join(&mut self, ui: &mut Ui, compact: bool, out: &mut Vec<Intent>) {
        let id = egui::Id::unique("pa-matrix-ui/join-input");
        let mut go = false;
        let busy = self.join.busy;
        section_page(ui, compact, |ui| {
            if back_bar(ui, texts::BACK_TO_CHATS) {
                self.go_root();
            }
            ui.add_enabled_ui(!busy, |ui| {
                ui.spacing_mut().item_spacing.y = if compact { 8.0 } else { 10.0 };
                self.focus_entry(ui, id);
                let (r, _) = TextField {
                    placeholder: texts::JOIN_PLACEHOLDER.to_owned(),
                    max_utf16: None,
                    password: false,
                    label: texts::JOIN_PLACEHOLDER.to_owned(),
                }
                .show_look(
                    ui,
                    &mut self.join.input,
                    FieldLayout {
                        id: Some(id),
                        width: None,
                    },
                    crate::chrome::INPUT,
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = true;
                }
                para(ui, texts::JOIN_HINT, 20.0, DIM);
                if btn(ui, texts::JOIN, ButtonKind::Primary, true).clicked() {
                    go = true;
                }
            });
            if !self.join.err.is_empty() {
                crate::chrome::err_box(ui, &self.join.err);
            }
        });
        if go && !busy {
            let input = pa_matrix_timeline::js::trim(&self.join.input).to_owned();
            if !input.is_empty() {
                if parse_join(&input).is_none() {
                    self.join.err = texts::JOIN_BAD_INPUT.to_owned();
                } else {
                    self.join.err.clear();
                    self.join.busy = true;
                    out.push(Intent::JoinRoom { input });
                }
            }
        }
    }

    // ---- preferences (MATRIX-93) ------------------------------------------------------------

    fn view_notifications(&mut self, ui: &mut Ui, compact: bool, out: &mut Vec<Intent>) {
        let gap = if compact { 8.0 } else { 10.0 };
        // `.mx-encbody`: `padding:0.6rem 0.7rem 0.8rem` (0.45 / 0.5 / 0.6 compact), its own gap.
        let body = section_margin(compact);
        section_page(ui, compact, |ui| {
            if subhead_bar(
                ui,
                compact,
                texts::BACK_TO_CHATS,
                None,
                texts::NOTIFICATIONS_VIEW_TITLE,
            ) {
                self.go_root();
            }
            Frame::new().inner_margin(body).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(0.0, gap);
                let mut p: DevicePrefs = self.prefs;
                if let Some(v) = check_row(ui, texts::PREF_NOTIFY, p.notify, true) {
                    p.notify = v;
                }
                para(ui, texts::PREF_NOTIFY_HINT, 16.0, DIM);
                // Nothing to say about a notification that never fires.
                if let Some(v) = check_row(ui, texts::PREF_BODY, p.notify_body, p.notify) {
                    p.notify_body = v;
                }
                para(ui, texts::PREF_BODY_HINT, 16.0, DIM);
                // Independent of the switch above: that one governs what this machine shows, this
                // one what it broadcasts.
                if let Some(v) = check_row(ui, texts::PREF_TYPING, p.send_typing, true) {
                    p.send_typing = v;
                }
                para(ui, texts::PREF_TYPING_HINT, 16.0, DIM);
                if p != self.prefs {
                    self.set_prefs(p);
                    out.push(Intent::SetPrefs(p));
                }
            });
        });
    }
}
