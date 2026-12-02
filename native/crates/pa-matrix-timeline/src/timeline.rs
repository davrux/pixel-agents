//! The timeline view (timeline.ts, MATRIX-48..52, 63, 65, 66, 75..77, 79): rows grouped under
//! sender headers and day separators, drawn virtualised over a scroll model that keeps a pinned
//! reader pinned and a reading reader exactly where they are when history is prepended.
//!
//! The view is a pure function of the rows and a [`TimelineCtx`]: it returns [`Intent`]s and keeps
//! only presentation state (heights, selection, the open menu, a flash).

use std::collections::{HashMap, HashSet};

use egui::{
    Area, Color32, Context, CursorIcon, Frame, Id, Key, Layout, Margin, Modifiers, Order, Pos2,
    Rect, ScrollArea, Sense, Stroke, TextureId, Ui, UiBuilder, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{
    KitIntent, MenuRowKind, SelectionScope, UserTextOpts, house_label, menurow_kind, user_text_in,
};
use pa_matrix_model::vm::{EventVm, ReactionVm, ThreadInfoVm};
use pa_matrix_model::{Diff, SendState};
use pa_text::{Align, RichText, SpanStyle};

use crate::actions::{MsgActions, QUICK_REACTIONS, message_actions_for};
use crate::ctx::{FileState, MediaState, Reader, TimelineCtx};
use crate::emoji::Recents;
use crate::fmt::{describe_file, fmt_relative, reaction_label};
use crate::intent::Intent;
use crate::items::{self, Item, MAX_RECEIPT_AVATARS, RowBody, RowView, TopState};
use crate::mentions::user_id_from_permalink;
use crate::paint;
use crate::picker::{EmojiPicker, PickerEvent};
use crate::scroll::{AutoPaginate, ScrollModel};
use crate::texts;
use crate::ui_util::place_in_panel;

/// A flash of a jumped-to row fades over this long, seconds.
pub const FLASH_SECS: f64 = 1.1;
/// The feedback of a copy button, seconds.
pub const COPY_FEEDBACK_SECS: f64 = 1.5;
const BODY: f32 = 19.0;
const SMALL: f32 = 16.0;
/// `.mx-av`: 2.1 rem inside its 2 px border.
const AVATAR: f32 = 2.1 * REM + 2.0 * BORDER_WIDTH;

/// The open `⋯` menu.
#[derive(Debug, Clone)]
struct OpenMenu {
    key: String,
    actions: MsgActions,
    anchor: Rect,
}

#[derive(Debug, Clone)]
struct Lightbox {
    content: Box<pa_matrix_model::attach::ImageContent>,
    key: String,
    copy: Option<(bool, f64)>,
}

/// Presentation state of one timeline (one per open room or thread).
pub struct TimelineState {
    /// The rows (apply the model's diffs with [`TimelineState::apply`]).
    pub rows: Vec<EventVm>,
    model: ScrollModel,
    auto: AutoPaginate,
    scope: SelectionScope,
    menu: Option<OpenMenu>,
    react_picker: EmojiPicker,
    react_target: Option<String>,
    recents: Recents,
    flash: Option<(String, f64)>,
    jump: Option<String>,
    anchor_row: Option<String>,
    lightbox: Option<Lightbox>,
    requested: HashSet<String>,
    copied: HashMap<u64, f64>,
    last_copy_block: Option<u64>,
    last_sig: u64,
    react_anchor: Rect,
    scroll_request: Option<f32>,
    menu_fresh: bool,
    menu_focus: Option<usize>,
    /// The last frame left the reader at the bottom (the host reads it for read receipts).
    pub at_bottom: bool,
    /// The reader sits at the bottom now.
    mark_read_sent: Option<String>,
}

impl Default for TimelineState {
    fn default() -> Self {
        TimelineState::new()
    }
}

impl TimelineState {
    /// A fresh state: the first layout lands at the newest message.
    pub fn new() -> TimelineState {
        TimelineState {
            rows: Vec::new(),
            model: ScrollModel::new(),
            auto: AutoPaginate::default(),
            scope: SelectionScope::default(),
            menu: None,
            react_picker: EmojiPicker::default(),
            react_target: None,
            recents: Recents::default(),
            flash: None,
            jump: None,
            anchor_row: None,
            lightbox: None,
            requested: HashSet::new(),
            copied: HashMap::new(),
            last_copy_block: None,
            last_sig: 0,
            react_anchor: Rect::NOTHING,
            scroll_request: None,
            menu_fresh: false,
            menu_focus: None,
            at_bottom: true,
            mark_read_sent: None,
        }
    }

    /// A different room or thread is about to be drawn: forget everything and land at the newest
    /// message (`TimelineView.reset`).
    pub fn reset(&mut self) {
        let recents = std::mem::take(&mut self.recents);
        *self = TimelineState::new();
        self.recents = recents;
    }

    /// Replaces the rows.
    pub fn set_rows(&mut self, rows: Vec<EventVm>) {
        self.rows = rows;
    }

    /// Applies the model's diffs.
    pub fn apply(&mut self, diffs: &[Diff<EventVm>]) {
        for d in diffs {
            d.apply(&mut self.rows);
        }
    }

    /// "I just sent something — show it to me": pins even when reading history.
    pub fn pin_to_bottom(&mut self) {
        self.model.pin_to_bottom();
    }

    /// Scrolls the quoted message into the centre of the view and flashes it. `false` when it is
    /// not loaded (the host toasts [`texts::REPLY_NOT_LOADED_TOAST`]).
    pub fn reveal(&mut self, event_id: &str) -> bool {
        let Some(row) = self
            .rows
            .iter()
            .find(|r| r.event_id.as_deref() == Some(event_id))
        else {
            return false;
        };
        let key = row.key();
        self.anchor_row = Some(key.clone());
        self.jump = Some(key.clone());
        self.flash = None;
        true
    }

    /// The reader's recent emoji (the host persists them and shares them with the composer).
    pub fn recents(&self) -> &Recents {
        &self.recents
    }

    /// Replaces the recents.
    pub fn set_recents(&mut self, r: Recents) {
        self.recents = r;
    }

    /// The outcome of a copy asked for by a code block or the lightbox.
    pub fn copy_result(&mut self, ok: bool, now_secs: f64) {
        if let Some(b) = self.last_copy_block.take() {
            self.copied.insert(b, now_secs + COPY_FEEDBACK_SECS);
            if !ok {
                self.copied.insert(b ^ 1, now_secs + COPY_FEEDBACK_SECS);
            }
        }
        if let Some(l) = &mut self.lightbox {
            l.copy = Some((ok, now_secs + COPY_FEEDBACK_SECS));
        }
    }

    /// Opens the lightbox on a picture (the media overview's tile, the room header's picture).
    pub fn open_lightbox(&mut self, content: Box<pa_matrix_model::attach::ImageContent>) {
        let key =
            pa_matrix_model::attach::media_key_of(content.url.as_deref(), content.file.as_ref());
        self.lightbox = Some(Lightbox {
            content,
            key,
            copy: None,
        });
    }

    /// Closes the lightbox and any popover (a row left the panel).
    pub fn close_popovers(&mut self) {
        self.menu = None;
        self.react_picker.close();
    }

    /// Scrolls to `y` px from the top on the next frame (a reader's own scroll cancels a pending pin;
    /// this does too: the reader asked to be somewhere).
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll_request = Some(y.max(0.0));
    }

    /// The scroll offset as of the last frame (tests).
    pub fn scroll_offset(&self) -> f32 {
        self.model.offset
    }

    /// The viewport and content heights as of the last frame (tests).
    pub fn scroll_extent(&self) -> (f32, f32) {
        (self.model.viewport, self.model.total)
    }

    /// The reader is within 24 px of the bottom.
    pub fn is_at_bottom(&self) -> bool {
        self.at_bottom
    }
}

/// The timeline.
pub struct TimelineView;

fn hash_str(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn muted_opts(size: f32) -> UserTextOpts {
    UserTextOpts {
        size,
        color: MUTED,
        ..UserTextOpts::default()
    }
}

impl TimelineView {
    /// Draws only the overlays of a timeline that is not on screen: the lightbox opened by
    /// [`TimelineState::open_lightbox`] (the media overview's tiles). Returns what it asks for.
    pub fn show_overlays(
        egui_ctx: &egui::Context,
        state: &mut TimelineState,
        ctx: &TimelineCtx<'_>,
    ) -> Vec<Intent> {
        let mut out = Vec::new();
        let now_secs = egui_ctx.input(|i| i.time);
        show_lightbox(egui_ctx, state, ctx, now_secs, &mut out);
        out
    }

    /// Draws the timeline filling the available space and returns what it asks for.
    pub fn show(ui: &mut Ui, state: &mut TimelineState, ctx: &TimelineCtx<'_>) -> Vec<Intent> {
        let mut out: Vec<Intent> = Vec::new();
        let egui_ctx = ui.ctx().clone();
        let panel = ui.max_rect();
        let typing_h = 22.0;
        let view_h = (ui.available_height() - typing_h).max(40.0);

        let keep_bottom = state.model.keep_bottom();
        let layout = items::layout(
            &state.rows,
            &items::LayoutOpts {
                own_user: ctx.own_user,
                now_ms: ctx.now_ms,
                clock: ctx.clock,
                keep_bottom,
                anchor_key: state.anchor_row.as_deref(),
                notice: ctx.warning.is_some(),
                loading_or_error: ctx.loading || !ctx.error.is_empty(),
            },
        );
        let is_row: Vec<bool> = layout
            .items
            .iter()
            .map(|i| matches!(i, Item::Row(_)))
            .collect();
        let mut forced = state.model.layout(&layout.keys, &is_row, view_h);
        if let Some(y) = state.scroll_request.take() {
            state.model.unpin();
            forced = Some(y);
        }

        // A reveal (the click on a quote) centres the target row.
        if let Some(target) = state.jump.clone() {
            let idx = layout.items.iter().position(|it| match it {
                Item::Row(i) => state.rows[layout.first_row + i].key() == target,
                _ => false,
            });
            if let Some(i) = idx {
                let (top, h) = state.model.rect_of(i);
                let y = (top + h / 2.0 - view_h / 2.0).max(0.0);
                forced = Some(y);
                state.flash = Some((target, egui_ctx.input(|i| i.time)));
                state.jump = None;
            } else if !state.rows.iter().any(|r| r.key() == target) {
                state.jump = None;
            }
        }

        let top_state = items::top_state(ctx.loading, ctx.at_start, ctx.error, ctx.in_thread);
        let now_secs = egui_ctx.input(|i| i.time);
        state.scope.begin_frame();
        let mut block_ids: Vec<u64> = Vec::new();
        let mut measured: Vec<(u64, f32)> = Vec::new();
        let mut menu_anchor_seen = false;

        let mut area = ScrollArea::vertical()
            .id_salt("mx-timeline")
            .auto_shrink([false, false])
            .animated(false)
            .max_height(view_h);
        if let Some(y) = forced {
            area = area.vertical_scroll_offset(y);
        }
        let total = state.model.content_height();
        let TimelineState {
            rows,
            model,
            scope,
            menu,
            flash,
            lightbox,
            requested,
            copied,
            last_copy_block,
            menu_fresh,
            ..
        } = state;
        let sent_check = layout.sent_check.clone();
        // The model decides where the view is. egui's own physics would spring an offset past the
        // previous frame's bounds back (rubber band) and coast after a drag; neither is wanted.
        ui.style_mut().spacing.scroll.kinetic.rubber_band = false;
        ui.style_mut().spacing.scroll.kinetic.decay_time = 0.0;
        // Chromium's classic scroll bar, with its track and arrows, when there is something to scroll.
        let outer = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), view_h));
        {
            if total > view_h {
                crate::ui_util::classic_scroll_bar(ui, outer);
            } else {
                let scroll = &mut ui.spacing_mut().scroll;
                scroll.bar_width = 15.0;
                scroll.bar_inner_margin = 0.0;
                scroll.bar_outer_margin = 0.0;
            }
        }
        let res = area.show_viewport(ui, |ui, viewport| {
            ui.set_height(total.max(view_h));
            // `#pa-mx-tl{padding:0.5rem 0.6rem}`: the vertical half is in the first and last item.
            let width = ui.available_width() - 24.0;
            let origin = ui.min_rect().left_top() + vec2(12.0, 0.0);
            let first = model.item_at(viewport.top());
            for i in first..layout.items.len() {
                let (top, _) = model.rect_of(i);
                if top > viewport.bottom() {
                    break;
                }
                let rect = Rect::from_min_size(origin + vec2(0.0, top), vec2(width, f32::INFINITY));
                let mut child =
                    ui.new_child(UiBuilder::new().id_salt(layout.keys[i]).max_rect(rect));
                match &layout.items[i] {
                    Item::Top => draw_top(&mut child, &top_state, &mut out),
                    Item::Notice => {
                        if let Some(w) = ctx.warning {
                            let mut sink = Vec::new();
                            let mut o = muted_opts(SMALL);
                            o.color = WARN;
                            Frame::new().inner_margin(Margin::symmetric(8, 4)).show(
                                &mut child,
                                |ui| {
                                    user_text_in(
                                        ui,
                                        scope,
                                        block_ids.len(),
                                        &RichText::plain(w),
                                        &o,
                                        &mut sink,
                                    );
                                    block_ids.push(hash_str(w));
                                },
                            );
                        }
                    }
                    Item::Day(label) => draw_day(&mut child, label),
                    Item::Header(r) => draw_header(&mut child, &rows[layout.first_row + r], ctx),
                    Item::Row(r) => {
                        let ev = &rows[layout.first_row + r];
                        let key = ev.key();
                        let fl = flash
                            .as_ref()
                            .filter(|(k, _)| *k == key)
                            .map(|(_, t0)| {
                                (1.0 - (now_secs - t0) / FLASH_SECS).clamp(0.0, 1.0) as f32
                            })
                            .unwrap_or(0.0);
                        let status = row_status(ev, &sent_check, ctx);
                        let mut rc = RowCtx {
                            ctx,
                            scope,
                            block_ids: &mut block_ids,
                            requested,
                            copied,
                            last_copy_block,
                            now_secs,
                            menu_open: menu.as_ref().is_some_and(|m| m.key == key),
                            lightbox,
                            flash: fl,
                            status,
                            menu_anchor: None,
                            opened_menu: None,
                        };
                        draw_row(&mut child, ev, &mut rc, &mut out);
                        if let Some(a) = rc.menu_anchor
                            && let Some(m) = menu.as_mut()
                            && m.key == key
                        {
                            m.anchor = a;
                            menu_anchor_seen = true;
                        }
                        if let Some((actions, anchor)) = rc.opened_menu {
                            *menu = match menu.take() {
                                // The same row's `⋯` again closes it.
                                Some(m) if m.key == key => None,
                                _ => ev.event_id.as_ref().map(|_| OpenMenu {
                                    key: key.clone(),
                                    actions,
                                    anchor,
                                }),
                            };
                            menu_anchor_seen = true;
                            *menu_fresh = menu.is_some();
                        }
                    }
                    Item::Empty => {
                        Frame::new().inner_margin(Margin::symmetric(8, 12)).show(
                            &mut child,
                            |ui| {
                                house_label(
                                    ui,
                                    if ctx.in_thread {
                                        items::EMPTY_THREAD
                                    } else {
                                        items::EMPTY_ROOM
                                    },
                                    SMALL,
                                    DIM,
                                );
                            },
                        );
                    }
                }
                // The last item carries the timeline's own bottom padding (0.5 rem).
                let pad = if i + 1 == layout.items.len() {
                    10.0
                } else {
                    0.0
                };
                measured.push((layout.keys[i], child.min_rect().height().ceil() + pad));
            }
        });

        // The typing strip under the timeline: `.mx-typing`, 0.75 rem, dim, one line (1.1 rem) and
        // the composer's `padding` either side.
        if let Some(t) = ctx.typing {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), typing_h), Sense::hover());
            let tw = (rect.width() - 24.0).max(8.0);
            paint::line(ui, rect.min + vec2(12.0, 0.0), t, 15.0, DIM, false, tw);
        }

        // Files dragged over the room view mark it as a drop target (`mx-dropping`).
        if egui_ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            ui.painter().rect_stroke(
                panel.shrink(1.0),
                0.35 * REM,
                Stroke::new(2.0, LINK),
                egui::StrokeKind::Inside,
            );
        }

        // A row that left the panel closes its menu.
        if state.menu.is_some() && !menu_anchor_seen {
            state.menu = None;
        }

        let mut changed = false;
        for (k, h) in measured {
            changed |= state.model.measure(k, h);
        }
        if total > view_h {
            crate::ui_util::classic_scroll_arrows(ui, outer);
        }
        let offset = res.state.clamped_offset().y;
        let expected = forced.unwrap_or(state.model.offset);
        let user_scrolled = (offset - expected).abs() > 1.0;
        let total_now = state.model.content_height().max(view_h);
        state
            .model
            .observe(offset, res.inner_rect.height(), total_now, user_scrolled);
        state.at_bottom = crate::scroll::is_at_bottom(offset, res.inner_rect.height(), total_now);
        // The anchor row key, for the sliding window.
        state.anchor_row = state.model.anchor_key().and_then(|k| {
            layout
                .keys
                .iter()
                .position(|x| *x == k)
                .and_then(|i| match layout.items[i] {
                    Item::Row(r) => Some(state.rows[layout.first_row + r].key()),
                    _ => None,
                })
        });
        if changed {
            egui_ctx.request_repaint();
        }

        // A selection spanning rows is not kept when the set of drawn blocks changes under it.
        let sig = block_ids.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ b).wrapping_mul(0x0100_0000_01b3)
        });
        if sig != state.last_sig {
            state.last_sig = sig;
            if !egui_ctx.input(|i| i.pointer.primary_down()) {
                state.scope.selection.clear();
            }
        }
        let mut kit: Vec<KitIntent> = Vec::new();
        state.scope.finish(ui, &mut kit);
        out.extend(kit.into_iter().map(Intent::Kit));

        // A click on a quote scrolls to its target, or says it is not loaded.
        let mut i = 0;
        while i < out.len() {
            if let Intent::JumpToReply(id) = &out[i] {
                let id = id.clone();
                out.remove(i);
                if !state.reveal(&id) {
                    out.push(Intent::Toast(texts::REPLY_NOT_LOADED_TOAST.to_owned()));
                }
                egui_ctx.request_repaint();
            } else {
                i += 1;
            }
        }

        // Automatic pagination: the top element within 300 px of the view.
        let paginate = state.auto.poll(
            state.model.top_near(),
            ctx.loading,
            ctx.at_start,
            !ctx.error.is_empty(),
        );
        if paginate && !out.contains(&Intent::PaginateBack) {
            out.push(Intent::PaginateBack);
        }
        // Reading receipts (MATRIX-53): at the bottom while visible, once when the reader gets
        // there and again for every newer row; the model debounces and skips acknowledged events.
        match state.rows.last() {
            Some(last) if ctx.window_visible && state.at_bottom => {
                let key = last.key();
                if state.mark_read_sent.as_deref() != Some(key.as_str()) {
                    state.mark_read_sent = Some(key);
                    out.push(Intent::MarkRead);
                }
            }
            _ => state.mark_read_sent = None,
        }

        // Timers: a flash, the 60 s clock, pulses. Nothing ticks while the window is hidden.
        if ctx.window_visible {
            if state
                .flash
                .as_ref()
                .is_some_and(|(_, t0)| now_secs - t0 < FLASH_SECS)
            {
                egui_ctx.request_repaint();
            } else if state.flash.is_some() {
                state.flash = None;
            }
            state.copied.retain(|_, until| *until > now_secs);
            if !state.copied.is_empty() {
                egui_ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
            // The group times refresh every 60 s while the window is visible.
            egui_ctx.request_repaint_after(std::time::Duration::from_secs(60));
        }

        // The message menu, the react-with-any picker and the lightbox.
        show_menu(&egui_ctx, state, ctx, panel, &mut out);
        show_react_picker(&egui_ctx, state, panel, &mut out);
        show_lightbox(&egui_ctx, state, ctx, now_secs, &mut out);
        out
    }
}

fn draw_top(ui: &mut Ui, top: &TopState, out: &mut Vec<Intent>) {
    // The timeline's own `padding:0.5rem`, then `.mx-more`: 0.8 rem, dim, centred, `padding:0.3rem 0`.
    ui.add_space(10.0);
    let label = match top {
        TopState::More => Some((texts::LOAD_EARLIER.to_owned(), true)),
        TopState::Loading => Some(("Loading\u{2026}".to_owned(), false)),
        TopState::Start(t) => Some(((*t).to_owned(), false)),
        TopState::Error(_) => None,
    };
    if let Some((text, clickable)) = label {
        let (rect, resp) = ui.allocate_exact_size(
            vec2(ui.available_width(), 28.0),
            if clickable {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let w = paint::text_w(ui, &text, SMALL, false);
        paint::text(
            ui,
            Pos2::new(rect.center().x - w / 2.0, rect.top() + 6.0),
            &text,
            SMALL,
            DIM,
            false,
        );
        if clickable {
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &text));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                out.push(Intent::PaginateBack);
            }
        }
        return;
    }
    if let TopState::Error(e) = top {
        Frame::new()
            .inner_margin(Margin::symmetric(8, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    let mut sink = Vec::new();
                    let mut sc = SelectionScope::default();
                    user_text_in(
                        ui,
                        &mut sc,
                        0,
                        &RichText::plain(format!("Could not load messages. {e}")),
                        &UserTextOpts {
                            selectable: false,
                            ..muted_opts(SMALL)
                        },
                        &mut sink,
                    );
                    if house_link(ui, "Retry", SMALL).clicked() {
                        out.push(Intent::PaginateBack);
                    }
                });
            });
    }
}

/// A link-looking button of code-written text.
fn house_link(ui: &mut Ui, text: &str, size: f32) -> egui::Response {
    let host = pa_kit::TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(text),
        size,
        0.0,
        LINK,
        None,
        Align::Start,
    );
    let (w, h) = layout.size();
    let (rect, resp) = ui.allocate_exact_size(vec2(w.ceil(), h.ceil() + 2.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    host.paint(ui.painter(), rect.min, &layout, None);
    ui.painter().line_segment(
        [
            rect.left_bottom() - vec2(0.0, 1.0),
            rect.right_bottom() - vec2(0.0, 1.0),
        ],
        Stroke::new(1.0, LINK),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp
}

fn draw_day(ui: &mut Ui, label: &str) {
    // `.mx-day`: 0.72 rem, upper case, `letter-spacing:0.04em`, a 1 px rule either side 0.5 rem
    // away; the timeline's `gap:0.55rem` above it.
    ui.add_space(11.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 15.0), Sense::hover());
    let size = 14.4;
    let spacing = 0.04 * size;
    let text = label.to_uppercase();
    let widths: Vec<f32> = text
        .chars()
        .map(|c| paint::text_w(ui, &c.to_string(), size, false) + spacing)
        .collect();
    let total: f32 = widths.iter().sum();
    let x0 = rect.center().x - total / 2.0;
    let mut x = x0;
    for (c, w) in text.chars().zip(&widths) {
        paint::glyph(ui, Pos2::new(x, rect.top()), &c.to_string(), size, DIM);
        x += w;
    }
    paint::announce(
        ui,
        Rect::from_min_size(Pos2::new(x0, rect.top()), vec2(total, 15.0)),
        label,
    );
    let y = rect.center().y.floor() + 0.5;
    let stroke = Stroke::new(1.0, SEPARATOR_COLOR);
    ui.painter()
        .line_segment([Pos2::new(rect.left(), y), Pos2::new(x0 - 10.0, y)], stroke);
    ui.painter().line_segment(
        [Pos2::new(x0 + total + 10.0, y), Pos2::new(rect.right(), y)],
        stroke,
    );
}

const SEPARATOR_COLOR: Color32 = Color32::from_rgb(0x2c, 0x2a, 0x28);

fn draw_header(ui: &mut Ui, ev: &EventVm, ctx: &TimelineCtx<'_>) {
    let name = ctx.host.display_name(&ev.sender, &ev.sender_name);
    // `.mx-grp-head`: the 46 px avatar, the name and the time 0.5 rem to its right, then the 6 px
    // (`margin-bottom:0.15rem` and the group's gap) before the first message.
    ui.add_space(11.0);
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), AVATAR + 6.0), Sense::hover());
    let mxc = ctx.host.avatar_mxc(&ev.sender);
    let tex = ctx.host.avatar(&ev.sender, mxc.as_deref());
    let av = Rect::from_min_size(rect.min, vec2(AVATAR, AVATAR));
    crate::ui_util::paint_avatar(ui, av, 0.35 * REM, 16.0, &ev.sender, &name, tex);
    let x = rect.left() + AVATAR + 10.0;
    let w = paint::line(
        ui,
        Pos2::new(x, rect.top() + 13.0),
        &name,
        20.0,
        Color32::from_rgb(0xf0, 0xee, 0xea),
        true,
        (rect.right() - x).max(8.0),
    );
    let rel = fmt_relative(ev.ts as i64, ctx.now_ms, ctx.clock);
    let tx = x + w + 10.0;
    paint::text(ui, Pos2::new(tx, rect.top() + 15.0), &rel, 15.6, DIM, false);
    let tw = paint::text_w(ui, &rel, 15.6, false);
    let r = ui.interact(
        Rect::from_min_size(Pos2::new(tx, rect.top() + 15.0), vec2(tw, 16.0)),
        ui.scope_id().with(("mx-time", ev.key())),
        Sense::hover(),
    );
    r.on_hover_ui(|ui| {
        house_label(ui, &full_date(ev.ts as i64, ctx), 15.0, TEXT);
    });
    let a = ui.interact(av, ui.scope_id().with(("mx-av", ev.key())), Sense::hover());
    a.on_hover_ui(|ui| {
        house_label(ui, &name, 16.0, TEXT);
    });
}

/// The group header's tooltip: the full local date and time (`toLocaleString`, fixed layout).
pub fn full_date(ts: i64, ctx: &TimelineCtx<'_>) -> String {
    let c = ctx.clock.civil(ts);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        c.year,
        c.month0 + 1,
        c.day,
        c.hour,
        c.minute
    )
}

/// The gutter of a row (MATRIX-52).
#[derive(Debug, Clone, Default)]
struct RowStatus {
    sent: bool,
    readers: Vec<Reader>,
}

fn row_status(ev: &EventVm, sent_check: &Option<String>, ctx: &TimelineCtx<'_>) -> RowStatus {
    let mut readers = ev
        .event_id
        .as_ref()
        .and_then(|id| ctx.receipts.get(id))
        .cloned()
        .unwrap_or_default();
    // By user id, `localeCompare` (MATRIX-52).
    readers
        .sort_by(|a, b| pa_matrix_model::compat::collate::locale_compare(&a.user_id, &b.user_id));
    RowStatus {
        sent: ev.event_id.is_some() && ev.event_id == *sent_check,
        readers,
    }
}

struct RowCtx<'a, 'c> {
    ctx: &'a TimelineCtx<'c>,
    scope: &'a mut SelectionScope,
    block_ids: &'a mut Vec<u64>,
    requested: &'a mut HashSet<String>,
    copied: &'a mut HashMap<u64, f64>,
    last_copy_block: &'a mut Option<u64>,
    now_secs: f64,
    menu_open: bool,
    lightbox: &'a mut Option<Lightbox>,
    flash: f32,
    status: RowStatus,
    menu_anchor: Option<Rect>,
    opened_menu: Option<(MsgActions, Rect)>,
}

fn convert_kit(out: &mut Vec<Intent>, kit: Vec<KitIntent>) {
    for k in kit {
        match k {
            KitIntent::OpenLink(url) => match user_id_from_permalink(&url) {
                Some(id) => out.push(Intent::OpenUser(id)),
                None => out.push(Intent::OpenLink(url)),
            },
            other => out.push(Intent::Kit(other)),
        }
    }
}

/// Draws one block of user text; link clicks (including the schemes the kit does not open) become
/// intents, and a matrix.to user link opens the user card.
fn body_text(
    rc: &mut RowCtx<'_, '_>,
    ui: &mut Ui,
    id: u64,
    text: &RichText,
    opts: &UserTextOpts,
    out: &mut Vec<Intent>,
) -> Rect {
    let mut kit = Vec::new();
    let idx = rc.block_ids.len();
    rc.block_ids.push(id);
    let r = user_text_in(ui, rc.scope, idx, text, opts, &mut kit);
    let kit_opened = kit.iter().any(|k| matches!(k, KitIntent::OpenLink(_)));
    convert_kit(out, kit);
    if r.clicked()
        && !kit_opened
        && let Some(p) = r.interact_pointer_pos()
    {
        let host = pa_kit::TextHost::of(ui.ctx());
        let max_w = opts.wrap.then(|| r.rect.width().max(1.0));
        let layout = host.layout(
            ui.ctx(),
            text,
            opts.size,
            opts.line_height,
            opts.color,
            max_w,
            opts.align,
        );
        if let Some(t) = layout.link_at(p.x - r.rect.left(), p.y - r.rect.top()) {
            // The kit opens http(s) itself; everything else an allowed scheme lets through.
            if let Some(id) = user_id_from_permalink(t) {
                out.push(Intent::OpenUser(id));
            } else {
                out.push(Intent::OpenLink(t.to_owned()));
            }
        }
    }
    r.rect
}

/// What one line of a flattened body is: running text, or an item of a list.
enum Piece {
    Text(RichText),
    Item {
        depth: usize,
        /// `None` for a bullet, else `1.`, `2.` ...
        number: Option<String>,
        text: RichText,
    },
}

/// A flattened block as the lines the original lays out separately: the lines of a list become
/// items (the flattener marks them `"• "` / `"3. "` after two spaces a level), every other run of
/// lines stays one block.
fn split_pieces(t: &RichText) -> Vec<Piece> {
    let mut lines: Vec<Vec<pa_text::Span>> = vec![Vec::new()];
    for span in &t.spans {
        for (i, part) in span.text.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                let Some(last) = lines.last_mut() else {
                    continue;
                };
                last.push(pa_text::Span {
                    text: part.to_owned(),
                    style: span.style.clone(),
                });
            }
        }
    }
    let mut out: Vec<Piece> = Vec::new();
    for line in lines {
        let item = line.first().and_then(|first| {
            let pad = first.text.len() - first.text.trim_start_matches(' ').len();
            let rest = &first.text[pad..];
            let number = if rest == "\u{2022} " {
                Some(None)
            } else {
                let digits = rest.strip_suffix(". ")?;
                (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| Some(format!("{digits}.")))
            }?;
            Some((pad / 2, number))
        });
        match item {
            Some((depth, number)) => out.push(Piece::Item {
                depth,
                number,
                text: RichText {
                    spans: line[1..].to_vec(),
                },
            }),
            None => match out.last_mut() {
                Some(Piece::Text(prev)) => {
                    prev.push("\n", SpanStyle::default());
                    prev.spans.extend(line);
                }
                _ => out.push(Piece::Text(RichText { spans: line })),
            },
        }
    }
    out
}

/// Inline code in the original is a chip: `padding:0 0.2rem` inside a 2 px border, so the words
/// either side of it are 12 px apart from its letters. The padding is set as no-break spaces at
/// draw time.
fn pad_code(t: &RichText) -> RichText {
    let mut out = t.clone();
    for s in &mut out.spans {
        if s.style.code {
            s.text = format!("\u{a0}{}\u{a0}", s.text);
        }
    }
    out
}

/// The padding of [`pad_code`] is drawing only: text copied out of such a block must be the
/// message's own. A chip selected whole loses both of its no-break spaces, and so does a selection
/// that starts or ends on one. (A selection that ends INSIDE a chip keeps the one before it, which
/// pastes as a space.)
fn unpad_copies(intents: &mut [Intent], t: &RichText) {
    for i in intents {
        let Intent::Kit(KitIntent::Copy(text)) = i else {
            continue;
        };
        for s in t.spans.iter().filter(|s| s.style.code) {
            *text = text.replace(&format!("\u{a0}{}\u{a0}", s.text), &s.text);
        }
        *text = text.trim_matches('\u{a0}').to_owned();
    }
}

/// A block of text with its inline code drawn as the original draws it: the deep-inset box is only
/// 21 px tall, with a 2 px border and a 0.25 rem radius (pa-text paints the box a whole line
/// tall and borderless, so the rest of its height is covered and the border drawn over it).
fn text_with_chips(
    rc: &mut RowCtx<'_, '_>,
    ui: &mut Ui,
    id: u64,
    t: &RichText,
    opts: &UserTextOpts,
    out: &mut Vec<Intent>,
) -> Rect {
    if !t.spans.iter().any(|s| s.style.code) {
        return body_text(rc, ui, id, t, opts, out);
    }
    let padded = pad_code(t);
    let width = ui.available_width().max(1.0);
    let before = out.len();
    let rect = body_text(rc, ui, id, &padded, opts, out);
    unpad_copies(&mut out[before..], t);
    let host = pa_kit::TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &padded,
        opts.size,
        opts.line_height,
        opts.color,
        opts.wrap.then_some(width),
        opts.align,
    );
    let mut at = 0;
    for span in &padded.spans {
        let end = at + span.text.len();
        if span.style.code {
            for r in layout.selection_rects(at..end) {
                let cy = rect.top() + (r[1] + r[3]) / 2.0 - 0.75;
                let chip = Rect::from_min_max(
                    Pos2::new(rect.left() + r[0], cy - 10.5),
                    Pos2::new(rect.left() + r[2], cy + 10.5),
                );
                let line = Rect::from_min_max(
                    Pos2::new(chip.left(), rect.top() + r[1]),
                    Pos2::new(chip.right(), rect.top() + r[3]),
                );
                let p = ui.painter();
                p.rect_filled(
                    Rect::from_min_max(line.min, Pos2::new(line.right(), chip.top())),
                    0.0,
                    SURFACE,
                );
                p.rect_filled(
                    Rect::from_min_max(Pos2::new(line.left(), chip.bottom()), line.max),
                    0.0,
                    SURFACE,
                );
                p.rect_stroke(
                    chip,
                    0.25 * REM,
                    Stroke::new(BORDER_WIDTH, BORDER),
                    egui::StrokeKind::Inside,
                );
            }
        }
        at = end;
    }
    rect
}

/// A formatted block: a list is drawn as the original draws it (`ul{padding-left:1.3rem}`, items
/// `0.1rem` apart, a disc outside the text, `p{margin-bottom:0.4rem}` before and after it).
fn rich_text_block(
    rc: &mut RowCtx<'_, '_>,
    ui: &mut Ui,
    id: u64,
    t: &RichText,
    opts: &UserTextOpts,
    out: &mut Vec<Intent>,
) {
    let pieces = split_pieces(t);
    if !pieces.iter().any(|p| matches!(p, Piece::Item { .. })) {
        text_with_chips(rc, ui, id, t, opts, out);
        return;
    }
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut prev_item: Option<bool> = None;
        for (k, piece) in pieces.iter().enumerate() {
            let pid = id.wrapping_add((k as u64 + 1) << 40);
            let is_item = matches!(piece, Piece::Item { .. });
            if let Some(pi) = prev_item {
                ui.add_space(if pi && is_item { 2.0 } else { 8.0 });
            }
            prev_item = Some(is_item);
            match piece {
                Piece::Text(text) => {
                    text_with_chips(rc, ui, pid, text, opts, out);
                }
                Piece::Item {
                    depth,
                    number,
                    text,
                } => {
                    let indent = 26.0 * (*depth as f32 + 1.0);
                    let left = ui.cursor().left();
                    let top = ui.cursor().top();
                    let rect = Rect::from_min_max(
                        Pos2::new(left + indent, top),
                        Pos2::new(ui.max_rect().right(), top + 100_000.0),
                    );
                    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                        ui.set_min_height(opts.line_height);
                        text_with_chips(rc, ui, pid, text, opts, out);
                    });
                    let x = left + indent;
                    let cy = top + opts.line_height / 2.0 + 1.25;
                    match number {
                        None if *depth == 0 => {
                            ui.painter()
                                .circle_filled(Pos2::new(x - 15.0, cy), 3.0, opts.color);
                        }
                        None => {
                            ui.painter().circle_stroke(
                                Pos2::new(x - 15.0, cy),
                                2.5,
                                Stroke::new(1.0, opts.color),
                            );
                        }
                        Some(n) => {
                            let w = paint::text_w(ui, n, BODY, false);
                            paint::text_nolabel(
                                ui,
                                Pos2::new(x - 6.0 - w, top + (opts.line_height - BODY) / 2.0),
                                n,
                                BODY,
                                opts.color,
                            );
                        }
                    }
                }
            }
        }
    });
}

fn row_text_opts(view: &RowView, deleted: bool) -> UserTextOpts {
    UserTextOpts {
        size: BODY,
        line_height: BODY * 1.5,
        color: if deleted {
            DIM
        } else if view.notice || view.emote {
            MUTED
        } else {
            TEXT
        },
        ..UserTextOpts::default()
    }
}

fn with_edited(mut rich: RichText) -> RichText {
    rich.push(
        "  (edited)",
        SpanStyle {
            color: Some([0x81, 0x85, 0x86, 255]),
            ..SpanStyle::default()
        },
    );
    rich
}

fn emote_prefix(mut rich: RichText) -> RichText {
    rich.spans.insert(
        0,
        pa_text::Span {
            text: "* ".into(),
            style: SpanStyle::default(),
        },
    );
    rich
}

fn draw_row(ui: &mut Ui, ev: &EventVm, rc: &mut RowCtx<'_, '_>, out: &mut Vec<Intent>) {
    let key = ev.key();
    let key_hash = hash_str(&key);
    let view = items::classify(ev);
    let failed = matches!(ev.echo, SendState::Failed(_));
    let pending = ev.echo == SendState::Sending;
    let actions = message_actions_for(ev, rc.ctx.composer_usable);
    let width = ui.available_width();
    let row_rect_top = ui.cursor().top();
    let outer = Frame::new()
        .inner_margin(Margin {
            left: if failed { 8 } else { 0 },
            right: 0,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(width - if failed { 8.0 } else { 0.0 });
            if pending {
                ui.set_opacity(0.55);
            }
            // The reply quote.
            if let Some(q) = ev.reply.as_ref().filter(|_| !ev.redacted) {
                let (who, what, tip) = if q.missing {
                    (
                        texts::QUOTE_MISSING_WHO.to_owned(),
                        texts::QUOTE_MISSING_WHAT.to_owned(),
                        texts::QUOTE_MISSING_TIP.to_owned(),
                    )
                } else {
                    let who = if q.sender_name.is_empty() {
                        q.sender.clone()
                    } else {
                        q.sender_name.clone()
                    };
                    let tip = format!(
                        "In reply to {who}{}",
                        if q.text.is_empty() {
                            String::new()
                        } else {
                            format!(": {}", q.text)
                        }
                    );
                    (who, q.text.clone(), tip)
                };
                // `.mx-quote`: a 3 px rule, `padding:0.15rem 0 0.15rem 0.45rem`, who (15.6 px, bold)
                // over what (16 px), `margin-bottom:0.2rem`.
                let (qrect, r) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 39.0), Sense::click());
                let hovered = r.hovered();
                ui.painter().rect_filled(
                    Rect::from_min_size(qrect.min, vec2(3.0, qrect.height())),
                    0.0,
                    if hovered { LINK } else { BEVEL_TOP },
                );
                let tw = (qrect.width() - 12.0).max(8.0);
                paint::line(ui, qrect.min + vec2(12.0, 3.0), &who, 15.6, MUTED, true, tw);
                paint::line(
                    ui,
                    qrect.min + vec2(12.0, 20.0),
                    &what,
                    SMALL,
                    if hovered { MUTED } else { DIM },
                    false,
                    tw,
                );
                ui.add_space(4.0);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
                if r.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                let r = r.on_hover_ui(|ui| {
                    house_label(ui, &tip, 15.0, TEXT);
                });
                if r.clicked() {
                    out.push(Intent::JumpToReply(q.event_id.clone()));
                }
            }

            body_of_row(ui, ev, &view, key_hash, rc, out);

            if failed
                && house_link(ui, "Failed \u{2014} Retry", 15.0).clicked()
                && let Some(t) = &ev.txn_id
            {
                out.push(Intent::Retry(t.clone()));
            }

            // Reactions.
            if !ev.redacted && !ev.reactions.is_empty() {
                draw_reactions(ui, ev, out);
            }
            // The thread summary.
            if !ev.redacted
                && let Some(t) = &ev.thread
            {
                draw_thread(ui, t, out);
            }
            // The gutter.
            draw_status(ui, &rc.status, rc.ctx);
        });
    let rect = outer.response.rect;

    // The failed echo's left bar.
    if failed {
        ui.painter().rect_filled(
            Rect::from_min_max(rect.left_top(), Pos2::new(rect.left() + 3.0, rect.bottom())),
            0.0,
            DANGER,
        );
    }
    // The flash of a jumped-to row: rgba(231,218,0,.22) fading out.
    if rc.flash > 0.0 {
        ui.painter().rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(231, 218, 0, (0.22 * 255.0 * rc.flash) as u8),
        );
    }
    let _ = row_rect_top;

    // The `⋯` button, floating over the top-right corner.
    if actions.any {
        let hovered = ui.rect_contains_pointer(rect);
        if hovered || rc.menu_open {
            // `.mx-actions`: `top:-0.2rem; right:0`, `padding:0 0.35rem`, 0.95 rem.
            let side = vec2(37.0, 25.8);
            let btn = Rect::from_min_size(Pos2::new(rect.right() - side.x, rect.top() - 4.0), side);
            let id = ui.scope_id().with(("mx-menu", &key));
            let resp = ui.interact(btn, id, Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            paint::bevel_box(
                ui.painter(),
                btn,
                0.35 * REM,
                RAISED,
                BEVEL_TOP,
                BEVEL_BOTTOM,
            );
            let gw = paint::text_w(ui, "\u{22ef}", BODY, false);
            paint::text(
                ui,
                Pos2::new(btn.center().x - gw / 2.0, btn.center().y - BODY / 2.0),
                "\u{22ef}",
                BODY,
                if resp.hovered() { TEXT } else { MUTED },
                false,
            );
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "Message actions")
            });
            if resp.clicked() {
                rc.opened_menu = Some((actions, btn));
            }
            if rc.menu_open {
                rc.menu_anchor = Some(btn);
            }
        } else if rc.menu_open {
            // Keep following the row while its menu is open.
            let side = vec2(37.0, 25.8);
            rc.menu_anchor = Some(Rect::from_min_size(
                Pos2::new(rect.right() - side.x, rect.top() - 4.0),
                side,
            ));
        }
    }
}

fn body_of_row(
    ui: &mut Ui,
    ev: &EventVm,
    view: &RowView,
    key_hash: u64,
    rc: &mut RowCtx<'_, '_>,
    out: &mut Vec<Intent>,
) {
    let edited = items::shows_edited(ev, view);
    match &view.body {
        RowBody::Deleted => {
            let t = RichText {
                spans: vec![pa_text::Span {
                    text: items::DELETED_TEXT.into(),
                    style: SpanStyle {
                        italic: true,
                        ..SpanStyle::default()
                    },
                }],
            };
            body_text(rc, ui, key_hash, &t, &row_text_opts(view, true), out);
        }
        RowBody::Decrypting => {
            body_text(
                rc,
                ui,
                key_hash,
                &RichText::plain(items::DECRYPTING_TEXT),
                &row_text_opts(view, false),
                out,
            );
        }
        RowBody::Failure { text, code, action } => {
            let r = {
                let idx = rc.block_ids.len();
                rc.block_ids.push(key_hash);
                let mut sink = Vec::new();
                user_text_in(
                    ui,
                    rc.scope,
                    idx,
                    &RichText::plain(text.clone()),
                    &row_text_opts(view, true),
                    &mut sink,
                )
            };
            r.on_hover_ui(|ui| {
                house_label(ui, code, 15.0, TEXT);
            });
            if let Some(a) = action {
                let label = match a {
                    pa_matrix_session::utd::UtdAction::Unlock => "Unlock",
                    _ => "Verify",
                };
                if house_link(ui, label, 15.0).clicked() {
                    out.push(Intent::DecryptAction(*a));
                }
            }
        }
        RowBody::NoAddress(t) => {
            body_text(
                rc,
                ui,
                key_hash,
                &RichText::plain(t.clone()),
                &row_text_opts(view, false),
                out,
            );
        }
        RowBody::Plain(rich) => {
            let mut rich = rich.clone();
            if view.emote {
                rich = emote_prefix(rich);
            }
            if edited {
                rich = with_edited(rich);
            }
            body_text(rc, ui, key_hash, &rich, &row_text_opts(view, false), out);
        }
        RowBody::Rich(r) => {
            let mut blocks = r.blocks.clone();
            if view.emote {
                match blocks.first_mut() {
                    Some(crate::richhtml::Block::Text(t)) => *t = emote_prefix(t.clone()),
                    _ => blocks.insert(0, crate::richhtml::Block::Text(RichText::plain("* "))),
                }
            }
            if edited {
                match blocks.last_mut() {
                    Some(crate::richhtml::Block::Text(t)) => *t = with_edited(t.clone()),
                    _ => blocks.push(crate::richhtml::Block::Text(with_edited(
                        RichText::default(),
                    ))),
                }
            }
            for (n, b) in blocks.iter().enumerate() {
                let bid = key_hash.wrapping_add(n as u64 + 1);
                match b {
                    crate::richhtml::Block::Text(t) => {
                        rich_text_block(rc, ui, bid, t, &row_text_opts(view, false), out)
                    }
                    crate::richhtml::Block::Code { text, .. } => {
                        code_block(ui, bid, n == 0, text, rc, out)
                    }
                }
            }
            if r.truncated {
                house_label(ui, richhtml_note(), 15.0, WARN);
            }
        }
        RowBody::Picture(c) => draw_picture(ui, c, rc, out),
        RowBody::File(c) => draw_file(ui, c, rc, out),
    }
}

fn richhtml_note() -> &'static str {
    crate::richhtml::TRUNCATED_NOTE
}

/// A code block: monospace on the deep inset, with a hover `⧉` that copies the block's text minus
/// one trailing newline (✓ for 1.5 s).
fn code_block(
    ui: &mut Ui,
    bid: u64,
    first: bool,
    text: &str,
    rc: &mut RowCtx<'_, '_>,
    out: &mut Vec<Intent>,
) {
    let shown = text.strip_suffix('\n').unwrap_or(text).to_owned();
    let rich = RichText {
        spans: vec![pa_text::Span {
            text: shown.clone(),
            style: SpanStyle {
                code: true,
                ..SpanStyle::default()
            },
        }],
    };
    let resp = Frame::new()
        .fill(DEEP_INSET)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(0.35 * REM)
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let idx = rc.block_ids.len();
            rc.block_ids.push(bid);
            let mut kit = Vec::new();
            user_text_in(
                ui,
                rc.scope,
                idx,
                &rich,
                &UserTextOpts {
                    size: 17.0,
                    line_height: 24.0,
                    wrap: true,
                    ..UserTextOpts::default()
                },
                &mut kit,
            );
            convert_kit(out, kit);
        });
    let rect = resp.response.rect;
    let state = rc.copied.get(&bid).copied().filter(|t| *t > rc.now_secs);
    let failed = rc.copied.contains_key(&(bid ^ 1));
    if ui.rect_contains_pointer(rect) || state.is_some() {
        let btn = Rect::from_min_size(
            // The first block of a row clears the `⋯` button (`right: 2rem`).
            Pos2::new(
                rect.right() - 28.0 - if first { 34.0 } else { 0.0 },
                rect.top() + 4.0,
            ),
            vec2(24.0, 22.0),
        );
        let r = ui.interact(btn, ui.scope_id().with(("mx-copy", bid)), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Copy code"));
        ui.painter().rect_filled(btn, 4.0, RAISED);
        let glyph = if state.is_some() {
            if failed { "\u{2715}" } else { "\u{2713}" }
        } else {
            "\u{29c9}"
        };
        let host = pa_kit::TextHost::of(ui.ctx());
        let l = host.layout(
            ui.ctx(),
            &RichText::plain(glyph),
            16.0,
            0.0,
            MUTED,
            None,
            Align::Start,
        );
        let (w, h) = l.size();
        host.paint(
            ui.painter(),
            btn.center() - vec2(w / 2.0, h / 2.0),
            &l,
            None,
        );
        let r = r.on_hover_ui(|ui| {
            house_label(
                ui,
                if failed {
                    texts::COPY_FAILED_TIP
                } else {
                    "Copy"
                },
                15.0,
                TEXT,
            );
        });
        if r.clicked() {
            *rc.last_copy_block = Some(bid);
            out.push(Intent::Kit(KitIntent::Copy(shown)));
        }
    }
}

/// How often a loading picture placeholder asks for a repaint. The pulse is a 1.4 s sine, so ten
/// frames a second (it was twenty) is still smooth; it costs a full egui run per request for as
/// long as the room is open and a picture is loading.
const PLACEHOLDER_PULSE_REPAINT: std::time::Duration = std::time::Duration::from_millis(100);

fn draw_picture(
    ui: &mut Ui,
    c: &pa_matrix_model::attach::ImageContent,
    rc: &mut RowCtx<'_, '_>,
    out: &mut Vec<Intent>,
) {
    let key = pa_matrix_model::attach::media_key_of(c.url.as_deref(), c.file.as_ref());
    let state = rc.ctx.host.picture(&key);
    if matches!(state, MediaState::Idle) && rc.requested.insert(key.clone()) {
        out.push(Intent::LoadPicture {
            content: Box::new(c.clone()),
            force: false,
        });
    }
    // The caption is the row's text (`.mx-has-img .mx-txt`: 0.8 rem, dim, 1.5 line height).
    let caption = match &state {
        MediaState::Ready { .. } => None,
        MediaState::Failed(e) => Some(format!(
            "\u{1f4ce} {} \u{2014} {e} (click to retry)",
            c.body
        )),
        _ => Some(format!("\u{1f4ce} {}", c.body)),
    };
    if let Some(cap) = caption {
        let idx = rc.block_ids.len();
        rc.block_ids.push(hash_str(&key));
        let mut sink = Vec::new();
        user_text_in(
            ui,
            rc.scope,
            idx,
            &RichText::plain(cap),
            &UserTextOpts {
                selectable: false,
                line_height: SMALL * 1.5,
                ..muted_opts(SMALL)
            },
            &mut sink,
        );
    }
    // `.mx-img`: at most 18 rem wide and 16 rem tall, the picture's own aspect, `margin-top:0.3rem`.
    ui.add_space(6.0);
    let max_w = (18.0 * REM)
        .min(c.w.unwrap_or(f64::INFINITY) as f32)
        .min(ui.available_width());
    let (w, h) = match (c.w, c.h) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => {
            let bh = max_w * (h / w) as f32;
            if bh > 16.0 * REM {
                (16.0 * REM * (w / h) as f32, 16.0 * REM)
            } else {
                (max_w, bh)
            }
        }
        _ => (max_w.min(8.0 * REM * 2.0), 8.0 * REM),
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let loading = matches!(state, MediaState::Loading | MediaState::Idle);
    let alpha = if loading && rc.ctx.window_visible {
        // The 1.4 s pulse, 0.55 <-> 0.85 ease-in-out.
        let phase = (rc.now_secs / 1.4 * std::f64::consts::TAU).sin() as f32;
        ui.ctx().request_repaint_after(PLACEHOLDER_PULSE_REPAINT);
        0.7 + 0.15 * phase
    } else {
        1.0
    };
    let failed = matches!(state, MediaState::Failed(_));
    {
        let p = ui.painter();
        p.rect_filled(rect, 0.45 * REM, DEEP_INSET.gamma_multiply(alpha));
        if let MediaState::Ready { texture, .. } = &state {
            p.image(
                *texture,
                rect.shrink(BORDER_WIDTH),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        paint::bevel_box(
            &p.clone(),
            rect,
            0.45 * REM,
            Color32::TRANSPARENT,
            Color32::from_rgb(0x2c, 0x2a, 0x28),
            BEVEL_BOTTOM,
        );
        if failed {
            p.rect_stroke(
                rect,
                0.45 * REM,
                Stroke::new(BORDER_WIDTH, DANGER),
                egui::StrokeKind::Inside,
            );
        }
    }
    match &state {
        MediaState::Ready { .. } => {
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                *rc.lightbox = Some(Lightbox {
                    content: Box::new(c.clone()),
                    key: key.clone(),
                    copy: None,
                });
            }
        }
        MediaState::Failed(_) => {
            if resp.clicked() {
                out.push(Intent::LoadPicture {
                    content: Box::new(c.clone()),
                    force: true,
                });
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
        }
        _ => {}
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &c.body));
}

fn draw_file(
    ui: &mut Ui,
    c: &pa_matrix_model::attach::FileContent,
    rc: &mut RowCtx<'_, '_>,
    out: &mut Vec<Intent>,
) {
    let key = pa_matrix_model::attach::media_key_of(c.url.as_deref(), c.file.as_ref());
    let state = rc.ctx.host.file(&key);
    let play = pa_matrix_model::attach::is_playable_video(c);
    let sub = match &state {
        FileState::Loading => "Downloading\u{2026}".to_owned(),
        FileState::Failed(e) => format!("{e} \u{2014} click to retry"),
        FileState::Idle => describe_file(c),
    };
    let verb = if play { "Play" } else { "Save" };
    // `.mx-file`: at most 18 rem wide, `margin-top:0.3rem`, `padding:0.4rem 0.5rem`, the glyph then
    // the name (17 px) over its description (15 px).
    ui.add_space(6.0);
    let w = (18.0 * REM).min(ui.available_width());
    let (rect, r) = ui.allocate_exact_size(vec2(w, 52.0), Sense::click());
    let failed = matches!(state, FileState::Failed(_));
    paint::bevel_box(
        ui.painter(),
        rect,
        0.45 * REM,
        RAISED,
        BEVEL_TOP,
        BEVEL_BOTTOM,
    );
    if failed {
        ui.painter().rect_stroke(
            rect,
            0.45 * REM,
            Stroke::new(BORDER_WIDTH, DANGER),
            egui::StrokeKind::Inside,
        );
    }
    let glyph = if play { "\u{25b6}" } else { "\u{1f4ce}" };
    paint::text(
        ui,
        Pos2::new(rect.left() + 12.0, rect.top() + 16.0),
        glyph,
        20.0,
        TEXT,
        false,
    );
    let tw = (rect.width() - 47.0 - 12.0).max(8.0);
    paint::line(
        ui,
        Pos2::new(rect.left() + 47.0, rect.top() + 11.0),
        &c.body,
        17.0,
        TEXT,
        false,
        tw,
    );
    paint::line(
        ui,
        Pos2::new(rect.left() + 47.0, rect.top() + 28.0),
        &sub,
        15.0,
        if failed { ERROR_TEXT_COLOR } else { DIM },
        false,
        tw,
    );
    if r.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let name = if state == FileState::Loading {
        c.body.clone()
    } else {
        format!("{verb} {}", c.body)
    };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    if r.clicked() && state != FileState::Loading {
        out.push(Intent::LoadFile {
            content: Box::new(c.clone()),
            play,
        });
    }
}

/// `#f6cdd4`, the pale red of a failed file's description (`.mx-file.failed .sub`).
const ERROR_TEXT_COLOR: Color32 = Color32::from_rgb(0xf6, 0xcd, 0xd4);

fn draw_reactions(ui: &mut Ui, ev: &EventVm, out: &mut Vec<Intent>) {
    // `.mx-reacts`: `margin-top:0.25rem; gap:0.25rem`, wrapping; `.mx-react`: a 0.6 rem pill,
    // `padding:0.05rem 0.35rem`, the key (17 px) and the count 0.25 rem after it (15.6 px).
    ui.add_space(5.0);
    let width = ui.available_width();
    let left = ui.cursor().left();
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    let mut rows = 1;
    let mut placed = Vec::new();
    for r in &ev.reactions {
        let key = reaction_label(&r.key);
        let n = r.count.to_string();
        let kw = paint::text_w(ui, &key, 17.0, false);
        let nw = paint::text_w(ui, &n, 15.6, false);
        let w = 2.0 * BORDER_WIDTH + 14.0 + kw + 5.0 + nw;
        if x > 0.0 && x + w > width {
            x = 0.0;
            y += 31.5 + 5.0;
            rows += 1;
        }
        placed.push((x, y, w, key, n, kw));
        x += w + 5.0;
    }
    let total_h = y + 31.5;
    let (area, _) = ui.allocate_exact_size(vec2(width, total_h), Sense::hover());
    let _ = (left, rows);
    for (r, (x, y, w, key, n, kw)) in ev.reactions.iter().zip(placed) {
        let rect = Rect::from_min_size(area.min + vec2(x, y), vec2(w, 31.5));
        let id = ui.scope_id().with(("mx-react", &ev.key(), &r.key));
        let resp = ui.interact(rect, id, Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let dim = if r.mine && r.pending { 0.6 } else { 1.0 };
        let (fill, top, bottom, text) = if r.mine {
            (PRIMARY, PRIMARY_TOP, PRIMARY_BOTTOM, Color32::WHITE)
        } else {
            (
                SEGMENT_ON,
                BEVEL_TOP,
                BEVEL_BOTTOM,
                if resp.hovered() { TEXT } else { MUTED },
            )
        };
        paint::bevel_box(
            ui.painter(),
            rect,
            0.6 * REM,
            fill.gamma_multiply(dim),
            top.gamma_multiply(dim),
            bottom.gamma_multiply(dim),
        );
        let cy = rect.center().y;
        paint::text(
            ui,
            Pos2::new(rect.left() + 9.0, cy - 8.5),
            &key,
            17.0,
            text.gamma_multiply(dim),
            false,
        );
        paint::text(
            ui,
            Pos2::new(rect.left() + 9.0 + kw + 5.0, cy - 7.8),
            &n,
            15.6,
            text.gamma_multiply(dim),
            false,
        );
        let label = format!("{key} {}", r.count);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        let tip = reaction_tip(r);
        let resp = resp.on_hover_ui(|ui| {
            let mut sink = Vec::new();
            let mut sc = SelectionScope::default();
            user_text_in(
                ui,
                &mut sc,
                0,
                &RichText::plain(tip.clone()),
                &UserTextOpts {
                    size: 15.0,
                    selectable: false,
                    wrap: false,
                    ..UserTextOpts::default()
                },
                &mut sink,
            );
        });
        if resp.clicked()
            && let Some(id) = &ev.event_id
        {
            out.push(Intent::React {
                id: id.clone(),
                key: r.key.clone(),
            });
        }
    }
}

/// `<names> reacted with <key>`.
pub fn reaction_tip(r: &ReactionVm) -> String {
    format!(
        "{} reacted with {}",
        r.sender_names.join(", "),
        reaction_label(&r.key)
    )
}

fn draw_thread(ui: &mut Ui, t: &ThreadInfoVm, out: &mut Vec<Intent>) {
    let count = match t.count {
        0 => "Thread".to_owned(),
        1 => "1 reply".to_owned(),
        n => format!("{n} replies"),
    };
    let last = if t.last_preview.is_empty() {
        String::new()
    } else {
        format!("{}: {}", t.last_sender_name, t.last_preview)
    };
    let tip = if t.unread > 0 {
        format!("Open thread \u{2014} {} unread", t.unread)
    } else if t.participated {
        "Open thread \u{2014} you are in it".to_owned()
    } else {
        "Open thread".to_owned()
    };
    let r = ui
        .scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
            Frame::new()
                .fill(if t.unread > 0 { RAISED } else { DEEP_INSET })
                .stroke(Stroke::new(
                    BORDER_WIDTH,
                    if t.highlight > 0 { HIGHLIGHT } else { BORDER },
                ))
                .corner_radius(0.35 * REM)
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        house_label(ui, "\u{1f9f5}", 17.0, MUTED);
                        house_label(ui, &count, 15.5, if t.participated { LIVE } else { LINK });
                        if !last.is_empty() {
                            let mut sink = Vec::new();
                            let mut sc = SelectionScope::default();
                            user_text_in(
                                ui,
                                &mut sc,
                                0,
                                &RichText::plain(last.clone()),
                                &UserTextOpts {
                                    wrap: false,
                                    selectable: false,
                                    color: DIM,
                                    ..muted_opts(15.5)
                                },
                                &mut sink,
                            );
                        }
                    });
                });
        })
        .response;
    if r.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let label = format!(
        "{count}{}. Open thread.",
        if t.unread > 0 {
            format!(", {} unread", t.unread)
        } else {
            String::new()
        }
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let r = r.on_hover_ui(|ui| {
        house_label(ui, &tip, 15.0, TEXT);
    });
    if r.clicked() {
        out.push(Intent::OpenThread(t.root_id.clone()));
    }
}

fn draw_status(ui: &mut Ui, s: &RowStatus, ctx: &TimelineCtx<'_>) {
    if s.readers.is_empty() && !s.sent {
        return;
    }
    // `.mx-status`: right-aligned, `margin-top:0.1rem`; the check is 0.8 rem in the live green, a
    // reader is a 1.05 rem square (25 px with its border) and they sit 0.15 rem apart.
    ui.add_space(2.0);
    let w = ui.available_width();
    if s.readers.is_empty() {
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 16.0), Sense::hover());
        let cw = paint::text_w(ui, "\u{2713}", 16.0, false);
        paint::text(
            ui,
            Pos2::new(rect.right() - cw, rect.top()),
            "\u{2713}",
            16.0,
            LIVE,
            false,
        );
        resp.on_hover_ui(|ui| {
            house_label(ui, "Sent", 15.0, TEXT);
        });
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(w, 25.0), Sense::hover());
    let mut right = rect.right();
    if s.readers.len() > MAX_RECEIPT_AVATARS {
        let names: Vec<&str> = s.readers.iter().map(|r| r.display_name.as_str()).collect();
        let rest: Vec<&str> = names[MAX_RECEIPT_AVATARS..].to_vec();
        let t = format!("+{}", s.readers.len() - MAX_RECEIPT_AVATARS);
        let tw = paint::text_w(ui, &t, 14.0, false);
        paint::text(
            ui,
            Pos2::new(right - tw, rect.center().y - 7.0),
            &t,
            14.0,
            DIM,
            false,
        );
        let r = ui.interact(
            Rect::from_min_size(Pos2::new(right - tw, rect.top()), vec2(tw, 25.0)),
            ui.scope_id().with("mx-more-readers"),
            Sense::hover(),
        );
        r.on_hover_ui(|ui| {
            house_label(ui, &rest.join("\n"), 14.0, TEXT);
        });
        right -= tw + 3.0;
    }
    for rd in s.readers.iter().take(MAX_RECEIPT_AVATARS).rev() {
        let mxc = rd
            .avatar_mxc
            .clone()
            .or_else(|| ctx.host.avatar_mxc(&rd.user_id));
        let tex = ctx.host.avatar(&rd.user_id, mxc.as_deref());
        let r = Rect::from_min_size(Pos2::new(right - 25.0, rect.top()), vec2(25.0, 25.0));
        crate::ui_util::paint_avatar(ui, r, 0.25 * REM, 10.0, &rd.user_id, &rd.display_name, tex);
        let h = ui.interact(
            r,
            ui.scope_id().with(("mx-reader", &rd.user_id)),
            Sense::hover(),
        );
        h.on_hover_ui(|ui| {
            house_label(ui, &rd.display_name, 16.0, TEXT);
        });
        right -= 25.0 + 3.0;
    }
}

// ---- popovers ---------------------------------------------------------------------------------

fn show_menu(
    ctx: &Context,
    state: &mut TimelineState,
    tctx: &TimelineCtx<'_>,
    panel: Rect,
    out: &mut Vec<Intent>,
) {
    let Some(menu) = state.menu.clone() else {
        return;
    };
    let Some(row) = state.rows.iter().find(|r| r.key() == menu.key).cloned() else {
        state.menu = None;
        return;
    };
    // Escape closes (consumed), Tab closes.
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab))
    {
        state.menu = None;
        return;
    }
    let id = Id::unique("mx-message-menu");
    let size_id = id.with("size");
    let known: Option<egui::Vec2> = ctx.data(|d| d.get_temp(size_id));
    let size = known.unwrap_or(vec2(15.0 * REM, 200.0));
    let pos = place_in_panel(menu.anchor, size, panel, false);
    let mut chosen: Option<MenuChoice> = None;
    let mut items: Vec<egui::Response> = Vec::new();
    let a = menu.actions;
    let area = Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            Frame::new()
                .fill(SURFACE)
                .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                .corner_radius(0.35 * REM)
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(14.0 * REM);
                    if a.react {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                            for k in QUICK_REACTIONS {
                                let r = crate::ui_util::emoji_cell(
                                    ui,
                                    k,
                                    32.0,
                                    false,
                                    &format!("React {k}"),
                                );
                                if r.clicked() {
                                    chosen = Some(MenuChoice::React((*k).to_owned()));
                                }
                                items.push(r);
                            }
                            let r = crate::ui_util::emoji_cell(
                                ui,
                                "\u{ff0b}",
                                32.0,
                                false,
                                "React with any emoji",
                            );
                            if r.clicked() {
                                chosen = Some(MenuChoice::ReactOther);
                            }
                            items.push(r);
                        });
                    }
                    let mut entry =
                        |ui: &mut Ui, icon: &str, label: &str, kind: MenuRowKind, c: MenuChoice| {
                            let r = menurow_kind(ui, &format!("{icon} {label}"), None, kind);
                            if r.clicked() {
                                chosen = Some(c);
                            }
                            items.push(r);
                        };
                    if a.copy {
                        entry(
                            ui,
                            "\u{29c9}",
                            "Copy text",
                            MenuRowKind::Normal,
                            MenuChoice::Copy,
                        );
                    }
                    if a.copy_image {
                        entry(
                            ui,
                            "\u{29c9}",
                            "Copy image",
                            MenuRowKind::Normal,
                            MenuChoice::CopyImage,
                        );
                    }
                    if a.reply {
                        entry(
                            ui,
                            "\u{21a9}",
                            "Reply",
                            MenuRowKind::Normal,
                            MenuChoice::Reply,
                        );
                    }
                    if a.thread {
                        entry(
                            ui,
                            "\u{1f9f5}",
                            "Reply in thread",
                            MenuRowKind::Normal,
                            MenuChoice::Thread,
                        );
                    }
                    if a.edit {
                        entry(
                            ui,
                            "\u{270e}",
                            "Edit",
                            MenuRowKind::Normal,
                            MenuChoice::Edit,
                        );
                    }
                    if a.remove {
                        entry(
                            ui,
                            "\u{1f5d1}",
                            "Delete",
                            MenuRowKind::Danger,
                            MenuChoice::Delete,
                        );
                    }
                });
        });
    // The menu owns the arrow keys: egui's own directional focus would otherwise take them.
    for r in &items {
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                r.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..egui::EventFilter::default()
                },
            );
        });
    }
    // The first entry takes the focus when the menu opens; the arrow keys, Home and End walk the
    // entries (wrapping), Enter and Space activate the focused one (egui's button behaviour).
    if state.menu_fresh {
        state.menu_fresh = false;
        state.menu_focus = Some(0);
        if let Some(first) = items.first() {
            first.request_focus();
        }
    } else if !items.is_empty() {
        // The index from the previous frame: egui itself moves the focus on an arrow key before
        // this code runs, and counting from where it landed would step twice.
        let at = state.menu_focus;
        let step = if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
            Some(1)
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
            Some(-1)
        } else {
            None
        };
        let n = items.len() as isize;
        let target = if let Some(d) = step {
            Some(match at {
                None => 0,
                Some(i) => (i as isize + d).rem_euclid(n) as usize,
            })
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Home)) {
            Some(0)
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::End)) {
            Some(items.len() - 1)
        } else {
            None
        };
        if let Some(t) = target {
            items[t].request_focus();
            state.menu_focus = Some(t);
        } else if let Some(i) = items.iter().position(egui::Response::has_focus) {
            state.menu_focus = Some(i);
        }
    }
    let rect = area.response.rect;
    if known != Some(rect.size()) {
        ctx.data_mut(|d| d.insert_temp(size_id, rect.size()));
        ctx.request_repaint();
    }
    let outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !rect.contains(p) && !menu.anchor.contains(p))
    });
    let Some(c) = chosen else {
        if outside {
            state.menu = None;
        }
        return;
    };
    state.menu = None;
    let Some(event_id) = row.event_id.clone() else {
        return;
    };
    match c {
        MenuChoice::React(k) => out.push(Intent::React {
            id: event_id,
            key: k,
        }),
        MenuChoice::ReactOther => {
            state.react_target = Some(event_id);
            state.react_picker.open();
            state.menu_anchor_for_picker(menu.anchor);
        }
        MenuChoice::Copy => {
            if let pa_matrix_model::RowKind::Message { body, .. } = &row.kind {
                out.push(Intent::Kit(KitIntent::Copy(body.clone())));
            }
        }
        MenuChoice::CopyImage => {
            if let pa_matrix_model::RowKind::Message { image: Some(i), .. } = &row.kind {
                out.push(Intent::CopyPicture(i.clone()));
            }
        }
        MenuChoice::Reply => {
            let body = match &row.kind {
                pa_matrix_model::RowKind::Message { body, .. } => body.clone(),
                _ => String::new(),
            };
            let name = tctx.host.display_name(&row.sender, &row.sender_name);
            out.push(Intent::StartReply(crate::composer::ReplyTarget {
                event_id,
                name,
                body,
            }));
        }
        MenuChoice::Thread => out.push(Intent::ReplyInThread(event_id)),
        MenuChoice::Edit => {
            let body = match &row.kind {
                pa_matrix_model::RowKind::Message { body, .. } => body.clone(),
                _ => String::new(),
            };
            out.push(Intent::StartEdit { id: event_id, body });
        }
        MenuChoice::Delete => out.push(Intent::Redact(event_id)),
    }
    let _ = tctx;
}

enum MenuChoice {
    React(String),
    ReactOther,
    Copy,
    CopyImage,
    Reply,
    Thread,
    Edit,
    Delete,
}

impl TimelineState {
    fn menu_anchor_for_picker(&mut self, anchor: Rect) {
        self.react_anchor = anchor;
    }
}

fn show_react_picker(ctx: &Context, state: &mut TimelineState, panel: Rect, out: &mut Vec<Intent>) {
    if !state.react_picker.is_open() {
        return;
    }
    let anchor = state.react_anchor;
    let id = Id::unique("mx-react-picker");
    match state
        .react_picker
        .show(ctx, id, anchor, panel, &mut state.recents)
    {
        PickerEvent::Picked(e) => {
            if let Some(t) = state.react_target.take() {
                out.push(Intent::React { id: t, key: e });
            }
        }
        PickerEvent::Closed => state.react_target = None,
        PickerEvent::None => {}
    }
}

/// `.mx-lightbox::backdrop{background:rgba(0,0,0,.72)}`.
const LIGHTBOX_BACKDROP: Color32 = Color32::from_black_alpha(184);
/// `.mx-lightbox{padding:0.6rem}`.
const LIGHTBOX_PAD: f32 = 0.6 * REM;
/// `.mx-lightbox-bar{gap:0.5rem;margin-bottom:0.5rem}`.
const LIGHTBOX_GAP: f32 = 0.5 * REM;
/// A `.pa-b`: 17 px type, 8 px of padding and a 2 px border above and below.
const LIGHTBOX_BAR_H: f32 = 37.0;

/// How large the lightbox draws a picture of `natural` pixels in a window of `screen`: its own
/// size, scaled DOWN (never up) to fit `max-width:100%` of a box that is at most
/// `min(94vw, 80rem)` wide and `max-height:calc(92vh - 4rem)`.
pub(crate) fn lightbox_picture_size(natural: egui::Vec2, screen: egui::Vec2) -> egui::Vec2 {
    let max_w = lightbox_max_content_width(screen);
    let max_h = (0.92 * screen.y - 4.0 * REM).max(1.0);
    let k = (max_w / natural.x.max(1.0))
        .min(max_h / natural.y.max(1.0))
        .min(1.0);
    natural * k
}

/// The widest the lightbox's content may be (the box less its padding and border).
fn lightbox_max_content_width(screen: egui::Vec2) -> f32 {
    ((0.94 * screen.x).min(80.0 * REM) - 2.0 * (LIGHTBOX_PAD + BORDER_WIDTH)).max(1.0)
}

/// The full-size viewer (`openImageViewer`): a modal box in the middle of the WINDOW, over a
/// backdrop that covers everything else. The box is the panel surface with the control bevel
/// (`.mx-lightbox`), as wide as its picture or its toolbar, whichever is wider; the toolbar is
/// the file name, then Copy, Save and Close; the picture is under it, centred. A press on the
/// backdrop or Escape closes it.
fn show_lightbox(
    ctx: &Context,
    state: &mut TimelineState,
    tctx: &TimelineCtx<'_>,
    now: f64,
    out: &mut Vec<Intent>,
) {
    let Some(lb) = state.lightbox.clone() else {
        return;
    };
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        state.lightbox = None;
        return;
    }
    let screen = ctx.content_rect();
    let mut close = false;
    Area::new(Id::unique("mx-lightbox"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (backdrop, bg) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(backdrop, 0.0, LIGHTBOX_BACKDROP);

            let copy_label = match lb.copy {
                Some((true, until)) if until > now => "\u{2713} Copied",
                Some((false, until)) if until > now => "Couldn't copy",
                _ => "Copy",
            };
            let buttons_w = pa_kit::btn_width(ui, copy_label)
                + pa_kit::btn_width(ui, "Save")
                + pa_kit::btn_width(ui, "Close")
                + 3.0 * LIGHTBOX_GAP;
            let host = pa_kit::TextHost::of(ui.ctx());
            let name = host.layout(
                ui.ctx(),
                &RichText::plain(lb.content.body.clone()),
                17.0,
                17.0,
                TEXT,
                None,
                Align::Start,
            );
            let picture = match tctx.host.picture(&lb.key) {
                MediaState::Ready { texture, size } => Some((
                    texture,
                    lightbox_picture_size(vec2(size[0] as f32, size[1] as f32), screen.size()),
                )),
                _ => None,
            };
            // Shrink-to-fit: the wider of the picture and the toolbar with its name in full,
            // within what the window allows.
            let picture_size = picture.map_or(vec2(0.0, 0.0), |(_, s)| s);
            let content_w = picture_size
                .x
                .max(name.size().0.ceil() + buttons_w)
                .min(lightbox_max_content_width(screen.size()));
            let content_h = LIGHTBOX_BAR_H
                + if picture.is_some() {
                    LIGHTBOX_GAP + picture_size.y
                } else {
                    0.0
                };
            let edge = LIGHTBOX_PAD + BORDER_WIDTH;
            // `inset:0;margin:auto`: centred, on whole pixels.
            let box_size = vec2(content_w + 2.0 * edge, content_h + 2.0 * edge);
            let frame = Rect::from_min_size((screen.center() - box_size / 2.0).floor(), box_size);
            // The box swallows presses, so only the backdrop closes.
            let on_box = ui.interact(frame, ui.scope_id().with("box"), Sense::click());
            pa_kit::bevel(ui.painter(), frame, 0.6 * REM, SURFACE);
            let content = frame.shrink(edge);

            let bar = Rect::from_min_size(content.min, vec2(content_w, LIGHTBOX_BAR_H));
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(bar)
                    .layout(Layout::right_to_left(egui::Align::Center)),
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(LIGHTBOX_GAP, 0.0);
                    if pa_kit::btn(ui, "Close", pa_kit::ButtonKind::Normal, false).clicked() {
                        close = true;
                    }
                    if pa_kit::btn(ui, "Save", pa_kit::ButtonKind::Normal, false).clicked() {
                        out.push(Intent::SavePicture(lb.content.clone()));
                    }
                    if pa_kit::btn(ui, copy_label, pa_kit::ButtonKind::Normal, false).clicked() {
                        out.push(Intent::CopyPicture(lb.content.clone()));
                    }
                    // `.nm{flex:1;overflow:hidden}`: the name has what the buttons leave.
                    let room = Rect::from_min_max(
                        bar.min,
                        Pos2::new((ui.cursor().right()).max(bar.left()), bar.bottom()),
                    );
                    host.paint(
                        &ui.painter().with_clip_rect(room),
                        Pos2::new(bar.left(), bar.center().y - name.size().1 / 2.0),
                        &name,
                        None,
                    );
                },
            );
            if let Some((texture, size)) = picture {
                let at = Pos2::new(
                    content.center().x - size.x / 2.0,
                    bar.bottom() + LIGHTBOX_GAP,
                );
                ui.painter().image(
                    texture as TextureId,
                    Rect::from_min_size(at, size),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            if bg.clicked() && !on_box.hovered() {
                close = true;
            }
        });
    if close {
        state.lightbox = None;
    }
}

#[cfg(test)]
mod chip_tests {
    use super::*;

    fn message() -> RichText {
        let mut t = RichText::plain("fix the ");
        t.push(
            "login",
            SpanStyle {
                code: true,
                ..SpanStyle::default()
            },
        );
        t.push(" bug", SpanStyle::default());
        t
    }

    fn copied(text: &str) -> String {
        let mut intents = vec![Intent::Kit(KitIntent::Copy(text.to_owned()))];
        unpad_copies(&mut intents, &message());
        match intents.remove(0) {
            Intent::Kit(KitIntent::Copy(t)) => t,
            other => panic!("not a copy: {other:?}"),
        }
    }

    #[test]
    fn text_copied_out_of_a_message_with_a_code_chip_is_the_message_itself() {
        let drawn: String = pad_code(&message())
            .spans
            .iter()
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(drawn, "fix the \u{a0}login\u{a0} bug");
        assert_eq!(copied(&drawn), "fix the login bug");
        // A selection that starts or ends on the chip's padding.
        assert_eq!(copied("\u{a0}login\u{a0}"), "login");
        assert_eq!(copied("the \u{a0}login\u{a0}"), "the login");
        assert_eq!(copied("\u{a0}login"), "login");
    }
}

#[cfg(test)]
mod lightbox_tests {
    use super::*;

    const WINDOW: egui::Vec2 = egui::Vec2::new(1600.0, 900.0);

    #[test]
    fn a_picture_that_fits_is_shown_at_its_own_size() {
        // The reference's 640x360 picture: the box around it is 668x435 in the original.
        assert_eq!(
            lightbox_picture_size(vec2(640.0, 360.0), WINDOW),
            vec2(640.0, 360.0)
        );
        // Never enlarged: an avatar stays the size it is.
        assert_eq!(
            lightbox_picture_size(vec2(40.0, 20.0), WINDOW),
            vec2(40.0, 20.0)
        );
    }

    #[test]
    fn a_tall_picture_is_scaled_to_the_height_the_window_leaves() {
        // `max-height:calc(92vh - 4rem)` = 828 - 80 = 748.
        let s = lightbox_picture_size(vec2(1080.0, 1350.0), WINDOW);
        assert!((s.y - 748.0).abs() < 1e-3, "{s:?}");
        assert!((s.x - 1080.0 * 748.0 / 1350.0).abs() < 1e-3, "{s:?}");
    }

    #[test]
    fn a_wide_picture_is_scaled_to_the_width_of_the_box() {
        // `max-width:min(94vw, 80rem)` = 1504, less the padding and the border on both sides.
        let s = lightbox_picture_size(vec2(4000.0, 400.0), WINDOW);
        assert!((s.x - (1504.0 - 28.0)).abs() < 1e-3, "{s:?}");
        // A window wider than 80 rem / 0.94 stops at 80 rem.
        let s = lightbox_picture_size(vec2(4000.0, 400.0), vec2(2560.0, 1440.0));
        assert!((s.x - (1600.0 - 28.0)).abs() < 1e-3, "{s:?}");
    }
}

#[cfg(test)]
mod pulse_tests {
    #[test]
    fn the_loading_placeholder_repaints_ten_times_a_second() {
        assert_eq!(
            super::PLACEHOLDER_PULSE_REPAINT,
            std::time::Duration::from_millis(100)
        );
    }
}
