//! The room view (header, rail, timeline, composer), the user card and the room-scoped views:
//! members, media overview, threads list and room info (MATRIX-46, 47, 60, 84, 85, 86), plus the
//! toast overlay (MATRIX-95).

use egui::{
    Align, Area, Color32, CursorIcon, Frame, Id, Layout, Margin, Order, Rect, Role, ScrollArea,
    Sense, Stroke, Ui, UiBuilder, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{
    ButtonKind, KitIntent, RichText, TextField, btn, house_label, house_paragraph, thumb,
};
use pa_matrix_model::attach::is_playable_video;
use pa_matrix_session::CryptoState;
use pa_matrix_session::Intent as S;
use pa_matrix_timeline::fmt::{describe_file, fmt_relative};
use pa_matrix_timeline::{FileState, Intent as Tl, MediaState, TimelineCtx, TimelineView};

use crate::env::PanelEnv;
use crate::intent::Intent;
use crate::join::is_mxid;
use crate::media::{MediaKind, overview};
use crate::members::info_facts;
use crate::model::{display_name, rail, rail_count, rail_label};
use crate::nav::View;
use crate::panel::{MatrixPanel, TOAST_SECS};
use crate::texts;
use crate::widgets::{
    avatar, badge, grouplbl, link, list_row, paint_glyph, remote, remote_clipped,
};

impl MatrixPanel {
    /// What opening a view fetches (MATRIX-84, 85, 82, 86); runs once per entry, whether the
    /// frame was pushed by a click or restored at startup.
    pub(crate) fn on_enter(&mut self, view: View, room: Option<&str>, out: &mut Vec<Intent>) {
        let Some(room) = room.map(str::to_owned) else {
            return;
        };
        match view {
            View::Members => {
                self.members.loading = !self.members.cache.contains_key(&room);
                self.members.error.clear();
                self.members.invite_err.clear();
                out.push(Intent::LoadMembers { room_id: room });
            }
            View::Media => {
                self.media.requested.clear();
                self.media.error.clear();
            }
            View::Threads => {
                self.threads.loading = true;
                self.threads.error.clear();
                out.push(Intent::LoadThreads { room_id: room });
            }
            View::Info => out.push(Intent::LoadMeta { room_id: room }),
            _ => {}
        }
    }

    fn push_room_view(&mut self, view: View) {
        self.nav.push_room_view(view);
        self.card = None;
    }

    // ---- the room view -----------------------------------------------------------------------

    pub(crate) fn view_room(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        let top = self.nav.top().clone();
        let room_id = top.room_id.clone().unwrap_or_default();
        let in_thread = top.thread_id.is_some();
        let row = self.row_of(&room_id).cloned();
        let encrypted = row.as_ref().is_some_and(|r| r.encrypted);
        // Only a room the list knows has an encryption state to remember. A room restored at
        // start-up is drawn before the list arrives; counting that as "seen unencrypted" made
        // every encrypted room announce `now end-to-end encrypted` after a restart.
        let just_enabled = row.is_some() && self.note_encryption(&room_id, encrypted);

        let avail = ui.available_rect_before_wrap();
        let crypto = self.strip.crypto;
        // The room notice, by priority (MATRIX-34).
        let notice: Option<&str> = if encrypted && just_enabled {
            Some(pa_matrix_session::texts::ROOM_NOW_ENCRYPTED)
        } else if encrypted && crypto == CryptoState::Locked {
            Some(pa_matrix_session::texts::UNLOCK_TO_READ_OLDER)
        } else if encrypted && crypto == CryptoState::Unavailable {
            Some(pa_matrix_session::texts::ENCRYPTION_UNAVAILABLE_NOTICE)
        } else {
            None
        };
        // The section lays out sideways: the rail down its left edge, the column beside it.
        let rl = (!in_thread).then(|| rail(&self.rooms, &room_id));
        let rail_w = match &rl {
            Some(r) if !r.hidden => rail_width(compact),
            _ => 0.0,
        };
        let rail_rect = Rect::from_min_size(avail.min, vec2(rail_w, avail.height()));
        let col_rect = Rect::from_min_max(avail.min + vec2(rail_w, 0.0), avail.max);
        if let Some(r) = rl.filter(|r| !r.hidden) {
            ui.scope_builder(UiBuilder::new().max_rect(rail_rect), |ui| {
                self.draw_rail(ui, env, &r, &room_id, compact, out);
            });
        }
        ui.scope_builder(UiBuilder::new().max_rect(col_rect), |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            self.room_header(ui, env, compact, &room_id, row.as_ref(), in_thread, out);
            if let Some(n) = notice {
                Frame::new()
                    .inner_margin(Margin::symmetric(compact_gap(compact, 12), 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            house_label(ui, n, 17.0, MUTED);
                            if encrypted
                                && crypto == CryptoState::Locked
                                && link(ui, "Unlock").clicked()
                            {
                                self.nav.push_root_view(View::Encryption);
                                self.enc_drafts.focus_unlock();
                            }
                        });
                    });
            }
            let rest = ui.available_rect_before_wrap();
            ui.scope_builder(UiBuilder::new().max_rect(rest), |ui| {
                self.room_column(
                    ui,
                    env,
                    rest,
                    compact,
                    row.as_ref(),
                    in_thread,
                    crypto,
                    notice.is_some(),
                    out,
                );
            });
        });
    }

    /// A room seen unencrypted in this run that becomes encrypted raises the one-shot notice.
    fn note_encryption(&mut self, room: &str, encrypted: bool) -> bool {
        let seen = self.encryption_seen.get(room).copied();
        self.encryption_seen.insert(room.to_owned(), encrypted);
        if encrypted && seen == Some(false) {
            self.encryption_flip.insert(room.to_owned());
        } else if !encrypted {
            self.encryption_flip.remove(room);
        }
        self.encryption_flip.contains(room)
    }

    #[allow(clippy::too_many_arguments)]
    fn room_column(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        col_rect: Rect,
        compact: bool,
        row: Option<&pa_matrix_model::vm::RoomRowVm>,
        in_thread: bool,
        crypto: CryptoState,
        has_notice: bool,
        out: &mut Vec<Intent>,
    ) {
        let usable = crypto != CryptoState::Unavailable;
        self.composer.usable = usable;
        self.composer.room = (
            row.map(|r| r.name.clone()).unwrap_or_default(),
            row.is_some_and(|r| r.encrypted),
        );
        let mut tl: Vec<Tl> = Vec::new();
        // `.mx-composer`: a 2 px rule above, `padding:0.5rem 0.6rem`, `gap:0.5rem` (0.4 rem and
        // 0.45 rem compact), on the window surface.
        let (pad_x, pad_y, gap) = if compact { (9, 8, 8.0) } else { (12, 10, 10.0) };
        let composer_panel = egui::Panel::bottom("mx-composer")
            .frame(Frame::new().fill(SURFACE).inner_margin(Margin {
                left: pad_x,
                right: pad_x,
                top: pad_y + BORDER_WIDTH as i8,
                bottom: pad_y,
            }))
            .show_separator_line(false)
            .resizable(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(gap, gap);
                if usable {
                    tl.extend(self.composer.show(ui, env.now_ms, col_rect));
                } else {
                    house_paragraph(
                        ui,
                        pa_matrix_session::texts::ENCRYPTION_UNAVAILABLE_COMPOSER,
                        20.0,
                        DIM,
                    );
                }
            });
        let cr = composer_panel.response.rect;
        ui.painter().rect_filled(
            Rect::from_min_size(cr.min, vec2(cr.width(), BORDER_WIDTH)),
            0.0,
            BORDER,
        );
        let warning =
            (crypto == CryptoState::Locked && row.is_some_and(|r| r.encrypted) && !has_notice)
                .then_some(pa_matrix_session::texts::UNLOCK_TO_READ_OLDER);
        let ctx = TimelineCtx {
            own_user: &self.strip.own_mxid,
            in_thread,
            now_ms: env.now_ms,
            clock: env.clock,
            loading: self.feed.loading,
            at_start: self.feed.at_start,
            error: &self.feed.error,
            warning,
            receipts: &self.feed.receipts,
            typing: self.feed.typing.as_deref(),
            composer_usable: usable,
            window_visible: env.window_visible,
            host: env.host,
        };
        tl.extend(TimelineView::show(ui, &mut self.timeline, &ctx));
        self.absorb_timeline(tl, out);
    }

    /// The panel takes what is its own out of the timeline's intents (toasts, the user card,
    /// threads, the composer's reply and edit bars) and forwards the rest.
    pub(crate) fn absorb_timeline(&mut self, intents: Vec<Tl>, out: &mut Vec<Intent>) {
        for i in intents {
            match i {
                Tl::Toast(t) => self.toast(&t),
                Tl::OpenUser(id) => self.toggle_card(id),
                Tl::OpenThread(root) | Tl::ReplyInThread(root) => {
                    if let Some(room) = self.nav.current_room().map(str::to_owned) {
                        self.nav.open_thread(&room, &root);
                    }
                }
                Tl::StartReply(t) => self.composer.start_reply(t),
                Tl::StartEdit { id, body } => self.composer.start_edit(&id, &body),
                Tl::Kit(k) => out.push(Intent::Kit(k)),
                i @ (Tl::Send { .. } | Tl::Reply { .. } | Tl::SendAttachment { .. }) => {
                    self.timeline.pin_to_bottom();
                    out.push(Intent::Timeline(i));
                }
                other => out.push(Intent::Timeline(other)),
            }
        }
    }

    /// `.mx-subhead`: ◀, the chat's picture (or the thread tag), its name, 🔒, and the four buttons
    /// of the room; `padding:0.5rem 0.6rem` (`0.4rem 0.45rem` compact), `gap:0.5rem`, a 2 px rule
    /// below with the 1 px `#2c2a28` line above it.
    #[allow(clippy::too_many_arguments)]
    fn room_header(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        room_id: &str,
        row: Option<&pa_matrix_model::vm::RoomRowVm>,
        in_thread: bool,
        out: &mut Vec<Intent>,
    ) {
        let name = row.map_or_else(|| room_id.to_owned(), |r| display_name(r).to_owned());
        let (thread_unread, thread_hl) = self.thread_unread.get(room_id).copied().unwrap_or((0, 0));
        let joined = row.map_or(0, |r| r.joined_count);
        let encrypted = row.is_some_and(|r| r.encrypted);
        let warn = self.strip.crypto.lock_is_warning();
        let avatar_mxc = row.and_then(|r| r.avatar_mxc.clone());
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
        let cy = rect.top() + pad_y + 20.0;
        let mut back = false;
        let mut view_picture = false;
        let mut goto: Option<View> = None;
        let mut x = rect.left() + pad_x;
        let right_edge = rect.right() - pad_x;

        // The buttons on the right, built from the edge inwards: a button is its glyph plus
        // `padding:0 0.55rem` and the border.
        let glyph_w = |ui: &Ui, s: &str| crate::look::text_w(ui, s, 17.0, false);
        let mut rx = right_edge;
        let mut right_btns: Vec<(Rect, String, String, String, bool, bool, View)> = Vec::new();
        if !in_thread {
            let members = format!("\u{1f465} {joined}");
            let tt = texts::threads_title(thread_unread);
            let specs: [(String, String, String, bool, View); 4] = [
                (
                    "\u{2139}\u{fe0f}".into(),
                    texts::INFO_TITLE.into(),
                    texts::INFO_TITLE.into(),
                    false,
                    View::Info,
                ),
                (
                    members.clone(),
                    members.clone(),
                    members,
                    false,
                    View::Members,
                ),
                (
                    "\u{1f5bc}".into(),
                    texts::MEDIA_NAME.into(),
                    texts::MEDIA_TITLE.into(),
                    false,
                    View::Media,
                ),
                (
                    "\u{1f9f5}".into(),
                    tt.clone(),
                    tt,
                    thread_unread > 0 || thread_hl > 0,
                    View::Threads,
                ),
            ];
            for (glyph, nm, tip, on, view) in specs {
                // Emoji ride a 21.2 px advance in the original; a glyph this build draws from
                // another font keeps its own width.
                let gw = if glyph.starts_with('\u{1f465}') {
                    21.2 + glyph_w(ui, &glyph['\u{1f465}'.len_utf8()..])
                } else if glyph == "\u{1f5bc}" {
                    18.5
                } else {
                    21.2
                };
                let w = 2.0 * BORDER_WIDTH + 22.0 + gw;
                let r = Rect::from_min_size(egui::pos2(rx - w, cy - 20.0), vec2(w, 40.0));
                right_btns.push((r, glyph, nm, tip, on, thread_hl > 0, view));
                rx -= w + gap;
            }
        }
        // ◀
        let back_r = Rect::from_min_size(egui::pos2(x, cy - 20.0), vec2(46.4, 40.0));
        if sub_button(
            ui,
            back_r,
            "\u{25c0}",
            texts::BACK_TO_CHATS_ROOM,
            texts::BACK_TO_CHATS_ROOM,
            false,
        )
        .clicked()
        {
            back = true;
        }
        x += 46.4 + gap;
        if !in_thread {
            let has = avatar_mxc.is_some();
            let r = Rect::from_min_size(egui::pos2(x, cy - 19.0), vec2(38.0, 38.0));
            let resp = ui.interact(
                r,
                ui.scope_id().with("mx-room-av"),
                if has { Sense::click() } else { Sense::hover() },
            );
            let tex = avatar_mxc.as_deref().and_then(|m| env.host.mxc_picture(m));
            crate::widgets::avatar_box_ex(ui, r, 0.35 * REM, 14.0, true, room_id, &name, tex);
            if has {
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, texts::ROOM_PICTURE));
                if resp
                    .on_hover_text(texts::ROOM_PICTURE)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    view_picture = true;
                }
            }
            x += 38.0 + gap;
        } else {
            let r = Rect::from_min_size(egui::pos2(x, cy - 10.0), vec2(24.0, 20.0));
            crate::look::paint_text(ui, r.min, "\u{1f9f5}", 19.0, TEXT, false);
            let resp = ui.interact(r, ui.scope_id().with("mx-thread-tag"), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, texts::THREAD_TAG_NAME));
            resp.on_hover_text(texts::THREAD_TAG_TITLE);
            x += 24.0 + gap;
        }
        // The name takes what the buttons leave (and the lock beside it).
        let lock_w = if encrypted { 25.0 + gap } else { 0.0 };
        let name_w = (rx - x - lock_w).max(8.0);
        let shown = crate::look::ellipsize(ui, &name, 20.0, false, name_w);
        let tip = if in_thread {
            texts::thread_in(&name)
        } else {
            name.clone()
        };
        let nr = Rect::from_min_size(egui::pos2(x, cy - 10.0), vec2(name_w, 20.0));
        crate::look::paint_text(ui, nr.min, &shown, 20.0, TEXT, false);
        ui.interact(nr, ui.scope_id().with("mx-room-name"), Sense::hover())
            .on_hover_text(tip);
        if encrypted {
            let lw = crate::look::text_w(ui, &shown, 20.0, false).min(name_w);
            let lr = Rect::from_min_size(
                egui::pos2(x + name_w.min(lw + gap).max(0.0) + 0.0, cy - 10.0),
                vec2(25.0, 20.0),
            );
            let lr = if lr.right() > rx {
                Rect::from_min_size(egui::pos2(rx - 25.0, cy - 10.0), vec2(25.0, 20.0))
            } else {
                lr
            };
            crate::look::paint_text(
                ui,
                lr.min,
                "\u{1f512}",
                20.0,
                if warn { WARN } else { TEXT },
                false,
            );
            let resp = ui.interact(lr, ui.scope_id().with("mx-room-lock"), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, texts::lock_title(warn)));
            resp.on_hover_text(texts::lock_title(warn));
        }
        for (r, glyph, nm, tip, on, hl, view) in right_btns {
            let resp = sub_button(ui, r, &glyph, &nm, &tip, on);
            if on {
                // `.mx-has-unread::after`: a 0.45 rem dot in the corner, red for a mention.
                let c = egui::pos2(
                    r.right() - BORDER_WIDTH - 2.0 - 4.5,
                    r.top() + BORDER_WIDTH + 2.0 + 4.5,
                );
                ui.painter()
                    .circle_filled(c, 4.5, if hl { PRIMARY } else { LINK });
            }
            if resp.clicked() {
                goto = Some(view);
            }
        }
        if back {
            self.go_back();
            ui.ctx().request_repaint();
        }
        if view_picture && let Some(m) = avatar_mxc {
            out.push(Intent::ViewRoomPicture { mxc: m });
        }
        if let Some(v) = goto {
            self.push_room_view(v);
            ui.ctx().request_repaint();
        }
    }

    // ---- the rail (MATRIX-47) -------------------------------------------------------------------

    /// `.mx-rail`: the chats with the newest messages as bare squares down the left edge.
    fn draw_rail(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        rl: &crate::model::Rail,
        open: &str,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        let _ = out;
        let (pad_t, pad_l, _pad_r, gap) = if compact {
            (7.0, 8.0, 4.0, 6.0)
        } else {
            (9.0, 10.0, 6.0, 7.0)
        };
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, DEEP_INSET);
        ui.painter().rect_filled(
            Rect::from_min_max(
                egui::pos2(full.right() - BORDER_WIDTH, full.top()),
                full.max,
            ),
            0.0,
            BORDER,
        );
        let inner = Rect::from_min_max(
            full.min,
            egui::pos2(full.right() - BORDER_WIDTH, full.bottom()),
        );
        let r = ui.scope_builder(
            UiBuilder::new().max_rect(inner).sense(Sense::hover()),
            |ui| {
                ScrollArea::vertical()
                    .id_salt("mx-rail")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, gap);
                        ui.add_space(pad_t);
                        let marker_x = pad_l - (if compact { 5.6 } else { 7.0 });
                        let next = |ui: &mut Ui, id: egui::Id| -> (Rect, egui::Response) {
                            let (cell, _) =
                                ui.allocate_exact_size(vec2(inner.width(), 46.0), Sense::hover());
                            let rect =
                                Rect::from_min_size(cell.min + vec2(pad_l, 0.0), vec2(46.0, 46.0));
                            let resp = ui.interact(rect, id, Sense::click());
                            (rect, resp)
                        };
                        if rl.invites > 0 {
                            let label = texts::invitations_show(rl.invites);
                            let (rect, resp) = next(ui, ui.scope_id().with("mx-rail-inv"));
                            pa_kit::bevel_colored(
                                ui.painter(),
                                rect,
                                0.35 * REM,
                                PRIMARY,
                                PRIMARY_TOP,
                                PRIMARY_BOTTOM,
                            );
                            // ✉️ in the colour-emoji face: a pale envelope with a blue flap. None of the
                            // bundled colour fonts draws it, so it is drawn.
                            {
                                let c = rect.center() + vec2(0.0, 0.3);
                                let e = Rect::from_center_size(c, vec2(21.7, 14.5));
                                let p = ui.painter();
                                let rim = Color32::from_rgb(0x9f, 0xd0, 0xf0);
                                let line = Stroke::new(1.3, Color32::from_rgb(0x7c, 0xc0, 0xec));
                                p.rect_filled(e, 1.0, Color32::from_rgb(0xf6, 0xfa, 0xfe));
                                p.rect_stroke(
                                    e,
                                    1.0,
                                    Stroke::new(1.0, rim),
                                    egui::StrokeKind::Inside,
                                );
                                let mid = egui::pos2(c.x, e.top() + 8.0);
                                p.line_segment([e.left_top() + vec2(1.0, 1.0), mid], line);
                                p.line_segment([e.right_top() + vec2(-1.0, 1.0), mid], line);
                                p.line_segment(
                                    [
                                        e.left_bottom() + vec2(1.0, -1.0),
                                        egui::pos2(e.left() + 7.0, e.top() + 6.0),
                                    ],
                                    line,
                                );
                                p.line_segment(
                                    [
                                        e.right_bottom() + vec2(-1.0, -1.0),
                                        egui::pos2(e.right() - 7.0, e.top() + 6.0),
                                    ],
                                    line,
                                );
                            }
                            // `.mx-rail-count`: 0.95 rem, the light fill, ringed in the rail's colour.
                            let t = rail_count(rl.invites);
                            // Arial Bold 0.6 rem: 7 px a digit, plus `padding:0 0.15rem`.
                            let tw = 6.7 * t.chars().count() as f32;
                            let cw = (tw + 6.0).max(19.0);
                            let c = Rect::from_min_size(
                                egui::pos2(rect.right() + 4.0 - cw, rect.top() - 4.0),
                                vec2(cw, 19.0),
                            );
                            ui.painter().rect_filled(c.expand(2.0), 11.5, DEEP_INSET);
                            ui.painter().rect_filled(c, 9.5, TEXT);
                            crate::widgets::paint_button_initials(ui, c, &t, 12.0, BORDER);
                            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
                            if resp
                                .on_hover_text(&label)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.go_root();
                            }
                        }
                        for room in &rl.squares {
                            let here = room.room_id == open;
                            let label = rail_label(room);
                            let (rect, resp) =
                                next(ui, ui.scope_id().with(("mx-rail-b", &room.room_id)));
                            let tex = room
                                .avatar_mxc
                                .as_deref()
                                .and_then(|m| env.host.mxc_picture(m));
                            // Inactive squares ride dimmed so the open one, and anything new, reads first.
                            let opacity = if here || room.unread > 0 || resp.hovered() {
                                1.0
                            } else {
                                0.72
                            };
                            // (Not a `ui.scope`: that is a widget and would add a gap of its own.)
                            ui.set_opacity(opacity);
                            crate::widgets::avatar_box_ex(
                                ui,
                                rect,
                                0.35 * REM,
                                16.0,
                                true,
                                &room.room_id,
                                display_name(room),
                                tex,
                            );
                            ui.set_opacity(1.0);
                            // The marker in the gutter: a short bar for "something new here", the full
                            // 1.4 rem in the highlight colour for "you are here".
                            let (mh, mc) = if here {
                                (28.0, HIGHLIGHT)
                            } else if room.unread > 0 {
                                (10.0, TEXT)
                            } else {
                                (0.0, TEXT)
                            };
                            if mh > 0.0 {
                                ui.painter().rect_filled(
                                    Rect::from_center_size(
                                        egui::pos2(
                                            rect.left() - pad_l + marker_x + 2.0,
                                            rect.center().y,
                                        ),
                                        vec2(4.0, mh),
                                    ),
                                    2.0,
                                    mc,
                                );
                            }
                            if here {
                                ui.scroll_to_rect(rect, None);
                            }
                            if room.unread > 0 {
                                // `.mx-rail-dot`: 0.6 rem on the corner, ringed 2 px in the rail's colour.
                                let c = egui::pos2(rect.right() - 3.0, rect.top() + 3.0);
                                ui.painter().circle_filled(c, 8.0, DEEP_INSET);
                                ui.painter().circle_filled(
                                    c,
                                    6.0,
                                    if room.highlight > 0 { PRIMARY } else { MUTED },
                                );
                            }
                            resp.widget_info(|| {
                                let mut i = WidgetInfo::labeled(Role::Button, true, &label);
                                i.selected = Some(here);
                                i
                            });
                            let resp = resp
                                .on_hover_text(&label)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            // The open room's own square does nothing.
                            if resp.clicked() && !here {
                                self.open_room(&room.room_id);
                            }
                        }
                    });
            },
        );
        r.response
            .widget_info(|| WidgetInfo::labeled(Role::Navigation, true, texts::RAIL_NAME));
    }

    // ---- the user card (MATRIX-60) ----------------------------------------------------------

    fn toggle_card(&mut self, user_id: String) {
        let pos = self.last_pointer;
        self.open_user_card(&user_id, pos);
    }

    pub(crate) fn show_card(
        &mut self,
        ctx: &egui::Context,
        panel: Rect,
        env: &PanelEnv<'_>,
        out: &mut Vec<Intent>,
    ) {
        let Some(card) = self.card.clone() else {
            return;
        };
        let name = env.host.display_name(&card.user_id, "");
        let me = card.user_id == self.strip.own_mxid;
        let usable =
            self.strip.crypto != CryptoState::Unavailable && self.nav.top().view == View::Room;
        let mut act: Option<u8> = None;
        let width = 15.0 * REM;
        let pos = egui::pos2(
            card.pos
                .x
                .min(panel.right() - width - 6.0)
                .max(panel.left() + 6.0),
            card.pos
                .y
                .min(panel.bottom() - 150.0)
                .max(panel.top() + 6.0),
        );
        let resp = Area::new(Id::unique("mx-usercard"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(RAISED)
                    .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                    .corner_radius(PANEL_RADIUS)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.horizontal(|ui| {
                            let tex = env.host.avatar(
                                &card.user_id,
                                env.host.avatar_mxc(&card.user_id).as_deref(),
                            );
                            avatar(ui, 40.0, &card.user_id, &name, tex);
                            ui.vertical(|ui| {
                                remote(ui, &name, 19.0, TEXT_BRIGHT, false, &mut Vec::new());
                                remote(ui, &card.user_id, 15.0, MUTED, false, &mut Vec::new());
                            });
                        });
                        ui.add_space(8.0);
                        if !me && btn(ui, texts::CARD_MESSAGE, ButtonKind::Normal, true).clicked() {
                            act = Some(0);
                        }
                        if usable
                            && btn(ui, texts::CARD_MENTION, ButtonKind::Normal, true).clicked()
                        {
                            act = Some(1);
                        }
                        if btn(ui, texts::CARD_COPY, ButtonKind::Normal, true).clicked() {
                            act = Some(2);
                        }
                    });
            });
        resp.response
            .widget_info(|| WidgetInfo::labeled(Role::Dialog, true, &name));
        match act {
            Some(0) => {
                if is_mxid(&card.user_id) {
                    out.push(Intent::StartChat {
                        user_id: card.user_id.clone(),
                    });
                }
                self.card = None;
            }
            Some(1) => {
                self.composer.insert_mention_of(&card.user_id, &name);
                self.composer.focus();
                self.card = None;
            }
            Some(2) => {
                out.push(Intent::Kit(KitIntent::Copy(card.user_id.clone())));
                self.toast(texts::COPIED);
                self.card = None;
            }
            _ => {
                let fresh = self.card.as_ref().is_some_and(|c| c.fresh);
                if fresh {
                    if let Some(c) = &mut self.card {
                        c.fresh = false;
                    }
                } else if ctx.input(|i| i.pointer.any_click())
                    && !ctx
                        .input(|i| i.pointer.interact_pos())
                        .is_some_and(|p| resp.response.rect.contains(p))
                {
                    self.card = None;
                }
            }
        }
    }

    // ---- toasts (MATRIX-95) ------------------------------------------------------------------

    pub(crate) fn show_toast(
        &mut self,
        ctx: &egui::Context,
        panel: Rect,
        env: &PanelEnv<'_>,
        out: &mut Vec<Intent>,
    ) {
        let Some(t) = &mut self.toast else {
            return;
        };
        let since = *t.since.get_or_insert(self.now_secs);
        let left = TOAST_SECS - (self.now_secs - since);
        if left <= 0.0 {
            self.toast = None;
            return;
        }
        let text = t.text.clone();
        let mut dismiss = false;
        let r = Area::new(Id::unique("mx-toast"))
            .order(Order::Foreground)
            .fixed_pos(egui::pos2(panel.left() + 10.0, panel.bottom() - 56.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(DEEP_INSET)
                    .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                    .corner_radius(BUTTON_RADIUS)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_max_width((panel.width() - 40.0).max(80.0));
                        remote(ui, &text, 17.0, TEXT, true, &mut Vec::new());
                    })
                    .response
                    .interact(Sense::click())
            });
        let resp = r.inner;
        resp.widget_info(|| WidgetInfo::labeled(Role::Status, true, &text));
        if resp.clicked() {
            dismiss = true;
        }
        if dismiss {
            self.toast = None;
        } else if env.window_visible {
            out.push(Intent::Kit(KitIntent::RepaintAfter(
                (left * 1000.0).ceil().max(1.0) as u32,
            )));
        }
    }

    // ---- members (MATRIX-84) ------------------------------------------------------------------

    pub(crate) fn view_members(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        let Some(room) = self.nav.current_room().map(str::to_owned) else {
            return;
        };
        let name = self
            .row_of(&room)
            .map_or_else(|| room.clone(), |r| display_name(r).to_owned());
        crate::view_list::section_page(ui, compact, |ui| {
            if crate::widgets::back_bar(ui, "Back") {
                self.go_back();
            }
            let cached = self.members.cache.get(&room).cloned();
            if self.members.loading && cached.is_none() {
                crate::widgets::para(ui, texts::LOADING_MEMBERS, 20.0, DIM);
                grouplbl(ui, "MEMBERS", false);
            } else if !self.members.error.is_empty() && cached.is_none() {
                ui.horizontal_wrapped(|ui| {
                    remote(ui, &self.members.error, 17.0, MUTED, true, &mut Vec::new());
                    if link(ui, texts::RETRY).clicked() {
                        self.members.loading = true;
                        self.members.error.clear();
                        out.push(Intent::LoadMembers {
                            room_id: room.clone(),
                        });
                    }
                });
                grouplbl(ui, "MEMBERS", false);
            } else {
                let list = cached.unwrap_or_default();
                let joined: Vec<_> = list.iter().filter(|m| !m.invited).collect();
                let invited: Vec<_> = list.iter().filter(|m| m.invited).collect();
                grouplbl(ui, &texts::members_label(joined.len()), false);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for m in joined {
                        member_row(ui, env, compact, m, false);
                    }
                });
                // The block gap after the wrapper `div`.
                ui.add_space(if compact { 8.0 } else { 10.0 });
                if !invited.is_empty() {
                    grouplbl(ui, &texts::invited_label(invited.len()), true);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.set_opacity(0.7);
                        for m in invited {
                            member_row(ui, env, compact, m, true);
                        }
                    });
                    ui.add_space(if compact { 8.0 } else { 10.0 });
                }
            }
            grouplbl(ui, texts::INVITE_LABEL, false);
            ui.add_enabled_ui(!self.members.inviting, |ui| {
                ui.spacing_mut().item_spacing.y = if compact { 8.0 } else { 10.0 };
                TextField {
                    placeholder: texts::INVITE_PLACEHOLDER.to_owned(),
                    max_utf16: None,
                    password: false,
                    label: texts::INVITE_NAME.to_owned(),
                }
                .show_look(
                    ui,
                    &mut self.members.invite_input,
                    pa_kit::FieldLayout::default(),
                    crate::chrome::INPUT,
                );
                // `.pa-b` stretched over the column: 37 px.
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
                // No Enter-to-submit: the button only.
                if crate::widgets::bevel_button(
                    ui,
                    rect,
                    texts::INVITE,
                    ButtonKind::Primary,
                    17.0,
                    true,
                )
                .clicked()
                {
                    let mxid = pa_matrix_timeline::js::trim(&self.members.invite_input).to_owned();
                    self.members.invite_err.clear();
                    if !is_mxid(&mxid) {
                        self.members.invite_err = texts::BAD_MXID.to_owned();
                    } else {
                        self.members.inviting = true;
                        out.push(Intent::InviteMember {
                            room_id: room.clone(),
                            user_id: mxid,
                        });
                    }
                }
            });
            if !self.members.invite_err.is_empty() {
                crate::chrome::err_box(ui, &self.members.invite_err);
            }
            if btn(ui, texts::LEAVE_ROOM, ButtonKind::Danger, true).clicked() {
                out.push(Intent::ConfirmLeave {
                    room_id: room.clone(),
                    name: name.clone(),
                });
            }
        });
    }

    // ---- media overview (MATRIX-85) ------------------------------------------------------------

    pub(crate) fn view_media(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        let threads: Vec<&[pa_matrix_model::vm::EventVm]> =
            self.thread_rows.values().map(Vec::as_slice).collect();
        let (pictures, files) = overview(&self.timeline.rows, threads);
        let mut pulse = false;
        let mut open: Option<Box<pa_matrix_model::attach::ImageContent>> = None;
        let mut requests: Vec<Tl> = Vec::new();
        crate::view_list::section_page(ui, compact, |ui| {
            {
                {
                    if crate::widgets::back_bar(ui, "Back") {
                        self.go_back();
                    }
                    if pictures.is_empty() && files.is_empty() {
                        crate::widgets::para(ui, texts::MEDIA_EMPTY, 20.0, DIM);
                    }
                    if !pictures.is_empty() {
                        grouplbl(ui, &texts::pictures_label(pictures.len()), false);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                            for p in &pictures {
                                let MediaKind::Picture(content) = &p.kind else {
                                    continue;
                                };
                                let state = env.host.picture(&p.key);
                                let size = vec2(76.0, 76.0);
                                match state {
                                    MediaState::Ready { texture, .. } => {
                                        let r = thumb(ui, texture, size, false);
                                        r.widget_info(|| {
                                            WidgetInfo::labeled(
                                                Role::Button,
                                                true,
                                                p.accessible_name(),
                                            )
                                        });
                                        if r.on_hover_text(p.tooltip(env.now_ms, env.clock))
                                            .clicked()
                                        {
                                            open = Some(content.clone());
                                        }
                                    }
                                    MediaState::Failed(_) => {
                                        let (rect, r) = ui
                                            .allocate_exact_size(vec2(92.0, 92.0), Sense::click());
                                        media_tile(ui, rect, 1.0, WARN, true);
                                        r.widget_info(|| {
                                            WidgetInfo::labeled(
                                                Role::Button,
                                                true,
                                                p.accessible_name(),
                                            )
                                        });
                                        if r.on_hover_text(p.failed_tooltip())
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            requests.push(Tl::LoadPicture {
                                                content: content.clone(),
                                                force: true,
                                            });
                                        }
                                    }
                                    other => {
                                        if matches!(other, MediaState::Idle)
                                            && self.media.requested.insert(p.key.clone())
                                        {
                                            requests.push(Tl::LoadPicture {
                                                content: content.clone(),
                                                force: false,
                                            });
                                        }
                                        // 1.4 s opacity pulse, 0.55 <-> 0.85 (MATRIX-99).
                                        let phase = (self.now_secs / 1.4 * std::f64::consts::TAU)
                                            .sin()
                                            as f32;
                                        let a = 0.70 + 0.15 * phase;
                                        let (rect, r) = ui
                                            .allocate_exact_size(vec2(92.0, 92.0), Sense::hover());
                                        media_tile(ui, rect, a, DIM, false);
                                        r.widget_info(|| {
                                            WidgetInfo::labeled(
                                                Role::Button,
                                                true,
                                                p.accessible_name(),
                                            )
                                        });
                                        r.on_hover_text(p.tooltip(env.now_ms, env.clock));
                                        pulse = true;
                                    }
                                }
                            }
                        });
                    }
                    if !files.is_empty() {
                        grouplbl(ui, &texts::files_label(files.len()), false);
                        for f in &files {
                            let MediaKind::File(content) = &f.kind else {
                                continue;
                            };
                            let state = env.host.file(&f.key);
                            let sub = match &state {
                                FileState::Loading => "Downloading\u{2026}".to_owned(),
                                FileState::Failed(e) => format!("{e} \u{2014} click to retry"),
                                FileState::Idle => describe_file(content),
                            };
                            let r = file_chip(ui, f.name(), &sub);
                            r.widget_info(|| {
                                WidgetInfo::labeled(Role::Button, true, f.accessible_name())
                            });
                            if r.on_hover_text(f.tooltip(env.now_ms, env.clock)).clicked()
                                && !matches!(state, FileState::Loading)
                            {
                                requests.push(Tl::LoadFile {
                                    content: content.clone(),
                                    play: is_playable_video(content),
                                });
                            }
                        }
                    }
                    if self.feed.loading {
                        crate::widgets::para(ui, texts::LOADING, 20.0, DIM);
                    } else if !self.feed.at_start {
                        crate::widgets::para(ui, texts::MEDIA_PARTIAL, 15.0, DIM);
                        if btn(ui, texts::LOAD_OLDER, ButtonKind::Normal, true).clicked() {
                            out.push(Intent::LoadOlderMedia);
                        }
                    }
                    if !self.media.error.is_empty() || !self.feed.error.is_empty() {
                        let e = if self.media.error.is_empty() {
                            self.feed.error.clone()
                        } else {
                            self.media.error.clone()
                        };
                        crate::chrome::err_box(ui, &e);
                    }
                    if self.feed.at_start {
                        crate::widgets::para(ui, texts::MEDIA_COMPLETE, 15.0, DIM);
                    }
                }
            }
        });
        if let Some(c) = open {
            self.timeline.open_lightbox(c);
        }
        // The lightbox belongs to the timeline; it is drawn from here while the room is not.
        let ctx = TimelineCtx {
            own_user: &self.strip.own_mxid,
            in_thread: false,
            now_ms: env.now_ms,
            clock: env.clock,
            loading: false,
            at_start: true,
            error: "",
            warning: None,
            receipts: &self.feed.receipts,
            typing: None,
            composer_usable: false,
            window_visible: env.window_visible,
            host: env.host,
        };
        requests.extend(TimelineView::show_overlays(
            ui.ctx(),
            &mut self.timeline,
            &ctx,
        ));
        self.absorb_timeline(requests, out);
        if pulse && env.window_visible {
            out.push(Intent::Kit(KitIntent::RepaintAfter(33)));
        }
    }

    // ---- threads list (MATRIX-82) --------------------------------------------------------------

    pub(crate) fn view_threads(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        let _ = out;
        let Some(room) = self.nav.current_room().map(str::to_owned) else {
            return;
        };
        let mut list = self.threads.list.clone();
        list.sort_by(|a, b| {
            (b.unread > 0)
                .cmp(&(a.unread > 0))
                .then(b.last_ts.cmp(&a.last_ts))
        });
        let mut open: Option<String> = None;
        crate::view_list::section_page(ui, compact, |ui| {
            if crate::view_list::subhead_bar(
                ui,
                compact,
                texts::BACK_TO_CHATS_ROOM,
                Some(crate::widgets::TitleIcon::Thread),
                "Threads",
            ) {
                self.go_back();
            }
            if !self.threads.error.is_empty() {
                crate::widgets::para(
                    ui,
                    &format!(
                        "Couldn't load older threads \u{2014} {}",
                        self.threads.error
                    ),
                    20.0,
                    DIM,
                );
            } else if self.threads.loading && list.is_empty() {
                crate::widgets::para(ui, "Loading threads\u{2026}", 20.0, DIM);
            } else if list.is_empty() {
                crate::widgets::para_lh(
                    ui,
                    "No threads here yet. Pick \u{22ef} on a message and \"Reply in thread\" to start one.",
                    20.0,
                    24.0,
                    DIM,
                );
            }
            for t in &list {
                let title = if t.root_preview.is_empty() {
                    if t.root_sender_name.is_empty() {
                        "Thread".to_owned()
                    } else {
                        t.root_sender_name.clone()
                    }
                } else {
                    format!("{}: {}", t.root_sender_name, t.root_preview)
                };
                let count = if t.count == 1 {
                    "1 reply".to_owned()
                } else {
                    format!("{} replies", t.count)
                };
                let sub = if t.last_preview.is_empty() {
                    count
                } else {
                    format!("{count} \u{b7} {}: {}", t.last_sender_name, t.last_preview)
                };
                let tip = if t.participated {
                    "You are in this thread"
                } else {
                    "Open thread"
                };
                let width = ui.available_width();
                let (r, ()) = list_row(ui, true, false, |ui| {
                    let main_w = (width - 90.0).max(60.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        remote_clipped(
                            ui,
                            &title,
                            18.0,
                            if t.unread > 0 { TEXT_BRIGHT } else { TEXT },
                            main_w,
                        );
                        remote_clipped(ui, &sub, 15.0, MUTED, main_w);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if t.unread > 0 {
                            badge(ui, t.unread, t.highlight > 0);
                        }
                        if t.last_ts > 0 {
                            let when = fmt_relative(
                                i64::try_from(t.last_ts).unwrap_or(0),
                                env.now_ms,
                                env.clock,
                            );
                            house_label(ui, &when, 15.0, DIM);
                        }
                    });
                });
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, tip));
                if r.on_hover_text(tip).clicked() {
                    open = Some(t.root_id.clone());
                }
            }
        });
        if let Some(root) = open {
            self.nav.open_thread(&room, &root);
            ui.ctx().request_repaint();
        }
    }

    // ---- room info (MATRIX-86) ------------------------------------------------------------------

    pub(crate) fn view_info(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: bool,
        out: &mut Vec<Intent>,
    ) {
        let _ = out;
        let Some(room) = self.nav.current_room().map(str::to_owned) else {
            return;
        };
        let info = self.room_info(&room);
        crate::view_list::section_page(ui, compact, |ui| {
            if crate::view_list::subhead_bar(
                ui,
                compact,
                texts::BACK_TO_CHATS_ROOM,
                Some(crate::widgets::TitleIcon::Info),
                "About this chat",
            ) {
                self.go_back();
            }
            let name = info
                .as_ref()
                .map_or_else(|| room.clone(), |i| i.name.clone());
            // `.mx-info-id`: padding `0.15rem 0.15rem 0.1rem`, a 2.6 rem square, gap 0.5 rem.
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 61.0), Sense::hover());
            let av = Rect::from_min_size(rect.min + vec2(3.0, 3.0), vec2(56.0, 56.0));
            let tex = info
                .as_ref()
                .and_then(|i| i.avatar_mxc.as_deref())
                .and_then(|m| env.host.mxc_picture(m));
            crate::widgets::avatar_box(ui, av, 0.45 * REM, 18.0, &room, &name, tex);
            let x = av.right() + 10.0;
            let w = rect.right() - 3.0 - x;
            crate::look::paint_line(
                ui,
                egui::pos2(x, av.top() + 9.0),
                &name,
                20.0,
                TEXT_BRIGHT,
                true,
                w,
            );
            if let Some(i) = &info {
                crate::look::paint_line(
                    ui,
                    egui::pos2(x, av.top() + 31.0),
                    &texts::member_line(i.is_direct, i.joined_count, i.invited_count),
                    16.0,
                    MUTED,
                    false,
                    w,
                );
            }
            grouplbl(ui, texts::DESCRIPTION, false);
            // `.mx-info-topic`: the deep inset, a 2 px border, `padding:0.5rem 0.6rem`, 0.9 rem on a
            // 1.5 line.
            let (text, color, italic) = match info.as_ref().and_then(|i| i.topic.as_deref()) {
                Some(t) => (t.to_owned(), TEXT, false),
                None => {
                    let dm = info.as_ref().is_some_and(|i| i.is_direct);
                    (
                        if dm {
                            texts::NO_TOPIC_DM
                        } else {
                            texts::NO_TOPIC
                        }
                        .to_owned(),
                        DIM,
                        true,
                    )
                }
            };
            boxed(ui, DEEP_INSET, false, |ui| {
                let mut sink = Vec::new();
                let rich = if italic {
                    RichText {
                        spans: vec![pa_text::Span {
                            text,
                            style: pa_text::SpanStyle {
                                italic: true,
                                ..pa_text::SpanStyle::default()
                            },
                        }],
                    }
                } else {
                    RichText::plain(text)
                };
                pa_kit::user_text_ext(
                    ui,
                    &rich,
                    &pa_kit::UserTextOpts {
                        size: 18.0,
                        line_height: 27.0,
                        color,
                        wrap: true,
                        selectable: !italic,
                        ..pa_kit::UserTextOpts::default()
                    },
                    &mut sink,
                );
            });
            grouplbl(ui, texts::PRIVACY, false);
            match &info {
                None => crate::widgets::para(ui, texts::INFO_UNKNOWN_ROOM, 20.0, DIM),
                Some(i) => {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        for f in info_facts(i) {
                            boxed(ui, RAISED, true, |ui| {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    let (ir, _) =
                                        ui.allocate_exact_size(vec2(25.0, 26.0), Sense::hover());
                                    crate::look::paint_text(ui, ir.min, f.icon, 20.0, TEXT, false);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 3.0;
                                        let mut sink = Vec::new();
                                        let mut line =
                                            |ui: &mut Ui,
                                             t: &str,
                                             size: f32,
                                             color: Color32,
                                             bold: bool,
                                             lh: f32| {
                                                pa_kit::user_text_ext(
                                                    ui,
                                                    &crate::look::rich(t, bold),
                                                    &pa_kit::UserTextOpts {
                                                        size,
                                                        line_height: lh,
                                                        color,
                                                        wrap: true,
                                                        selectable: false,
                                                        ..pa_kit::UserTextOpts::default()
                                                    },
                                                    &mut sink,
                                                );
                                            };
                                        line(ui, f.head, 18.0, TEXT, true, 18.0);
                                        line(ui, f.detail, 16.0, MUTED, false, 23.2);
                                        for n in &f.notes {
                                            line(ui, n, 15.0, DIM, false, 21.75);
                                        }
                                    });
                                });
                            });
                        }
                    });
                }
            }
        });
        let _ = Color32::WHITE;
        let _ = S::Back;
    }
}

/// A bordered box (`border:2px solid #0a0908; border-radius:0.45rem`) of `fill` holding `body`
/// padded `0.5rem 0.6rem`; `bevel` adds the control bevel (`inset 0 2px 0 #4a4744, inset 0 -3px 0
/// #050505`).
fn boxed(ui: &mut Ui, fill: Color32, bevel: bool, body: impl FnOnce(&mut Ui)) {
    let r = Frame::new()
        .fill(fill)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(0.45 * REM)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        })
        .response
        .rect;
    if bevel {
        let inner = r.shrink(BORDER_WIDTH);
        let inset = (0.45 * REM - BORDER_WIDTH) * 0.55;
        let p = ui.painter();
        p.rect_filled(
            Rect::from_min_max(
                egui::pos2(inner.left() + inset, inner.top()),
                egui::pos2(inner.right() - inset, inner.top() + 2.0),
            ),
            0.0,
            BEVEL_TOP,
        );
        p.rect_filled(
            Rect::from_min_max(
                egui::pos2(inner.left() + inset, inner.bottom() - 3.0),
                egui::pos2(inner.right() - inset, inner.bottom()),
            ),
            0.0,
            BEVEL_BOTTOM,
        );
    }
}

fn compact_gap(compact: bool, normal: i8) -> i8 {
    if compact { normal / 2 } else { normal }
}

/// A `.pa-list-row` of the members list: 67 px (`padding:0.5rem 0.15rem`), the 46 px avatar, the
/// name, and the address in `<small>` at the right.
fn member_row(
    ui: &mut Ui,
    env: &PanelEnv<'_>,
    compact: bool,
    m: &crate::members::MemberVm,
    dim: bool,
) {
    let (pad_x, pad_y, gap) = if compact {
        (2.0, 7.0, 8.0)
    } else {
        (3.0, 10.0, 11.0)
    };
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), 2.0 * pad_y + 46.0 + 1.0),
        Sense::hover(),
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::ListItem, true, &m.display_name));
    if !ui.is_rect_visible(rect) {
        return;
    }
    ui.painter().rect_filled(
        Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - 1.0),
            rect.right_bottom(),
        ),
        0.0,
        pa_kit::SEPARATOR,
    );
    let tex = m
        .avatar_mxc
        .as_deref()
        .and_then(|x| env.host.mxc_picture(x));
    let av = Rect::from_min_size(rect.min + vec2(pad_x, pad_y), vec2(46.0, 46.0));
    crate::widgets::avatar_box(ui, av, 0.35 * REM, 16.0, &m.user_id, &m.display_name, tex);
    let small = if dim { texts::INVITED } else { &m.user_id };
    let right = rect.right() - pad_x;
    let cap = (right - (av.right() + gap)) * 0.4;
    let sw = crate::look::text_w(ui, small, 16.7, false).min(cap);
    crate::look::paint_line(
        ui,
        egui::pos2(right - sw, rect.center().y - 9.0),
        small,
        16.7,
        DIM,
        false,
        sw,
    );
    let nx = av.right() + gap;
    crate::look::paint_line(
        ui,
        egui::pos2(nx, rect.top() + pad_y + 13.0),
        &m.display_name,
        20.0,
        Color32::from_rgb(0xf0, 0xee, 0xea),
        false,
        (right - sw - gap - nx).max(8.0),
    );
}

/// The rail's width: padding `0.5rem` and `0.3rem` around a 46 px square and its 2 px rule
/// (`0.4rem` and `0.2rem` compact).
fn rail_width(compact: bool) -> f32 {
    if compact {
        8.0 + 46.0 + 4.0 + BORDER_WIDTH
    } else {
        10.0 + 46.0 + 6.0 + BORDER_WIDTH
    }
}

/// A `.pa-b` of the room header at `rect` (17 px glyph); `on` is the red toggled look.
fn sub_button(
    ui: &mut Ui,
    rect: Rect,
    glyph: &str,
    name: &str,
    tip: &str,
    on: bool,
) -> egui::Response {
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("mx-sub-btn", name)),
        Sense::click(),
    );
    resp.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::Button, true, name);
        i.selected = Some(on);
        i
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let h = resp.hovered();
    let (fill, top, bottom, text) = if on {
        (
            if h { pa_kit::PRIMARY_HOVER } else { PRIMARY },
            PRIMARY_TOP,
            PRIMARY_BOTTOM,
            Color32::WHITE,
        )
    } else {
        (
            if h { pa_kit::HOVER_FILL } else { INSET },
            BEVEL_TOP,
            BEVEL_BOTTOM,
            TEXT,
        )
    };
    pa_kit::bevel_colored(ui.painter(), rect, 0.35 * REM, fill, top, bottom);
    if glyph == "\u{25c0}" {
        crate::widgets::paint_arrow_left(ui, rect, text);
        return resp.on_hover_text(tip);
    }
    // The two pictograms the bundled fonts cannot draw as the browser's do: ℹ️ is a colour emoji
    // (a blue-grey square with a white i) and 🖼 sets in the text face as a white frame.
    if glyph == "\u{2139}\u{fe0f}" {
        let c = rect.center() + vec2(-0.4, 0.5);
        crate::widgets::paint_info_emoji(ui, Rect::from_center_size(c, vec2(18.0, 19.0)));
        return resp.on_hover_text(tip);
    }
    if glyph == "\u{1f5bc}" {
        crate::widgets::paint_frame_icon(
            ui,
            rect.center() + vec2(-0.4, 0.0),
            Color32::from_rgb(0xe9, 0xe7, 0xe3),
            1.0,
        );
        return resp.on_hover_text(tip);
    }
    let w = crate::look::text_w(ui, glyph, 17.0, false);
    crate::look::paint_text(
        ui,
        egui::pos2(rect.center().x - w / 2.0, rect.center().y - 8.5),
        glyph,
        17.0,
        text,
        false,
    );
    resp.on_hover_text(tip)
}

/// A tile of the media overview that holds no picture (yet): `.mx-media-thumb`, the deep inset in a
/// 2 px border with the well's bevel, and the framed-picture glyph centred in it. `alpha` is the
/// loading pulse; `warn` shows a warning sign instead.
fn media_tile(ui: &Ui, rect: Rect, alpha: f32, color: Color32, warn: bool) {
    let p = ui.painter();
    let a = alpha.clamp(0.0, 1.0);
    p.rect(
        rect,
        0.35 * REM,
        DEEP_INSET.gamma_multiply(a),
        Stroke::new(BORDER_WIDTH, BORDER.gamma_multiply(a)),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(BORDER_WIDTH);
    let inset = (0.35 * REM - BORDER_WIDTH) * 0.55;
    p.rect_filled(
        Rect::from_min_max(
            egui::pos2(inner.left() + inset, inner.top()),
            egui::pos2(inner.right() - inset, inner.top() + 2.0),
        ),
        0.0,
        pa_kit::SEPARATOR.gamma_multiply(a),
    );
    p.rect_filled(
        Rect::from_min_max(
            egui::pos2(inner.left() + inset, inner.bottom() - 3.0),
            egui::pos2(inner.right() - inset, inner.bottom()),
        ),
        0.0,
        BEVEL_BOTTOM.gamma_multiply(a),
    );
    if warn {
        paint_glyph(ui, rect.center(), 0.5, 0.5, "\u{26a0}", 22.0, color);
    } else {
        crate::widgets::paint_frame_icon(ui, rect.center(), color, 1.3);
    }
}

/// `.mx-file`: a name and a size over a raised, bevelled chip 52 px tall, `📎` in front.
fn file_chip(ui: &mut Ui, name: &str, sub: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        pa_kit::bevel(
            ui.painter(),
            rect,
            0.45 * REM,
            if resp.hovered() {
                pa_kit::HOVER_FILL
            } else {
                RAISED
            },
        );
        crate::look::paint_text(
            ui,
            egui::pos2(rect.left() + 12.0, rect.center().y - 10.0),
            "\u{1f4ce}",
            20.0,
            TEXT,
            false,
        );
        let x = rect.left() + 47.0;
        let w = (rect.right() - 12.0 - x).max(8.0);
        crate::look::paint_line(
            ui,
            egui::pos2(x, rect.top() + 10.0),
            name,
            17.0,
            TEXT,
            false,
            w,
        );
        crate::look::paint_line(
            ui,
            egui::pos2(x, rect.top() + 27.0),
            sub,
            15.0,
            DIM,
            false,
            w,
        );
    }
    resp
}
