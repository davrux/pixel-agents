//! The room list (MATRIX-36..42): tabs, filter, pinned invitations, rows, and the three ways to a
//! new room underneath — laid out at `matrixSkin.ts`'s own offsets.

use bevy_egui::egui::{self, Rect, Sense, Ui, pos2, vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_matrix::model::RoomRowVm;
use pa_matrix::text::fmt::{SystemClock, fmt_relative};

use super::paint::{self, G};
use crate::media::MediaStore;
use crate::state::{self, Chat, Tab, list_view, now_ms};

/// Draws the list.
pub fn rooms(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, g: G) {
    let rows = chat.rooms.clone();
    let v = list_view(&rows, chat.tab, &chat.filter);
    let (top, side, bottom) = g.pad();
    let gap = g.gap();
    let w = g.w - 2.0 * side;
    ui.add_space(top);
    // `.pa-seg`: the two tabs, 51 px, then a .85 rem margin under it.
    let r = paint::row(ui, g.w, 51.0);
    // `✓ Read all` beside the tabs while a joined room has something unread.
    let read_all = chat.read_all_offered();
    let label = if chat.manage.read_all_busy { "Marking\u{2026}" } else { "\u{2713} Read all" };
    let bw = if read_all { paint::button_w(ui, "\u{2713} Read all").max(paint::button_w(ui, "Marking\u{2026}")) } else { 0.0 };
    let seg_w = if read_all { (w - bw - 10.0).max(0.0) } else { w };
    let seg = Rect::from_min_size(pos2(side, r.top()), vec2(seg_w, 51.0));
    if read_all {
        let b = Rect::from_min_size(pos2(side + seg_w + 10.0, r.top() + 5.5), vec2(bw, 40.0));
        let busy = chat.manage.read_all_busy;
        let resp = ui
            .add_enabled_ui(!busy, |ui| paint::button(ui, b, label, Tone::Plain, 17.0))
            .inner
            .on_hover_text("Mark all messages as read");
        if resp.clicked() {
            chat.mark_all_read();
        }
    }
    let people = format!("People ({})", v.people);
    let groups = format!("Groups ({})", v.groups);
    let on = usize::from(chat.tab == Tab::Groups);
    if let Some(i) = kit::seg_at(ui, seg, &[&people, &groups], on) {
        chat.tab = if i == 0 { Tab::People } else { Tab::Groups };
    }
    if let Some(e) = chat.manage.read_all_error.clone() {
        ui.add_space(4.0);
        let r = paint::row(ui, g.w, 16.0);
        paint::text(ui, side + 3.0, r.center().y, &paint::ellipsize(ui, &e, 14.0, w - 6.0), 14.0, tok::DANGER_TOP);
        ui.add_space(gap + 1.0);
    } else {
        ui.add_space(gap + 17.0);
    }
    let r = paint::row(ui, g.w, 39.0);
    let filter = Rect::from_min_size(pos2(side, r.top()), vec2(w, 39.0));
    if chat.probe_focus_filter {
        ui.memory_mut(|m| m.request_focus(egui::Id::new("pa-mx-filter")));
    }
    let resp = kit::pa_input_id(ui, filter, Some(egui::Id::new("pa-mx-filter")), &mut chat.filter, "Filter rooms\u{2026}", false, true, 256);
    if resp.has_focus() || chat.probe_focus_filter {
        // `:focus`: the border darkens to #101010 and a 1 px white ring sits just outside it.
        let p = ui.painter();
        p.rect_stroke(filter, egui::CornerRadius::same(7), egui::Stroke::new(tok::BORDER_W, egui::Color32::from_rgb(16, 16, 16)), egui::StrokeKind::Inside);
        p.rect_stroke(filter.expand(1.0), egui::CornerRadius::same(8), egui::Stroke::new(1.0, egui::Color32::WHITE), egui::StrokeKind::Inside);
    }
    resp.on_hover_text("Filter rooms");
    ui.add_space(gap);
    // The list takes what the footer leaves.
    let foot_h = 6.0 + 52.0 + 10.0 + 40.0;
    let list_top = ui.cursor().top();
    let list_h = (ui.max_rect().bottom() - bottom - foot_h - gap - list_top).max(0.0);
    let list = Rect::from_min_size(pos2(side, list_top), vec2(w, list_h));
    let mut lui = ui.new_child(egui::UiBuilder::new().max_rect(list).layout(egui::Layout::top_down(egui::Align::Min)));
    lui.set_clip_rect(list);
    lui.spacing_mut().item_spacing = egui::Vec2::ZERO;
    let clock = SystemClock::new();
    let now = now_ms();
    let lock_warn = chat.crypto.lock_is_warning();
    let mut open: Option<String> = None;
    kit::pa_scroll_k(&mut lui, "pa-mx-rooms", list_h, [false, false], 0.0, false, 1.5, |ui| {
        let iw = ui.available_width();
        if !v.invites.is_empty() {
            list_label(
                ui,
                iw,
                &if v.invites.len() == 1 {
                    "Invitation".to_owned()
                } else {
                    format!("Invitations ({})", v.invites.len())
                },
                tok::HIGHLIGHT,
            );
            for r in &v.invites {
                invite_row(ui, chat, media, r, iw, g);
            }
            if !v.rooms.is_empty() {
                list_label(ui, iw, if chat.tab == Tab::People { "People" } else { "Groups" }, tok::DIM);
            }
        }
        if v.rooms.is_empty() && v.invites.is_empty() {
            let text = if chat.filter.trim().is_empty() {
                "No rooms yet.".to_owned()
            } else {
                format!("No rooms match \u{201c}{}\u{201d}.", chat.filter.trim())
            };
            notice(ui, iw, &text);
            if chat.filter.trim().is_empty() {
                let r = paint::row(ui, iw, 52.0);
                if paint::button(ui, r, "\u{271a} New chat", Tone::Primary, 20.0).clicked() {
                    chat.open_new_dm();
                }
            }
        }
        for r in &v.rooms {
            if room_row(ui, chat, media, r, iw, g, &clock, now, lock_warn).clicked() {
                open = Some(r.room_id.clone());
            }
        }
    });
    ui.allocate_rect(list, Sense::hover());
    if let Some(id) = open {
        chat.open_room(&id);
    }
    ui.add_space(gap);
    // `.mx-rooms-foot`: padding-top .3 rem, the wide primary button, then the two side by side.
    ui.add_space(6.0);
    let r = paint::row(ui, g.w, 52.0);
    let rect = Rect::from_min_size(pos2(side, r.top()), vec2(w, 52.0));
    if paint::button(ui, rect, "\u{271a} New chat", Tone::Primary, 20.0).clicked() {
        chat.open_new_dm();
    }
    ui.add_space(10.0);
    let r = paint::row(ui, g.w, 40.0);
    let half = (w - 10.0) / 2.0;
    let a = Rect::from_min_size(pos2(side, r.top()), vec2(half, 40.0));
    let b = Rect::from_min_size(pos2(side + half + 10.0, r.top()), vec2(half, 40.0));
    if paint::button(ui, a, "\u{229e} New group", Tone::Plain, 17.0).clicked() {
        chat.open_new_group();
    }
    if paint::button(ui, b, "\u{21e5} Join room", Tone::Plain, 17.0).clicked() {
        chat.open_join();
    }
}

/// `.mx-notice`: the raised line inside the list ("No rooms yet.").
fn notice(ui: &mut Ui, w: f32, text: &str) {
    let r = paint::row(ui, w, 41.0);
    paint::raised(ui, r, tok::INSET, 9);
    paint::text(ui, r.left() + 14.0, r.center().y, text, 17.0, tok::MUTED);
}

/// `.grouplbl` in the list: 14 px above, 5 px below, 3 px in.
fn list_label(ui: &mut Ui, w: f32, text: &str, color: egui::Color32) {
    ui.add_space(14.0);
    let r = paint::row(ui, w, 15.0);
    paint::group_label(ui, r.left() + 3.0, r.center().y, text, color);
    ui.add_space(5.0);
}

/// The timestamp or lock at the right of a row.
fn right_text(r: &RoomRowVm, clock: &SystemClock, now: i64) -> Option<String> {
    if r.encrypted {
        Some("\u{1f512}".into())
    } else if r.last_ts > 0 {
        Some(fmt_relative(r.last_ts as i64, now, clock))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn room_row(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    r: &RoomRowVm,
    w: f32,
    g: G,
    clock: &SystemClock,
    now: i64,
    lock_warn: bool,
) -> egui::Response {
    let here = chat.nav.room() == Some(r.room_id.as_str());
    let (py, px, rg) = row_pad(g);
    let (rect, resp) = paint::row_sense(ui, w, 2.0 * py + 46.0 + 1.0, Sense::click());
    if resp.hovered() && !here {
        paint::row_hot(ui, rect);
    }
    paint::hairline(ui, rect);
    let left = rect.left() + px;
    let mut right = rect.right() - px;
    paint::avatar(ui, media, &mut chat.out, pos2(left, rect.top() + py), paint::Av::ROW, &r.room_id, &r.name, r.avatar_mxc.as_deref());
    let cy_av = rect.top() + py + 23.0;
    if r.unread > 0
        && let Some(t) = state::badge_text(r.unread)
    {
        let bw = paint::badge(ui, right, cy_av, &t, r.highlight > 0);
        right -= bw + rg;
    }
    if let Some(t) = right_text(r, clock, now) {
        let c = if r.encrypted && lock_warn { tok::WARN } else { tok::DIM };
        let tw = paint::text_right(ui, right, cy_av, &t, 16.667, c);
        right -= tw + rg;
    }
    let x = left + 46.0 + rg;
    let maxw = (right - x).max(40.0);
    let show_prev = !g.compact && !r.preview.is_empty();
    let (ncy, pcy) = if show_prev { (rect.top() + py + 14.0, rect.top() + py + 34.0) } else { (cy_av, 0.0) };
    let name = paint::ellipsize(ui, &r.name, 20.0, maxw);
    let (ink, strong) = if here {
        (tok::HIGHLIGHT, r.unread > 0)
    } else if r.unread > 0 {
        (tok::TEXT_BRIGHT, true)
    } else {
        (paint::NAME, false)
    };
    if strong {
        paint::bold(ui, x, ncy, &name, 20.0, ink);
    } else {
        paint::text(ui, x, ncy, &name, 20.0, ink);
    }
    if show_prev {
        paint::text(ui, x, pcy, &paint::ellipsize(ui, &r.preview, 16.0, maxw), 16.0, tok::DIM);
    }
    resp
}

/// A list row's padding: vertical, horizontal and the gap between its parts (`.pa-list-row`;
/// the compact column takes .35 / .1 / .4 rem).
fn row_pad(g: G) -> (f32, f32, f32) {
    if g.compact { (7.0, 2.0, 8.0) } else { (10.0, 3.0, 11.0) }
}

fn invite_row(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, r: &RoomRowVm, w: f32, g: G) {
    let (py, px, rg) = row_pad(g);
    let rect = paint::row(ui, w, 2.0 * py + 46.0 + rg + 37.0 + 1.0);
    paint::hairline(ui, rect);
    let left = rect.left() + px;
    paint::avatar(ui, media, &mut chat.out, pos2(left, rect.top() + py), paint::Av::ROW, &r.room_id, &r.name, r.avatar_mxc.as_deref());
    let x = left + 46.0 + rg;
    let maxw = rect.right() - px - x;
    paint::bold(ui, x, rect.top() + py + 14.0, &paint::ellipsize(ui, &r.name, 20.0, maxw), 20.0, tok::TEXT_BRIGHT);
    let line = state::invite_line(r);
    paint::text(ui, x, rect.top() + py + 34.0, &paint::ellipsize(ui, &line, 16.0, maxw), 16.0, tok::MUTED);
    // The two answers, under the name (the avatar's 2.1 rem plus the row's .55 rem gap).
    let busy = chat.manage.answering.contains(&r.room_id);
    let ax = left + 53.0;
    let half = ((rect.right() - px - ax) - 10.0) / 2.0;
    let ay = rect.top() + py + 46.0 + rg;
    let acc = Rect::from_min_size(pos2(ax, ay), vec2(half, 37.0));
    let dec = Rect::from_min_size(pos2(ax + half + 10.0, ay), vec2(half, 37.0));
    ui.add_enabled_ui(!busy, |ui| {
        if paint::button(ui, acc, "Accept", Tone::Primary, 17.0).clicked() {
            chat.accept_invite(r);
        }
        if paint::button(ui, dec, "Decline", Tone::Danger, 17.0).clicked() {
            chat.decline_invite(&r.room_id);
        }
    });
    if let Some(e) = chat.manage.invite_errors.get(&r.room_id).cloned() {
        paint::text(ui, x, rect.bottom() - 6.0, &e, 14.0, tok::DANGER_TOP);
    }
}
