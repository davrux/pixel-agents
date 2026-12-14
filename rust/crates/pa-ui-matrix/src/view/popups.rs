//! Everything that floats over the panel: the message menu (MATRIX-66), the emoji picker
//! (MATRIX-67), the user card (MATRIX-60), the lightbox (MATRIX-75), the upload confirmation
//! (MATRIX-70), the delete and sign-out confirmations (MATRIX-64, 16) and the toast (MATRIX-95).

use super::paint;
use bevy_egui::egui::{self, Align2, Color32, CornerRadius, Key, RichText, Sense, Stroke, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_matrix::text::actions::{QUICK_REACTIONS, message_actions_for};
use pa_matrix::text::emoji::{self, Body, Recents};
use pa_matrix::text::fmt::fmt_bytes;
use pa_matrix::text::texts as tt;
use pa_matrix::{MatrixCommand, RoomKey};

use super::room::insert_at_caret;
use super::widgets::{self, dim, muted};
use crate::media::{MediaStore, PicState};
use crate::state::{Chat, Fx, Popover, SaveRequest, is_mxid};

/// The popover's frame.
fn pop_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(tok::SURFACE)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(120),
        })
        .inner_margin(egui::Margin::same(6))
}

/// Shows the open popover; closes it on Escape or a press outside.
pub fn popover(ctx: &egui::Context, chat: &mut Chat, media: &mut MediaStore, recents: &mut Recents, panel: egui::Rect) {
    let Some(p) = chat.popover.clone() else { return };
    let (at, id) = match &p {
        Popover::Menu { at, .. } => (*at, "pa-mx-menu"),
        Popover::Emoji { react_to, at } => {
            // The picker places and dismisses itself (emojiPicker.ts does both its own way).
            if emoji_picker(ctx, chat, recents, panel, *at, react_to.as_deref()) {
                chat.popover = None;
            }
            return;
        }
        Popover::User { at, .. } => (*at, "pa-mx-user"),
    };
    let anchor = egui::pos2(at[0], at[1]);
    let width = 210.0;
    // Right-aligned to the anchor, clamped 6 px inside the panel.
    let x = (anchor.x - width).clamp(
        panel.left() + 6.0,
        (panel.right() - width - 6.0).max(panel.left() + 6.0),
    );
    let mut close = false;
    let area = egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(x, anchor.y.min(panel.bottom() - 120.0)))
        .show(ctx, |ui| {
            pop_frame().show(ui, |ui| {
                ui.set_width(width);
                match &p {
                    Popover::Menu { row, .. } => close = menu(ui, chat, row),
                    Popover::Emoji { .. } => {}
                    Popover::User { user_id, .. } => close = user_card(ui, chat, media, user_id),
                }
            });
        });
    let rect = area.response.rect;
    let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p)));
    let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    if close || esc || outside {
        chat.popover = None;
    }
}

fn menu(ui: &mut egui::Ui, chat: &mut Chat, row_key: &str) -> bool {
    let Some(key) = chat.open_key.clone() else { return true };
    let Some(row) = chat
        .timelines
        .get(&key)
        .and_then(|t| t.rows.iter().find(|r| r.key() == row_key))
        .cloned()
    else {
        return true;
    };
    let a = message_actions_for(&row, chat.composer_usable());
    let mut close = false;
    if a.react {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for q in QUICK_REACTIONS {
                if ui
                    .add(egui::Button::new(RichText::new(q).size(15.0)).fill(Color32::TRANSPARENT))
                    .clicked()
                {
                    chat.toggle_reaction(&row, q);
                    close = true;
                }
            }
            let plus = ui.add(egui::Button::new(RichText::new("\u{ff0b}").size(15.0)).fill(Color32::TRANSPARENT));
            let at = [plus.rect.right(), plus.rect.bottom()];
            if plus.on_hover_text("React with any emoji").clicked() {
                chat.popover = Some(Popover::Emoji {
                    react_to: Some(row_key.to_owned()),
                    at,
                });
            }
        });
        widgets::separator(ui);
    }
    let body = match &row.kind {
        pa_matrix::model::RowKind::Message { body, .. } => body.clone(),
        _ => String::new(),
    };
    if a.copy && kit::menu_row(ui, "\u{1f4cb} Copy text", None).clicked() {
        chat.fx.push(Fx::CopyText(body.clone()));
        chat.toast(crate::state::COPIED);
        close = true;
    }
    if a.copy_image
        && kit::menu_row(ui, "\u{1f4cb} Copy image", None).clicked()
        && let pa_matrix::model::RowKind::Message { image: Some(img), .. } = &row.kind
    {
        let k = crate::media::image_key(img);
        chat.send(MatrixCommand::FetchImage {
            key: format!("copy:{k}"),
            content: (**img).clone(),
        });
        close = true;
    }
    if a.reply && kit::menu_row(ui, "\u{21a9} Reply", None).clicked() {
        chat.start_reply(&row);
        close = true;
    }
    if a.thread
        && kit::menu_row(ui, "\u{21b3} Reply in thread", None).clicked()
        && let Some(id) = &row.event_id
    {
        let room = key.room_id.clone();
        chat.open_thread(&room, id);
        close = true;
    }
    if a.edit && kit::menu_row(ui, "\u{270e} Edit", None).clicked() {
        chat.start_edit(&row);
        close = true;
    }
    if a.remove
        && kit::menu_row(ui, "\u{1f5d1} Delete", None).clicked()
        && let Some(id) = &row.event_id
    {
        chat.confirm_delete = Some((key.clone(), id.clone()));
        close = true;
    }
    close
}

// ---- the emoji picker (emojiPicker.ts; `.mx-emoji` in matrixSkin.ts) ----------------------------
// Measured on the original at 1600x900 (`matrix-emoji` in native/tools/ui-compare/shots/matrix.mts).

/// `.mx-emoji`: 19 rem of content inside .4 rem of padding and the 2 px border (400 px over all).
const EP_INNER_W: f32 = 380.0;
const EP_PAD: f32 = 8.0;
/// The flex gap between the search field and the body.
const EP_GAP: f32 = 7.0;
/// `.mx-emoji-q`: a `.pa-input` at .85 rem.
const EP_SEARCH_H: f32 = 37.0;
const EP_SEARCH_TYPE: f32 = 17.0;
/// `.mx-emoji-body`: `max-height: 13rem`.
const EP_BODY_H: f32 = 260.0;
/// `.mx-emoji-h`: .72 rem capitals .04 em apart, 15 px high, .35 rem above (not the first one) and
/// .15 rem below.
const EP_HEAD_H: f32 = 15.0;
const EP_HEAD_TYPE: f32 = 14.4;
const EP_HEAD_ABOVE: f32 = 7.0;
const EP_HEAD_BELOW: f32 = 3.0;
/// `.mx-emoji-b`: 1.05 rem type on a 1.3 line, .15 rem padding and a 2 px border; the grid's gap is
/// .15 rem, its eight columns share the width.
const EP_CELL_H: f32 = 37.3;
const EP_CELL_GAP: f32 = 3.0;
const EP_CELL_TYPE: f32 = 21.0;
/// `.mx-emoji-none`: .8 rem, padded .3 rem .1 rem.
const EP_NONE_TYPE: f32 = 16.0;
/// messageMenu.ts's geometry, which the picker shares: the gap to its anchor and the least distance
/// to the panel's edge.
const EP_ANCHOR_GAP: f32 = 4.0;
const EP_EDGE: f32 = 6.0;
/// The composer's emoji button (the picker's anchor there), whose right-top corner is the anchor point.
const EP_BUTTON: Vec2 = Vec2::new(54.0, 40.0);
/// A row's `⋯` button, the anchor of a reaction: its height, for the placement below it.
const EP_ROW_BUTTON_H: f32 = 26.0;

/// What the picker keeps from one frame to the next.
#[derive(Clone, Default)]
struct PickerState {
    /// The search field's text.
    q: String,
    /// The grid cell with the keyboard focus (`None`: the search field has it).
    focus: Option<usize>,
    /// The frame it was last drawn in: a gap means it was closed since, and opens fresh.
    frame: Option<u64>,
    /// Where it was placed when it opened. It stays there: a search that shortens the list leaves
    /// the field where it is being typed into, as the original does (it places once).
    pos: Option<egui::Pos2>,
}

/// One emoji centred in `rect`, as the picture the browser draws. A sequence no single picture
/// stands for (two of the curated set are joined pairs, and anything may have been pasted) is drawn
/// as its parts, scaled down to the cell.
fn paint_cell_emoji(ui: &egui::Ui, rect: egui::Rect, e: &str) {
    let shown: String = e.chars().filter(|c| *c != '\u{200d}').collect();
    let w = paint::width(ui, &shown, EP_CELL_TYPE);
    let room = rect.width() - 6.0;
    let size = if w > room { (EP_CELL_TYPE * room / w).floor().max(8.0) } else { EP_CELL_TYPE };
    let w = if size < EP_CELL_TYPE { paint::width(ui, &shown, size) } else { w };
    paint::text(ui, rect.center().x - w / 2.0, rect.center().y, &shown, size, tok::TEXT);
}

/// The emoji picker: the search field over a scrolling body of eight-column sections, placed above
/// its anchor. Arrow keys walk the grid, Enter picks, Escape and a press outside close it. Returns
/// whether it is done (picked or dismissed).
fn emoji_picker(ctx: &egui::Context, chat: &mut Chat, recents: &mut Recents, panel: egui::Rect, at: [f32; 2], react_to: Option<&str>) -> bool {
    let state_id = egui::Id::new("pa-mx-emoji-state");
    let search_id = egui::Id::new("pa-mx-emoji-q");
    let frame = ctx.cumulative_frame_nr();
    let mut st: PickerState = ctx.data(|d| d.get_temp(state_id)).unwrap_or_default();
    let opened = st.frame.is_none_or(|f| f + 1 < frame);
    if opened {
        st = PickerState::default();
    }
    let mut want_search = opened;
    let mut scroll_to_focus = false;
    let mut picked: Option<String> = None;

    // Keys first, before a widget can read them: Enter and ↓ in the search field, the walk in the grid.
    let key = |k: Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    let mut body = emoji::body(&st.q, &recents.0);
    let count = body.cells().len();
    if ctx.memory(|m| m.focused()) == Some(search_id) {
        // Also the way back from the grid by a click into the field.
        st.focus = None;
        if key(Key::Enter) {
            picked = emoji::enter_pick(&st.q, &recents.0);
        } else if key(Key::ArrowDown) && count > 0 {
            st.focus = Some(0);
            scroll_to_focus = true;
        }
    } else if let Some(cell) = st.focus {
        for (k, walk) in [
            (Key::ArrowRight, emoji::Walk::Right),
            (Key::ArrowLeft, emoji::Walk::Left),
            (Key::ArrowDown, emoji::Walk::Down),
            (Key::ArrowUp, emoji::Walk::Up),
        ] {
            if key(k) {
                match emoji::walk(cell, count, walk) {
                    Some(n) => {
                        st.focus = Some(n);
                        scroll_to_focus = true;
                    }
                    // ↑ off the top hands the focus back to the search field.
                    None => {
                        st.focus = None;
                        want_search = true;
                    }
                }
                break;
            }
        }
        if key(Key::Enter) {
            picked = body.cells().get(cell).map(|c| c.0.clone());
        }
    }

    // Above the anchor when there is room (both anchors live in the lower half of the panel),
    // otherwise below it; right-aligned to it; inside the panel either way. Placed at its full size.
    let pos = *st.pos.get_or_insert_with(|| {
        let frame_w = 2.0 * (EP_PAD + tok::BORDER_W);
        let size = Vec2::new(EP_INNER_W + frame_w, EP_SEARCH_H + EP_GAP + EP_BODY_H + frame_w);
        let anchor_h = if react_to.is_some() { EP_ROW_BUTTON_H } else { EP_BUTTON.y };
        let above = at[1] - size.y - EP_ANCHOR_GAP;
        let below = at[1] + anchor_h + EP_ANCHOR_GAP;
        let top = if above >= panel.top() + EP_EDGE || below + size.y + EP_EDGE > panel.bottom() { above } else { below };
        let top = top.min(panel.bottom() - size.y - EP_EDGE).max(panel.top() + EP_EDGE);
        let left = (at[0] - size.x).max(panel.left() + EP_EDGE).min((panel.right() - size.x - EP_EDGE).max(panel.left() + EP_EDGE));
        egui::pos2(left, top)
    });

    let area = egui::Area::new(egui::Id::new("pa-mx-emoji"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(tok::SURFACE)
                .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                .corner_radius(CornerRadius::same(tok::PANEL_RADIUS))
                .shadow(egui::Shadow {
                    offset: [0, 12],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(140),
                })
                .inner_margin(egui::Margin::same(EP_PAD as i8))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    ui.set_width(EP_INNER_W);
                    let (field, _) = ui.allocate_exact_size(Vec2::new(EP_INNER_W, EP_SEARCH_H), Sense::hover());
                    let before = st.q.clone();
                    let search = kit::pa_input_sized(
                        ui,
                        field,
                        Some(search_id),
                        &mut st.q,
                        "",
                        false,
                        true,
                        emoji::SEARCH_MAX,
                        0.0,
                        EP_SEARCH_TYPE,
                        EP_SEARCH_TYPE,
                    );
                    if st.q.is_empty() {
                        // The placeholder sits on the box's centre line at this type size (a pixel lower
                        // than the stock field's, measured), in the browser's placeholder grey.
                        paint::text(ui, field.left() + 13.0, field.center().y, "Search \u{2014} or paste any emoji", EP_SEARCH_TYPE, Color32::from_rgb(0x75, 0x75, 0x75));
                    }
                    if want_search {
                        search.request_focus();
                    }
                    if ui.memory(|m| m.focused()) == Some(search.id) {
                        // The browser's focus ring, as on every `.pa-input` of this window.
                        let p = ui.painter();
                        p.rect_stroke(field, CornerRadius::same(7), Stroke::new(tok::BORDER_W, Color32::from_rgb(16, 16, 16)), egui::StrokeKind::Inside);
                        p.rect_stroke(field, CornerRadius::same(7), Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Outside);
                    }
                    let retyped = st.q != before;
                    if retyped {
                        // A new list: nothing in it is focused, and it starts at its top.
                        st.focus = None;
                        body = emoji::body(&st.q, &recents.0);
                    }
                    ui.add_space(EP_GAP);
                    kit::pa_scroll_k(ui, "pa-mx-emoji-body", EP_BODY_H, [false, true], 0.0, opened || retyped, 1.5, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        let w = ui.available_width();
                        match &body {
                            Body::Nothing(line) => {
                                let r = paint::row(ui, w, EP_NONE_TYPE + 12.0);
                                paint::text(ui, r.left() + 2.0, r.center().y, line, EP_NONE_TYPE, tok::DIM);
                            }
                            Body::Sections(sections) => {
                                let cell_w = (w - (emoji::COLS - 1) as f32 * EP_CELL_GAP) / emoji::COLS as f32;
                                let mut index = 0usize;
                                for (n, s) in sections.iter().enumerate() {
                                    if n > 0 {
                                        ui.add_space(EP_HEAD_ABOVE);
                                    }
                                    let head = paint::row(ui, w, EP_HEAD_H);
                                    kit::paint_spaced(ui.painter(), head.left(), head.center().y, &s.label, &paint::font(EP_HEAD_TYPE), tok::DIM, 0.04 * EP_HEAD_TYPE);
                                    ui.add_space(EP_HEAD_BELOW);
                                    let rows = s.entries.len().div_ceil(emoji::COLS);
                                    let grid = paint::row(ui, w, rows as f32 * EP_CELL_H + rows.saturating_sub(1) as f32 * EP_CELL_GAP);
                                    for (i, (e, name)) in s.entries.iter().enumerate() {
                                        let at = egui::pos2(
                                            grid.left() + (i % emoji::COLS) as f32 * (cell_w + EP_CELL_GAP),
                                            grid.top() + (i / emoji::COLS) as f32 * (EP_CELL_H + EP_CELL_GAP),
                                        );
                                        let rect = egui::Rect::from_min_size(at, Vec2::new(cell_w, EP_CELL_H));
                                        let focused = st.focus == Some(index);
                                        index += 1;
                                        if !focused && !ui.is_rect_visible(rect) {
                                            continue;
                                        }
                                        let cell = ui.interact(rect, ui.id().with(("pa-mx-emoji-b", index)), Sense::click());
                                        let cell = if name.is_empty() { cell } else { cell.on_hover_text(name) };
                                        if cell.hovered() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                            ui.painter().rect(rect, CornerRadius::same(7), tok::SEGMENT_ON, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
                                        }
                                        if focused {
                                            // The cell holds egui's focus so the keyboard stays with the window
                                            // (unfocused, the arrows would walk the avatar), and keeps the arrows
                                            // from egui's own focus walk: the grid walk above is the original's.
                                            cell.request_focus();
                                            ui.memory_mut(|m| {
                                                m.set_focus_lock_filter(cell.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() });
                                            });
                                            if scroll_to_focus {
                                                cell.scroll_to_me(None);
                                            }
                                            // `:focus-visible`: a 2 px outline 1 px off the box.
                                            ui.painter().rect_stroke(rect.expand(1.0), CornerRadius::same(8), Stroke::new(2.0, tok::LINK), egui::StrokeKind::Outside);
                                        }
                                        paint_cell_emoji(ui, rect, e);
                                        if cell.clicked() {
                                            picked = Some(e.clone());
                                        }
                                    }
                                }
                            }
                        }
                    });
                });
        });
    let rect = area.response.rect;
    // `.mx-emoji`'s inset shadow: a 2 px light band under the top border, a 3 px dark one above the bottom.
    ctx.layer_painter(area.response.layer_id).extend(kit::bevel_shapes(rect, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, tok::PANEL_RADIUS));
    st.frame = Some(frame);

    if let Some(e) = picked {
        // Remembered before the pick is acted on, as the original does.
        recents.push(&e);
        ctx.data_mut(|d| d.remove::<PickerState>(state_id));
        match react_to {
            Some(row_key) => {
                if let Some(row) = chat
                    .timeline()
                    .and_then(|t| t.rows.iter().find(|r| r.key() == row_key))
                    .cloned()
                {
                    chat.toggle_reaction(&row, &e);
                }
            }
            None => insert_at_caret(ctx, chat, &e),
        }
        return true;
    }
    ctx.data_mut(|d| d.insert_temp(state_id, st));
    // Escape closes, and so does a press outside the picker and its anchor (a press ON the
    // composer's button is that button's own toggle).
    let anchor = react_to.is_none().then(|| egui::Rect::from_min_max(egui::pos2(at[0] - EP_BUTTON.x, at[1]), egui::pos2(at[0], at[1] + EP_BUTTON.y)));
    let outside = !opened
        && ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p) && !anchor.is_some_and(|a| a.contains(p)))
        });
    outside || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
}

fn user_card(ui: &mut egui::Ui, chat: &mut Chat, media: &mut MediaStore, user_id: &str) -> bool {
    let name = chat
        .timeline()
        .and_then(|t| {
            t.rows
                .iter()
                .find(|r| r.sender == user_id)
                .map(|r| r.sender_name.clone())
        })
        .unwrap_or_else(|| user_id.to_owned());
    let mut close = false;
    ui.horizontal(|ui| {
        widgets::avatar(ui, media, &mut chat.out, user_id, &name, None, 36.0, Sense::hover());
        ui.vertical(|ui| {
            widgets::one_line(ui, RichText::new(&name).strong().color(tok::TEXT_BRIGHT));
            widgets::one_line(ui, RichText::new(user_id).size(12.0).color(tok::DIM));
        });
    });
    widgets::separator(ui);
    if user_id != chat.own_user() && kit::menu_row(ui, "\u{1f4ac} Message", None).clicked() {
        if is_mxid(user_id) {
            chat.open_dm(user_id);
        }
        close = true;
    }
    if chat.composer_usable() && chat.open_key.is_some() && kit::menu_row(ui, "@ Mention", None).clicked() {
        let token = if name == user_id {
            user_id.to_owned()
        } else {
            format!("@{name}")
        };
        let needs_space = chat.composer.text.chars().last().is_some_and(|c| !c.is_whitespace());
        let text = if needs_space {
            format!(" {token} ")
        } else {
            format!("{token} ")
        };
        insert_at_caret(ui.ctx(), chat, &text);
        close = true;
    }
    if kit::menu_row(ui, "\u{1f4cb} Copy user ID", None).clicked() {
        chat.fx.push(Fx::CopyText(user_id.to_owned()));
        chat.toast(crate::state::COPIED);
        close = true;
    }
    close
}

/// A modal window over a dimmed backdrop.
fn modal(ctx: &egui::Context, id: &str, width: f32, body: impl FnOnce(&mut egui::Ui)) -> bool {
    let screen = ctx.content_rect();
    let backdrop = egui::Area::new(egui::Id::new((id, "backdrop")))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(160));
            ui.allocate_rect(screen, Sense::click())
        });
    egui::Window::new(id)
        .id(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(ctx, |ui| {
            ui.set_width(width);
            egui::Frame::new().inner_margin(egui::Margin::same(14)).show(ui, body);
        });
    backdrop.inner.clicked()
}

/// The lightbox (`dialog.mx-lightbox`): a bar with the name and `Copy`, `Save`, `Close`, then the
/// picture at its own size (at most what the window leaves). Backdrop and Escape close.
pub fn lightbox(ctx: &egui::Context, chat: &mut Chat, media: &mut MediaStore) {
    let Some((key, name)) = chat.lightbox.clone() else {
        return;
    };
    let screen = ctx.content_rect();
    let backdrop = egui::Area::new(egui::Id::new("pa-mx-lightbox-backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter().rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(184));
            ui.allocate_rect(screen, Sense::click())
        })
        .inner;
    // The picture's size: natural, scaled down to `max-width: min(94vw, 80rem)` less the padding and
    // `max-height: calc(92vh - 4rem)`.
    let max_w = (screen.width() * 0.94).min(80.0 * tok::REM) - 28.0;
    let max_h = screen.height() * 0.92 - 4.0 * tok::REM;
    let (tex, size, next) = match media.pic(&key) {
        Some(PicState::Ready(p)) => {
            let (t, n) = p.frame_at(chat.now);
            let s = Vec2::new(p.size[0] as f32, p.size[1] as f32);
            let f = (max_w / s.x).min(max_h / s.y).min(1.0);
            (Some(t.id()), s * f, n)
        }
        _ => (None, Vec2::new(320.0, 180.0), None),
    };
    if let Some(n) = next {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(n.max(0.016)));
    }
    let failed = match media.pic(&key) {
        Some(PicState::Failed(e)) => Some(e.clone()),
        _ => None,
    };
    let inner_w = size.x + 24.0;
    let outer = Vec2::new(inner_w + 4.0, 4.0 + 24.0 + 47.0 + size.y);
    let rect = egui::Rect::from_center_size(screen.center() + Vec2::new(0.0, 0.5), outer);
    let mut close = false;
    egui::Area::new(egui::Id::new("pa-mx-lightbox"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.allocate_rect(rect, Sense::click());
            let p = ui.painter().clone();
            p.rect(rect, CornerRadius::same(12), tok::SURFACE, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
            kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 12);
            let inner = rect.shrink(2.0 + 12.0);
            // The bar: the name, then the three buttons from the right.
            let cy = inner.top() + 18.0;
            let btn = |ui: &mut egui::Ui, right: f32, label: &str| {
                let w = paint::width(ui, label, 17.0) + 2.0 * (14.0 + tok::BORDER_W);
                let r = egui::Rect::from_min_size(egui::pos2(right - w, cy - 18.5), Vec2::new(w, 37.0));
                (paint::button(ui, r, label, Tone::Plain, 17.0).clicked(), r.left())
            };
            let (c_close, l) = btn(ui, inner.right(), "Close");
            let (c_save, l) = btn(ui, l - 10.6, "Save");
            let (c_copy, l) = btn(ui, l - 10.6, "Copy");
            paint::text(ui, inner.left(), cy, &paint::ellipsize(ui, &name, 18.0, l - 10.6 - inner.left()), 18.0, tok::TEXT);
            close |= c_close;
            let at = egui::Rect::from_min_size(egui::pos2(inner.left(), inner.top() + 47.0), size);
            match (tex, &failed) {
                (Some(t), _) => {
                    ui.painter().image(t, at, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                (None, Some(e)) => {
                    paint::text(ui, at.left(), at.top() + 12.0, e, 17.0, Color32::from_rgb(0xf6, 0xcd, 0xd4));
                }
                _ => {
                    paint::text(ui, at.left(), at.top() + 12.0, "Loading\u{2026}", 17.0, tok::DIM);
                }
            }
            if c_save {
                // `full:<mxc>` is a room's picture (the address is all there is); `view:<key>` is a
                // message's, found again by its key because an encrypted one needs its `file`.
                let room_mxc = key.strip_prefix("full:");
                let plain = room_mxc.or_else(|| key.strip_prefix("view:")).unwrap_or(&key);
                let content = pa_matrix::model::attach::FileContent {
                    msgtype: "m.image".into(),
                    body: name.clone(),
                    mimetype: String::new(),
                    size: 0.0,
                    url: room_mxc.filter(|s| s.starts_with("mxc://")).map(str::to_owned),
                    file: None,
                };
                let content = find_image_file(chat, plain).unwrap_or(content);
                chat.saves.push(SaveRequest { key: format!("save:{key}"), name: pa_matrix::model::attach::sanitize_filename(&name, "image") });
                chat.send(MatrixCommand::FetchFile { key: format!("save:{key}"), content });
            }
            if c_copy {
                chat.fx.push(Fx::CopyImage(key.clone()));
            }
        });
    if close || backdrop.clicked() || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        chat.lightbox = None;
    }
}

/// The FileContent of the picture a lightbox shows (its encrypted address included).
fn find_image_file(chat: &Chat, key: &str) -> Option<pa_matrix::model::attach::FileContent> {
    let tl = chat.timeline()?;
    tl.rows.iter().find_map(|r| match &r.kind {
        pa_matrix::model::RowKind::Message { image: Some(i), .. } if crate::media::image_key(i) == key => {
            Some(crate::media::image_as_file(i))
        }
        _ => None,
    })
}

/// The confirm dialog for a picked file.
pub fn upload_dialog(ctx: &egui::Context, chat: &mut Chat) {
    let Some(f) = &chat.pending_file else { return };
    let picture = matches!(f.mime.as_str(), "image/png" | "image/jpeg" | "image/gif")
        || pa_matrix::model::attach::sniff_image_type(&f.bytes).is_some();
    let title = if picture {
        "Send this picture?"
    } else {
        "Send this file?"
    };
    let size = if f.bytes.is_empty() {
        "0 B".to_owned()
    } else {
        fmt_bytes(f.bytes.len() as f64)
    };
    let sub = upload_subtype(&f.mime)
        .map(|s| format!("{size} \u{b7} {s}"))
        .unwrap_or(size);
    let room = chat
        .row(&f.key.room_id)
        .map(|r| r.name.clone())
        .unwrap_or_else(|| f.key.room_id.clone());
    let encrypted = chat.row(&f.key.room_id).is_some_and(|r| r.encrypted);
    let (name, picked) = (f.name.clone(), f.picked);
    let mut choice = None;
    let backdrop = modal(ctx, "pa-mx-upload", 22.0 * tok::REM, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(17.0).color(tok::TEXT_BRIGHT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::close_button(ui).on_hover_text("Cancel (Esc)").clicked() {
                    choice = Some(false);
                }
            });
        });
        ui.label(RichText::new(if picture { "\u{1f5bc}" } else { "\u{1f4ce}" }).size(28.0));
        widgets::one_line(ui, RichText::new(&name).color(tok::TEXT_BRIGHT)).on_hover_text(&name);
        dim(ui, &sub);
        muted(ui, &format!("To {room}"));
        muted(
            ui,
            if encrypted {
                "\u{1f512} Encrypted before it leaves this device"
            } else {
                "Sent unencrypted"
            },
        );
        if picked > 1 {
            dim(
                ui,
                &format!("Only this one of {picked} files will be sent \u{2014} one at a time for now."),
            );
        }
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let send = kit::button(ui, "Send", Tone::Primary);
            if send.clicked() {
                choice = Some(true);
            }
            let cancel = kit::button(ui, "Cancel", Tone::Plain);
            if cancel.clicked() {
                choice = Some(false);
            }
            // Send is the default: paste a picture, press Enter, and it is on its way. It takes the
            // focus whenever neither button holds it (Enter on a focused button presses it), and
            // only then — so Tab can move to Cancel, where Enter cancels (native/ acfb8007).
            if !send.has_focus() && !cancel.has_focus() {
                send.request_focus();
            }
        });
    });
    if backdrop || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        choice = Some(false);
    }
    match choice {
        Some(true) => chat.confirm_file(),
        Some(false) => chat.pending_file = None,
        None => return,
    }
    // Answered: the message box has the keyboard again.
    chat.composer.focus = true;
}

/// `^[\w.+-]+\/([\w.+-]{1,24})$` of the raw OS type, upper-cased (octet-stream kept).
pub fn upload_subtype(mime: &str) -> Option<String> {
    let (a, b) = mime.split_once('/')?;
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'))
    };
    (ok(a) && ok(b) && b.len() <= 24).then(|| b.to_uppercase())
}

/// The delete confirmation (MATRIX-64) and the sign-out confirmation (MATRIX-16).
pub fn confirmations(ctx: &egui::Context, chat: &mut Chat) {
    if let Some((key, event_id)) = chat.confirm_delete.clone() {
        match kit::dialog(
            ctx,
            "pa-mx-delete",
            "Delete",
            tt::DELETE_CONFIRM,
            &[("Delete", Tone::Danger), ("Cancel", Tone::Plain)],
        ) {
            Some(0) => {
                chat.confirm_delete = None;
                if let crate::state::ComposerMode::Reply { event_id: e, .. }
                | crate::state::ComposerMode::Edit { event_id: e, .. } = &chat.composer.mode
                    && *e == event_id
                {
                    chat.cancel_mode();
                }
                redact(chat, key, event_id);
            }
            Some(_) => chat.confirm_delete = None,
            None => {}
        }
    }
    if let Some(room) = chat.manage.confirm_leave.clone() {
        // MATRIX-84: the room name at render time, else the id.
        let name = chat.row(&room).map_or_else(|| room.clone(), |r| r.name.clone());
        match kit::dialog(
            ctx,
            "pa-mx-leave",
            "Leave room",
            &format!("Leave {name}?"),
            &[("Leave", Tone::Danger), ("Cancel", Tone::Plain)],
        ) {
            Some(0) => chat.leave_room(&room),
            Some(_) => chat.manage.confirm_leave = None,
            None => {}
        }
    }
    if chat.confirm_sign_out {
        match kit::dialog(
            ctx,
            "pa-mx-signout",
            "Sign out",
            pa_matrix::session::texts::SIGN_OUT_CONFIRM,
            &[("Sign out", Tone::Danger), ("Cancel", Tone::Plain)],
        ) {
            Some(0) => {
                chat.confirm_sign_out = false;
                chat.send(MatrixCommand::Logout { hard: true });
            }
            Some(_) => chat.confirm_sign_out = false,
            None => {}
        }
    }
}

fn redact(chat: &mut Chat, key: RoomKey, event_id: String) {
    chat.send(MatrixCommand::Redact { key, event_id });
    chat.composer.focus = true;
}

/// The toast at the bottom of the panel; a click dismisses it.
pub fn toast(ctx: &egui::Context, chat: &mut Chat, panel: egui::Rect) {
    let Some((text, until)) = chat.toast.clone() else {
        return;
    };
    if chat.now >= until {
        chat.toast = None;
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64((until - chat.now).max(0.05)));
    let w = (panel.width() - 24.0).max(120.0);
    let area = egui::Area::new(egui::Id::new("pa-mx-toast"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(panel.left() + 12.0, panel.bottom() - 70.0))
        .show(ctx, |ui| {
            pop_frame().fill(tok::RAISED).show(ui, |ui| {
                ui.set_max_width(w);
                ui.label(RichText::new(&text).color(tok::TEXT_BRIGHT));
            })
        });
    if area.response.interact(Sense::click()).clicked() {
        chat.toast = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_subtypes() {
        assert_eq!(upload_subtype("image/png").as_deref(), Some("PNG"));
        assert_eq!(
            upload_subtype("application/octet-stream").as_deref(),
            Some("OCTET-STREAM")
        );
        assert_eq!(upload_subtype("text/html; charset=x"), None);
        assert_eq!(upload_subtype(""), None);
        assert_eq!(upload_subtype(&format!("a/{}", "b".repeat(25))), None);
    }
}
