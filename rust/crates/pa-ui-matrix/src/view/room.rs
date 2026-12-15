//! The room view (MATRIX-46..66, 75..81): sub-head, rail, timeline, typing line, upload status and
//! composer, painted at the stylesheet's own offsets (`#pa-mx-tl`, `.mx-grp`, `.mx-composer`).

use bevy_egui::egui::{self, Align, Color32, CornerRadius, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_matrix::model::content::typing_line;
use pa_matrix::model::{EventVm, SendState};
use pa_matrix::session::CryptoState;
use pa_matrix::session::texts as st;
use pa_matrix::session::utd::UtdAction;
use pa_matrix::text::actions::message_actions_for;
use pa_matrix::text::fmt::{SystemClock, describe_file, fmt_relative, reaction_label};
use pa_matrix::text::items::{self, Item, LayoutOpts, RowBody, TopState, classify, shows_edited, top_state};
use pa_matrix::text::mentions::{self, user_id_from_permalink};
use pa_matrix::text::rich::RichText as Rich;
use pa_matrix::text::richhtml::{Block, TRUNCATED_NOTE};
use pa_matrix::text::texts as tt;
use pa_matrix::{MatrixCommand, RoomKey};

use super::paint::{self, G};
use super::widgets;
use crate::media::{self, MediaStore, PicState};
use crate::state::{self, Chat, ComposerMode, Fx, PickFor, Popover, SaveRequest, Timeline, View, now_ms};

/// Back-pagination starts when the top is this close (MATRIX-51).
const AUTO_PAGINATE_PX: f32 = 300.0;
/// "At bottom" (MATRIX-50).
const AT_BOTTOM_PX: f32 = 24.0;
/// The reply-jump flash (MATRIX-61).
const FLASH_SECS: f64 = 1.1;

/// What a row asked for, applied after the timeline is drawn.
enum Act {
    Menu(String, [f32; 2]),
    React(String, String),
    Retry(String),
    Jump(String),
    Thread(String),
    Unlock,
    User(String, [f32; 2]),
    Url(String),
    Copy(String),
    Lightbox(String, String),
    RetryPic(String),
    Save(pa_matrix::model::attach::FileContent),
}

/// A run of inline text: one style.
#[derive(Clone)]
struct Run {
    text: String,
    color: Color32,
    size: f32,
    bold: bool,
    strike: bool,
    code: bool,
    mention: bool,
    /// `font-style: italic` (a deleted message), a synthetic slant.
    italic: bool,
    link: Option<String>,
    /// Space before the run (`margin-left`).
    pad: f32,
}

impl Run {
    fn plain(text: &str, color: Color32, size: f32) -> Run {
        Run { text: text.to_owned(), color, size, bold: false, strike: false, code: false, mention: false, italic: false, link: None, pad: 0.0 }
    }
}

/// Lays `runs` out from (`x0`, `y`) in `w` px at `lh` px per line, painting as it goes; returns the
/// height and the clickable pieces. Words wrap at spaces, `\n` breaks, a code or mention chip stays
/// whole (the browser's `overflow-wrap` is not needed for what the shots hold).
fn inline(ui: &Ui, x0: f32, y: f32, w: f32, lh: f32, runs: &[Run]) -> (f32, Vec<(Rect, String)>) {
    let mut hits = Vec::new();
    let mut x = x0;
    let mut line = 0usize;
    let right = x0 + w;
    for run in runs {
        x += run.pad;
        if run.code || run.mention {
            let tw = paint::width(ui, &run.text, run.size) + if run.mention { 1.0 } else { 0.0 };
            let cw = tw + if run.code { 12.0 } else { 14.0 };
            if x + cw > right && x > x0 {
                x = x0;
                line += 1;
            }
            let cy = y + lh * line as f32 + lh / 2.0;
            if run.code {
                let r = Rect::from_center_size(pos2(x + cw / 2.0, cy), vec2(cw, 21.0));
                ui.painter().rect(r, CornerRadius::same(5), tok::DEEP_INSET, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
                ui.painter().text(pos2(x + 6.0, cy), egui::Align2::LEFT_CENTER, &run.text, egui::FontId::monospace(run.size), run.color);
            } else {
                let r = Rect::from_center_size(pos2(x + cw / 2.0, cy), vec2(cw, 24.0));
                ui.painter().rect_filled(r, CornerRadius::same(7), tok::INSET);
                ui.painter().rect_stroke(r, CornerRadius::same(7), Stroke::new(1.0, tok::LINK), StrokeKind::Inside);
                paint::bold(ui, x + 7.0, cy, &run.text, run.size, tok::TEXT);
                if let Some(l) = &run.link {
                    hits.push((r, l.clone()));
                }
            }
            x += cw;
            continue;
        }
        let segs: Vec<&str> = run.text.split('\n').collect();
        for (si, seg) in segs.iter().enumerate() {
            if si > 0 {
                x = x0;
                line += 1;
            }
            for tok_s in seg.split_inclusive(' ') {
                let vis = tok_s.trim_end_matches(' ');
                if vis.is_empty() {
                    x += paint::width(ui, tok_s, run.size);
                    continue;
                }
                let vw = paint::width(ui, vis, run.size) + if run.bold { 1.0 } else { 0.0 };
                if x + vw > right && x > x0 {
                    x = x0;
                    line += 1;
                }
                let cy = y + lh * line as f32 + lh / 2.0 - 1.0;
                let drawn = if run.bold {
                    paint::bold(ui, x, cy, vis, run.size, run.color)
                } else if run.italic {
                    paint::text_italic(ui, x, cy, vis, run.size, run.color)
                } else {
                    paint::text(ui, x, cy, vis, run.size, run.color)
                };
                if run.link.is_some() {
                    paint::rule_h(ui, x, x + drawn, cy + run.size * 0.55, 1.0, run.color);
                }
                if run.strike {
                    paint::rule_h(ui, x, x + drawn, cy, 1.0, run.color);
                }
                if let Some(l) = &run.link {
                    hits.push((Rect::from_min_size(pos2(x, cy - lh / 2.0), vec2(drawn, lh)), l.clone()));
                }
                x += paint::width(ui, tok_s, run.size) + if run.bold { 1.0 } else { 0.0 };
            }
        }
    }
    ((line + 1) as f32 * lh, hits)
}

/// [`inline`] for formatted bodies: a line that starts with a list marker (`• ` or `1. `) is an
/// `<li>` (26 px in, the marker drawn as a disc or a number in the gutter, 2 px between items),
/// and the paragraph around a list sits 8 px from it, as the stylesheet's margins make it.
fn inline_lists(ui: &Ui, x0: f32, y: f32, w: f32, lh: f32, runs: &[Run]) -> (f32, Vec<(Rect, String)>) {
    // Split into logical lines (a `\n` inside a run ends one).
    let mut lines: Vec<Vec<Run>> = vec![Vec::new()];
    for run in runs {
        let mut first = true;
        for seg in run.text.split('\n') {
            if !first {
                lines.push(Vec::new());
            }
            first = false;
            if !seg.is_empty() || run.code {
                let mut r = run.clone();
                r.text = seg.to_owned();
                lines.last_mut().unwrap().push(r);
            }
        }
    }
    let marker_of = |l: &[Run]| -> Option<String> {
        let t = &l.first()?.text;
        let t = t.trim_start_matches(' ');
        if let Some(rest) = t.strip_prefix('\u{2022}') {
            return rest.starts_with(' ').then(|| "\u{2022}".to_owned());
        }
        let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
        (!digits.is_empty() && t[digits.len()..].starts_with(". ")).then(|| format!("{digits}."))
    };
    let mut hits = Vec::new();
    let mut cy = y;
    let mut prev_li: Option<bool> = None;
    for mut l in lines {
        let m = marker_of(&l);
        let is_li = m.is_some();
        if let Some(p) = prev_li {
            cy += match (p, is_li) {
                (true, true) => 2.0,
                (false, false) => 0.0,
                _ => 8.0,
            };
        }
        prev_li = Some(is_li);
        let mut x = x0;
        if let Some(m) = &m {
            // Drop the marker (and the indent the model put before it) from the first run.
            let r0 = &mut l[0];
            let t = r0.text.trim_start_matches(' ');
            let skip = if m == "\u{2022}" { "\u{2022} ".len() } else { m.len() + 1 };
            r0.text = t[skip..].to_owned();
            x = x0 + 26.0;
            let by = cy + lh / 2.0 - 1.0;
            if m == "\u{2022}" {
                // `list-style: disc` as the browser rasterises a small one: 5 x 5 px with the four
                // corner pixels left out (measured on the original: ink x 85-89, y 622-626).
                let (l, t) = ((x0 + 8.5).round(), (by - 2.5).round());
                let p = ui.painter();
                let edge = tok::TEXT.gamma_multiply(0.8);
                p.rect_filled(Rect::from_min_size(pos2(l + 1.0, t), vec2(3.0, 5.0)), 0, edge);
                p.rect_filled(Rect::from_min_size(pos2(l, t + 1.0), vec2(5.0, 3.0)), 0, edge);
                p.rect_filled(Rect::from_min_size(pos2(l + 1.0, t + 1.0), vec2(3.0, 3.0)), 0, tok::TEXT);
            } else {
                paint::text(ui, x - 8.0 - paint::width(ui, m, 19.0), by, m, 19.0, tok::TEXT);
            }
        }
        let (h, hs) = inline(ui, x, cy, w - (x - x0), lh, &l);
        hits.extend(hs);
        cy += h;
    }
    (cy - y, hits)
}

/// The runs of a [`Rich`] text.
fn runs_of(t: &Rich, base: Color32, size: f32) -> Vec<Run> {
    t.spans
        .iter()
        .map(|s| {
            let href = s.style.mention.as_ref().map(|u| mentions::mention_href(u)).or_else(|| s.style.link.clone());
            let color = match (s.style.color, &href) {
                (_, Some(_)) => tok::LINK,
                (Some([r, g, b, _]), _) => Color32::from_rgb(r, g, b),
                _ => base,
            };
            Run {
                text: s.text.clone(),
                color,
                size: if s.style.code { size * 0.88 } else { size },
                bold: s.style.bold,
                strike: s.style.strike,
                code: s.style.code,
                mention: s.style.mention.is_some(),
                italic: s.style.italic,
                link: href,
                pad: 0.0,
            }
        })
        .collect()
}

/// The rail's width (the squares, their padding and the 2 px rule).
fn rail_w(g: G) -> f32 {
    if g.compact { 60.0 } else { 64.0 }
}

/// Draws the room view for the open timeline.
pub fn room(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, g: G, app_visible: bool) {
    let Some(key) = chat.open_key.clone() else { return };
    let top = ui.cursor().top();
    let area = Rect::from_min_max(pos2(0.0, top), pos2(g.w, ui.max_rect().bottom()));
    ui.allocate_rect(area, Sense::hover());
    let row = chat.row(&key.room_id).cloned();
    let rail = key.thread.is_none() && {
        let squares = state::rail_rooms(&chat.rooms, Some(&key.room_id)).len();
        let invites = chat.rooms.iter().filter(|r| r.is_invite).count();
        squares >= 2 || invites > 0
    };
    let rw = if rail { rail_w(g) } else { 0.0 };
    if rail {
        let r = Rect::from_min_max(area.min, pos2(rw, area.bottom()));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(Align::Min)));
        c.set_clip_rect(r);
        draw_rail(&mut c, chat, media, g, r, &key.room_id);
    }
    let col = Rect::from_min_max(pos2(area.left() + rw, area.top()), area.max);
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(col).layout(egui::Layout::top_down(Align::Min)));
    c.set_clip_rect(col);
    c.spacing_mut().item_spacing = Vec2::ZERO;
    column(&mut c, chat, media, g, &key, row.as_ref(), col, app_visible);
}

/// The right-hand column: sub-head, timeline, typing line, composer.
#[allow(clippy::too_many_arguments)]
fn column(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    g: G,
    key: &RoomKey,
    row: Option<&pa_matrix::model::RoomRowVm>,
    col: Rect,
    app_visible: bool,
) {
    let (padx, pady, gap) = if g.compact { (9.0, 8.0, 7.0) } else { (12.0, 10.0, 10.0) };
    let head = Rect::from_min_size(col.min, vec2(col.width(), pady * 2.0 + 40.0 + 2.0));
    subhead(ui, chat, media, key, row, head, padx, pady, gap);
    // The notices (MATRIX-34) sit between the sub-head and the timeline.
    let mut y = head.bottom();
    if let Some(row) = row.filter(|r| r.encrypted) {
        let (text, warn, click) = if chat.newly_encrypted.contains(&row.room_id) {
            (st::ROOM_NOW_ENCRYPTED.to_owned(), false, false)
        } else if chat.crypto == CryptoState::Locked {
            (format!("{} Unlock", st::UNLOCK_TO_READ_OLDER), true, true)
        } else if chat.crypto == CryptoState::Unavailable {
            (st::ENCRYPTION_UNAVAILABLE_NOTICE.to_owned(), true, false)
        } else {
            (String::new(), false, false)
        };
        if !text.is_empty() {
            let lines = kit::wrap_words(ui.painter(), &text, &paint::font(17.0), col.width() - 2.0 * padx - 24.0);
            let h = 12.0 + 4.0 + lines.len() as f32 * 20.0;
            let r = Rect::from_min_size(pos2(col.left() + padx, y + 8.0), vec2(col.width() - 2.0 * padx, h));
            paint::raised(ui, r, tok::INSET, 9);
            for (i, l) in lines.iter().enumerate() {
                paint::text(ui, r.left() + 14.0, r.top() + 8.0 + 10.0 + 20.0 * i as f32, l, 17.0, if warn { tok::WARN } else { tok::MUTED });
            }
            if click && ui.interact(r, ui.id().with("mx-unlock"), Sense::click()).clicked() {
                chat.enc.focus_unlock = true;
                chat.nav.show_root_view(View::Encryption);
            }
            y = r.bottom() + 8.0;
        }
    }
    let bh = bottom_height(chat, key);
    let bottom_r = Rect::from_min_max(pos2(col.left(), (col.bottom() - bh).max(y)), col.max);
    let tl_r = Rect::from_min_max(pos2(col.left(), y), pos2(col.right(), bottom_r.top()));
    {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(tl_r).layout(egui::Layout::top_down(Align::Min)));
        c.set_clip_rect(tl_r);
        c.spacing_mut().item_spacing = Vec2::ZERO;
        if let Some(mut tl) = chat.timelines.remove(key) {
            let acts = timeline(&mut c, chat, media, key, &mut tl, g, app_visible);
            chat.timelines.insert(key.clone(), tl);
            apply_acts(ui, chat, media, key, acts);
        }
    }
    bottom(ui, chat, media, key, bottom_r, padx);
}

/// `.mx-subhead`: `◀`, the chat's picture and name, then 🧵 🖼 👥 ℹ️.
#[allow(clippy::too_many_arguments)]
fn subhead(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    key: &RoomKey,
    row: Option<&pa_matrix::model::RoomRowVm>,
    head: Rect,
    padx: f32,
    pady: f32,
    gap: f32,
) {
    let in_thread = key.thread.is_some();
    let cy = head.top() + pady + 20.0;
    let btn_w = |ui: &Ui, s: &str| paint::width(ui, s, 17.0) + 26.0;
    let at = |x: f32, w: f32| Rect::from_min_size(pos2(x, head.top() + pady), vec2(w, 40.0));
    let mut x = head.left() + padx;
    let back_w = btn_w(ui, "\u{25c0}");
    if paint::button(ui, at(x, back_w), "\u{25c0}", Tone::Plain, 17.0).on_hover_text("Back").clicked() {
        chat.nav.back();
    }
    x += back_w + gap;
    let name = row.map(|r| r.name.clone()).unwrap_or_else(|| key.room_id.clone());
    if let (Some(row), false) = (row, in_thread) {
        let r = Rect::from_min_size(pos2(x, head.top() + pady + 1.0), Vec2::splat(38.0));
        paint::avatar(ui, media, &mut chat.out, r.min, paint::Av::HEAD, &row.room_id, &row.name, row.avatar_mxc.as_deref());
        if let Some(mxc) = &row.avatar_mxc {
            let hit = ui.interact(r, ui.id().with("mx-head-av"), Sense::click());
            if hit.hovered() {
                paint::hot(ui, r, paint::Av::HEAD.radius);
            }
            if hit.on_hover_text("View this chat\u{2019}s picture").clicked() {
                let k = media.want_full(mxc, &mut chat.out);
                chat.lightbox = Some((k, format!("{}.png", row.name)));
            }
        }
        x += 38.0 + gap;
    } else if in_thread {
        let w = paint::text(ui, x, cy, "\u{1f9f5}", 19.0, tok::TEXT);
        x += w + gap;
    }
    // The right-hand buttons, from the right edge inwards.
    let mut right = head.right() - padx;
    let mut lock_w = 0.0;
    if !in_thread && let Some(row) = row {
        let unread: u32 = chat.threads.get(&row.room_id).map(|t| t.0.iter().filter(|x| x.unread > 0).count() as u32).unwrap_or(0);
        let unread_hl = chat.threads.get(&row.room_id).is_some_and(|t| t.0.iter().any(|x| x.highlight > 0));
        let members_label = format!("\u{1f465} {}", row.joined_count);
        let mut place = |ui: &mut Ui, label: &str, tip: &str, dot: Option<Color32>, on: bool| -> bool {
            let w = btn_w(ui, label);
            right -= w;
            let r = at(right, w);
            let tone = if on { Tone::Primary } else { Tone::Plain };
            let clicked = paint::button(ui, r, label, tone, 17.0).on_hover_text(tip).clicked();
            if let Some(c) = dot {
                paint::dot(ui, pos2(r.right() - 2.0 - 4.5, r.top() + 2.0 + 4.5), 9.0, c);
            }
            right -= gap;
            clicked
        };
        if place(ui, "\u{2139}\u{fe0f}", "About this chat", None, false) {
            chat.open_info(&row.room_id);
        }
        if place(ui, &members_label, &format!("Members \u{2014} {}", state::member_line(row)), None, false) {
            chat.open_members(&row.room_id);
        }
        if place(ui, "\u{1f5bc}", "Pictures & files shared in this chat", None, false) {
            chat.nav.push_room_view(View::Media, &row.room_id);
        }
        let tip = if unread > 0 { format!("Threads in this chat \u{2014} {unread} unread") } else { "Threads in this chat".to_owned() };
        let dot = (unread > 0).then_some(if unread_hl { tok::PRIMARY } else { tok::LINK });
        if place(ui, "\u{1f9f5}", &tip, dot, false) {
            chat.nav.push_room_view(View::Threads, &row.room_id);
            chat.load_threads(&row.room_id);
        }
    }
    if let Some(row) = row.filter(|r| r.encrypted) {
        let c = if chat.crypto.lock_is_warning() { tok::WARN } else { tok::DIM };
        lock_w = paint::width(ui, "\u{1f512}", 16.0) + 8.0;
        paint::text(ui, right - lock_w + 8.0 - paint::width(ui, "\u{1f512}", 16.0), cy, "\u{1f512}", 16.0, c);
        let _ = row;
    }
    let max = (right - lock_w - x).max(20.0);
    let shown = paint::ellipsize(ui, &name, 20.0, max);
    paint::text(ui, x, cy, &shown, 20.0, tok::TEXT);
    // The rule: the 2 px border with the 1 px lighter line inside it.
    paint::rule_h(ui, head.left(), head.right(), head.bottom() - 3.0, 1.0, paint::HAIR);
    paint::rule_h(ui, head.left(), head.right(), head.bottom() - 2.0, 2.0, tok::BORDER);
}

/// The fast-switch rail: `.mx-rail` and its squares.
fn draw_rail(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, g: G, r: Rect, open: &str) {
    let rows = chat.rooms.clone();
    let invites = rows.iter().filter(|r| r.is_invite).count();
    let (pad_l, gap) = if g.compact { (8.0, 6.0) } else { (10.0, 7.0) };
    ui.painter().rect_filled(r, 0, tok::DEEP_INSET);
    ui.painter().rect_filled(Rect::from_min_max(pos2(r.right() - 2.0, r.top()), r.max), 0, tok::BORDER);
    let inner = Rect::from_min_max(r.min, pos2(r.right() - 2.0, r.bottom()));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(Align::Min)));
    c.set_clip_rect(inner);
    c.spacing_mut().item_spacing = Vec2::ZERO;
    egui::ScrollArea::vertical()
        .id_salt("pa-mx-rail-scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut c, |ui| {
            ui.add_space(if g.compact { 7.0 } else { 9.0 });
            let w = inner.width();
            if invites > 0 {
                let rr = paint::row(ui, w, 46.0 + gap);
                let sq = Rect::from_min_size(pos2(rr.left() + pad_l, rr.top()), Vec2::splat(46.0));
                let hit = ui.interact(sq, ui.id().with("mx-rail-inv"), Sense::click());
                ui.painter().rect_filled(sq, CornerRadius::same(7), tok::BORDER);
                let inner = sq.shrink(2.0);
                ui.painter().rect_filled(inner, CornerRadius::same(5), pa_client_core::kit::fill_for(&hit, tok::PRIMARY));
                pa_client_core::kit::paint_bevel(ui, inner, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, 5);
                paint::text(ui, sq.center().x - paint::width(ui, "\u{f2709}", 20.0) / 2.0, sq.center().y, "\u{f2709}", 20.0, Color32::WHITE);
                let n = if invites > 9 { "9+".to_owned() } else { invites.to_string() };
                let sans = egui::FontId::new(12.0, egui::FontFamily::Name("sans".into()));
                let tw = pa_client_core::emoji::text_width(ui.painter(), &n, &sans, tok::BORDER) + 1.0;
                let bw = (tw + 6.0).max(19.0);
                let badge = Rect::from_min_size(pos2(sq.right() + 4.0 - bw, sq.top() - 4.0), vec2(bw, 19.0));
                ui.painter().rect_filled(badge.expand(2.0), CornerRadius::same(12), tok::DEEP_INSET);
                ui.painter().rect_filled(badge, CornerRadius::same(10), tok::TEXT);
                pa_client_core::kit::paint_bold(ui.painter(), badge.center().x - tw / 2.0, badge.center().y - 0.5, &n, &sans, tok::BORDER);
                let tip = if invites == 1 { "1 invitation \u{2014} show".to_owned() } else { format!("{invites} invitations \u{2014} show") };
                if hit.on_hover_text(tip).clicked() {
                    chat.nav.go_root();
                }
            }
            for rm in state::rail_rooms(&rows, Some(open)) {
                let here = rm.room_id == open;
                let rr = paint::row(ui, w, 46.0 + gap);
                let sq = Rect::from_min_size(pos2(rr.left() + pad_l, rr.top()), Vec2::splat(46.0));
                let lit = here || rm.unread > 0;
                let hit = ui.interact(sq, ui.id().with(("mx-rail", &rm.room_id)), Sense::click());
                // `.mx-rail-b:hover{opacity:1}`: a room that is neither open nor unread is faded
                // until the pointer is on it.
                let fade = (!lit && !hit.hovered()).then_some((tok::DEEP_INSET, 0.72));
                paint::avatar_faded(ui, media, &mut chat.out, sq.min, paint::Av::RAIL, &rm.room_id, &rm.name, rm.avatar_mxc.as_deref(), fade);
                if here && chat.pin_bottom {
                    ui.scroll_to_rect(sq, None);
                }
                // The marker in the gutter.
                if lit {
                    let h = if here { 28.0 } else { 10.0 };
                    let col = if here { Color32::from_rgb(0xe7, 0xda, 0x00) } else { tok::TEXT };
                    let bx = sq.left() - if g.compact { 5.6 } else { 7.0 };
                    ui.painter().rect_filled(Rect::from_center_size(pos2(bx + 2.0, sq.center().y), vec2(4.0, h)), CornerRadius::same(2), col);
                }
                if rm.unread > 0 {
                    let c = if rm.highlight > 0 { tok::PRIMARY } else { tok::MUTED };
                    let at = pos2(sq.right() + 3.0 - 6.0, sq.top() - 3.0 + 6.0);
                    paint::dot(ui, at, 16.0, tok::DEEP_INSET);
                    paint::dot(ui, at, 12.0, c);
                }
                let tip = if rm.unread > 0 { format!("{} \u{2014} {} unread", rm.name, rm.unread) } else { rm.name.clone() };
                if hit.hovered() && !here {
                    paint::hot(ui, sq, paint::Av::RAIL.radius);
                }
                if hit.on_hover_text(tip).clicked() && !here {
                    chat.open_room(&rm.room_id);
                }
            }
        });
}

fn apply_acts(ui: &Ui, chat: &mut Chat, media: &mut MediaStore, key: &RoomKey, acts: Vec<Act>) {
    for a in acts {
        match a {
            Act::Menu(row, at) => {
                chat.popover = match &chat.popover {
                    Some(Popover::Menu { row: r, .. }) if *r == row => None,
                    _ => Some(Popover::Menu { row, at }),
                };
            }
            Act::React(row_key, reaction) => {
                if let Some(r) = chat
                    .timelines
                    .get(key)
                    .and_then(|t| t.rows.iter().find(|r| r.key() == row_key))
                    .cloned()
                {
                    chat.toggle_reaction(&r, &reaction);
                }
            }
            Act::Retry(txn) => chat.send(MatrixCommand::Retry {
                key: key.clone(),
                txn_id: txn,
            }),
            Act::Jump(event_id) => {
                let found = chat.timelines.get(key).and_then(|t| t.find(&event_id)).map(|r| r.key());
                match found {
                    Some(k) => chat.jump = Some((k, chat.now)),
                    None => chat.toast(tt::REPLY_NOT_LOADED_TOAST),
                }
            }
            Act::Thread(root) => chat.open_thread(&key.room_id, &root),
            Act::Unlock => {
                chat.enc.focus_unlock = true;
                chat.nav.show_root_view(View::Encryption);
            }
            Act::User(user_id, at) => {
                chat.popover = match &chat.popover {
                    Some(Popover::User { user_id: u, .. }) if *u == user_id => None,
                    _ => Some(Popover::User { user_id, at }),
                };
            }
            Act::Url(u) => chat.fx.push(Fx::OpenUrl(u)),
            Act::Copy(t) => chat.fx.push(Fx::CopyText(t)),
            Act::Lightbox(k, name) => chat.lightbox = Some((k, name)),
            Act::RetryPic(k) => media.retry(&k),
            Act::Save(f) => {
                let k = media::file_key(&f);
                if !media.downloading.contains(&k) {
                    let video = pa_matrix::model::attach::is_playable_video(&f);
                    media.file_errors.remove(&k);
                    media.downloading.insert(k.clone());
                    chat.saves.push(SaveRequest {
                        key: format!("save:{k}"),
                        name: pa_matrix::model::attach::sanitize_filename(&f.body, "file"),
                    });
                    chat.send(MatrixCommand::FetchFile {
                        key: format!("save:{k}"),
                        content: f,
                    });
                    if video {
                        chat.toast(state::VIDEO_SAVE_HINT);
                    }
                }
            }
        }
    }
    let _ = ui;
}


/// `.mx-day`: the day's name between two hairlines, 14.4 px upper case.
fn day_rule(ui: &Ui, x: f32, w: f32, y: f32, label: &str) {
    let up = label.to_uppercase();
    let cy = y + 7.5;
    let tw: f32 = up.chars().map(|c| paint::width(ui, &c.to_string(), 14.4) + 0.576).sum();
    let tx = x + (w - tw) / 2.0;
    kit::paint_spaced(ui.painter(), tx, cy, &up, &paint::font(14.4), tok::DIM, 0.576);
    paint::rule_h(ui, x, tx - 10.0, cy - 0.5, 1.0, paint::HAIR);
    paint::rule_h(ui, tx + tw + 10.0, x + w, cy - 0.5, 1.0, paint::HAIR);
}

#[allow(clippy::too_many_arguments)]
fn timeline(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    key: &RoomKey,
    tl: &mut Timeline,
    g: G,
    app_visible: bool,
) -> Vec<Act> {
    let mut acts = Vec::new();
    let in_thread = key.thread.is_some();
    let own = chat.own_user().to_owned();
    let clock = SystemClock::new();
    let now = now_ms();
    let scroll_id = egui::Id::new(("pa-mx-tl", &key.room_id, &key.thread));
    let prev: Option<(f32, f32)> = ui.ctx().data(|d| d.get_temp(scroll_id.with("prev")));
    let top = top_state(tl.loading, tl.hit_start, &tl.error, in_thread);
    let layout = items::layout(
        &tl.rows,
        &LayoutOpts {
            own_user: &own,
            now_ms: now,
            clock: &clock,
            keep_bottom: true,
            anchor_key: None,
            notice: false,
            loading_or_error: !tl.ready || matches!(top, TopState::Loading | TopState::Error(_)),
        },
    );
    let pin = std::mem::take(&mut chat.pin_bottom);
    let probe_offset = chat.probe_offset.take();
    let menu_row = match &chat.popover {
        Some(Popover::Menu { row, .. }) => Some(row.clone()),
        _ => None,
    };
    let jump = chat.jump.clone();
    let composer_usable = chat.composer_usable();
    let (pad_x, pad_top) = if g.compact { (9.0, 8.0) } else { (12.0, 10.0) };
    let item_gap = if g.compact { 9.0 } else { 11.0 };
    let rect = ui.max_rect();
    let (out, _) = kit::pa_scroll_k_with(
        ui,
        scroll_id,
        rect.height(),
        [false, false],
        0.0,
        false,
        1.5,
        |a| {
            match (probe_offset, pin) {
                (Some(o), _) => a.stick_to_bottom(false).vertical_scroll_offset(o),
                (None, true) => a.stick_to_bottom(true).vertical_scroll_offset(1.0e6),
                _ => a.stick_to_bottom(true),
            }
        },
        |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let full_w = ui.available_width();
            let x = ui.max_rect().left() + pad_x;
            let cw = full_w - 2.0 * pad_x;
            let max_pic_w = if g.compact { cw } else { 18.0 * tok::REM };
            let rows = &tl.rows[layout.first_row..layout.first_row + layout.rows];
            ui.add_space(pad_top);
            let mut prev_kind = 'n';
            for item in &layout.items {
                let (kind, gap) = match item {
                    Item::Row(_) => ('r', match prev_kind {
                        'r' => 0.0,
                        'h' => 6.0,
                        _ => item_gap,
                    }),
                    Item::Header(_) => ('h', if prev_kind == 'n' { 0.0 } else { item_gap }),
                    Item::Notice => continue,
                    _ => ('o', if prev_kind == 'n' { 0.0 } else { item_gap }),
                };
                ui.add_space(gap);
                prev_kind = kind;
                let y = ui.cursor().top();
                match item {
                    Item::Top => {
                        let h = 28.0;
                        let r = paint::row(ui, full_w, h);
                        let cy = r.center().y;
                        let mid = x + cw / 2.0;
                        match &top {
                            TopState::More => {
                                let w = paint::width(ui, tt::LOAD_EARLIER, 16.0);
                                let hit = ui.interact(Rect::from_center_size(pos2(mid, cy), vec2(cw, h)), ui.id().with("mx-more"), Sense::click());
                                paint::text(ui, mid - w / 2.0, cy, tt::LOAD_EARLIER, 16.0, if hit.hovered() { tok::MUTED } else { tok::DIM });
                                if hit.clicked() {
                                    tl.loading = true;
                                    chat.out.push(MatrixCommand::Paginate(key.clone()));
                                }
                            }
                            TopState::Loading => {
                                let w = paint::width(ui, "Loading\u{2026}", 16.0);
                                paint::text(ui, mid - w / 2.0, cy, "Loading\u{2026}", 16.0, tok::DIM);
                            }
                            TopState::Start(t) => {
                                let w = paint::width(ui, t, 16.0);
                                paint::text(ui, mid - w / 2.0, cy, t, 16.0, tok::DIM);
                            }
                            TopState::Error(e) => {
                                let s = format!("Could not load messages. {e}");
                                paint::text(ui, x, cy, &paint::ellipsize(ui, &s, 16.0, cw - 60.0), 16.0, Color32::from_rgb(0xf6, 0xcd, 0xd4));
                                let rw = paint::width(ui, "Retry", 16.0);
                                let hit = ui.interact(Rect::from_min_size(pos2(x + cw - rw, r.top()), vec2(rw, h)), ui.id().with("mx-retry"), Sense::click());
                                paint::text(ui, x + cw - rw, cy, "Retry", 16.0, if hit.hovered() { tok::TEXT } else { tok::LINK });
                                if hit.clicked() {
                                    tl.error.clear();
                                    tl.loading = true;
                                    chat.out.push(MatrixCommand::Paginate(key.clone()));
                                }
                            }
                        }
                    }
                    Item::Notice => {}
                    Item::Day(d) => {
                        paint::row(ui, full_w, 15.0);
                        day_rule(ui, x, cw, y, d);
                    }
                    Item::Header(i) => {
                        let r = &rows[*i];
                        paint::row(ui, full_w, 46.0);
                        let mxc = tl.avatars.get(&r.sender).cloned();
                        paint::avatar(ui, media, &mut chat.out, pos2(x, y), paint::Av::ROW, &r.sender, &r.sender_name, mxc.as_deref());
                        let av = Rect::from_min_size(pos2(x, y), Vec2::splat(46.0));
                        let nm = paint::ellipsize(ui, &r.sender_name, 20.0, cw - 56.0 - 80.0);
                        let nw = paint::bold(ui, x + 56.0, y + 22.0, &nm, 20.0, paint::NAME);
                        let name_r = Rect::from_min_size(pos2(x + 56.0, y + 12.0), vec2(nw, 20.0));
                        let rel = fmt_relative(r.ts as i64, now, &clock);
                        paint::text(ui, x + 56.0 + nw + 10.0, y + 23.0, &rel, 15.6, tok::DIM);
                        let time_r = Rect::from_min_size(pos2(x + 56.0 + nw + 10.0, y + 15.0), vec2(paint::width(ui, &rel, 15.6), 16.0));
                        let who = ui.interact(av.union(name_r), ui.id().with(("mx-who", i)), Sense::click());
                        if who.hovered() {
                            paint::hot(ui, av, paint::Av::ROW.radius);
                        }
                        if who.clicked() {
                            acts.push(Act::User(r.sender.clone(), [name_r.left(), name_r.bottom()]));
                        }
                        who.on_hover_text(&r.sender);
                        ui.interact(time_r, ui.id().with(("mx-time", i)), Sense::hover()).on_hover_text(full_time(r.ts as i64, &clock));
                    }
                    Item::Row(i) => {
                        let r = &rows[*i];
                        let flash = jump.as_ref().filter(|(k, _)| *k == r.key()).map(|(_, t)| *t);
                        let menu_open = menu_row.as_deref() == Some(r.key().as_str());
                        let sent_check = layout.sent_check.as_deref() == r.event_id.as_deref() && r.event_id.is_some();
                        let h = draw_row(
                            ui,
                            chat,
                            media,
                            tl,
                            r,
                            RowOpts { sent_check, menu_open, flash, composer_usable, max_pic_w, in_thread },
                            (x, y, cw, full_w),
                            &mut acts,
                        );
                        paint::row(ui, full_w, h);
                    }
                    Item::Empty => {
                        let s = if in_thread { items::EMPTY_THREAD } else { items::EMPTY_ROOM };
                        let h = 24.0;
                        paint::row(ui, full_w, h);
                        let w = paint::width(ui, s, 16.0);
                        paint::text(ui, x + (cw - w) / 2.0, y + h / 2.0, s, 16.0, tok::DIM);
                    }
                }
            }
            ui.add_space(pad_top + 1.0);
        },
    );
    // Keep the reader's place when rows were prepended above (MATRIX-50).
    let content_h = out.content_size.y;
    let view_h = out.inner_rect.height();
    let offset = out.state.offset.y;
    if tl.prepended {
        tl.prepended = false;
        if let Some((old_offset, old_h)) = prev {
            let at_bottom = old_offset + view_h >= old_h - AT_BOTTOM_PX;
            if !at_bottom && content_h > old_h {
                let mut s = out.state;
                s.offset.y = old_offset + (content_h - old_h);
                s.store(ui.ctx(), out.id);
                ui.ctx().request_repaint();
            }
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(scroll_id.with("prev"), (offset, content_h)));
    // Automatic back-pagination (never after an error).
    if offset < AUTO_PAGINATE_PX && top == TopState::More && tl.ready && !tl.loading {
        tl.loading = true;
        chat.out.push(MatrixCommand::Paginate(key.clone()));
    }
    // Read receipts while at the bottom and visible (MATRIX-53); the service debounces.
    let at_bottom = offset + view_h >= content_h - AT_BOTTOM_PX;
    if at_bottom && app_visible && tl.ready {
        let newest = tl.rows.last().map(|r| r.key()).unwrap_or_default();
        let memo = scroll_id.with("read");
        let last: Option<(String, f64)> = ui.ctx().data(|d| d.get_temp(memo));
        if last.as_ref().is_none_or(|(k, t)| *k != newest || chat.now - t > 5.0) {
            ui.ctx().data_mut(|d| d.insert_temp(memo, (newest, chat.now)));
            chat.out.push(MatrixCommand::MarkRead(key.clone()));
        }
    }
    if let Some((_, t)) = &chat.jump {
        if chat.now - t > FLASH_SECS {
            chat.jump = None;
        } else {
            ui.ctx().request_repaint();
        }
    }
    acts
}

/// The faded red of a failed row's text.
const FAILED: Color32 = Color32::from_rgb(0xf6, 0xcd, 0xd4);

/// One message row, painted at (`x`, `y`) over `w` px (`.mx-msg`); returns its height.
#[allow(clippy::too_many_arguments)]
fn draw_row(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    tl: &Timeline,
    r: &EventVm,
    o: RowOpts,
    (x, y, w, full_w): (f32, f32, f32, f32),
    acts: &mut Vec<Act>,
) -> f32 {
    let view = classify(r);
    let actions = message_actions_for(r, o.composer_usable);
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x - 12.0, y), vec2(full_w, 4000.0))));
    if r.echo == SendState::Sending {
        c.multiply_opacity(0.55);
    }
    let ui = &mut c;
    let failed = matches!(r.echo, SendState::Failed(_));
    let tx = if failed { x + 10.0 } else { x };
    let tw = if failed { w - 10.0 } else { w };
    let mut cy = y;
    // The quote (MATRIX-61); a deleted row draws none.
    if let Some(q) = r.reply.as_ref().filter(|_| !r.redacted) {
        let (who, what, tip) = if q.missing {
            (tt::QUOTE_MISSING_WHO.to_owned(), tt::QUOTE_MISSING_WHAT.to_owned(), tt::QUOTE_MISSING_TIP.to_owned())
        } else {
            let tip = if q.text.is_empty() { format!("In reply to {}", q.sender_name) } else { format!("In reply to {}: {}", q.sender_name, q.text) };
            (q.sender_name.clone(), q.text.replace('\n', " "), tip)
        };
        let qr = Rect::from_min_size(pos2(tx, cy), vec2(tw, 39.0));
        let resp = ui.interact(qr, ui.id().with(("mx-quote", r.key())), Sense::click()).on_hover_text(tip);
        let bar = if resp.hovered() && !q.missing { tok::LINK } else { Color32::from_rgb(0x4a, 0x47, 0x44) };
        ui.painter().rect_filled(Rect::from_min_size(qr.min, vec2(3.0, 39.0)), 0, bar);
        let inner = tw - 12.0;
        paint::bold(ui, tx + 12.0, cy + 3.0 + 8.0, &paint::ellipsize(ui, &who, 15.6, inner), 15.6, tok::MUTED);
        let wc = if resp.hovered() && !q.missing { tok::MUTED } else { tok::DIM };
        let what = paint::ellipsize(ui, &what, 16.0, inner);
        if q.missing {
            paint::text_italic(ui, tx + 12.0, cy + 3.0 + 16.0 + 1.0 + 8.0, &what, 16.0, wc);
        } else {
            paint::text(ui, tx + 12.0, cy + 3.0 + 16.0 + 1.0 + 8.0, &what, 16.0, wc);
        }
        if resp.clicked() && !q.missing {
            acts.push(Act::Jump(q.event_id.clone()));
        }
        cy += 39.0 + 4.0;
    }
    let base = if view.notice || view.emote { tok::MUTED } else { tok::TEXT };
    let mut extra: Vec<Run> = Vec::new();
    if shows_edited(r, &view) {
        let mut e = Run::plain("(edited)", tok::DIM, 14.4);
        e.pad = 7.0;
        extra.push(e);
    }
    if let SendState::Failed(why) = &r.echo {
        let mut f = Run::plain("Failed \u{2014}", FAILED, 16.0);
        f.pad = 8.0;
        extra.push(f);
        let mut l = Run::plain(" Retry", tok::LINK, 16.0);
        l.link = Some(format!("retry:{why}"));
        extra.push(l);
    }
    let mut hits: Vec<(Rect, String)> = Vec::new();
    let lists = matches!(view.body, RowBody::Rich(_));
    let mut text_runs = |ui: &Ui, cy: &mut f32, runs: Vec<Run>, size_h: f32| {
        let mut all = runs;
        all.extend(extra.iter().cloned());
        let (h, hs) = if lists { inline_lists(ui, tx, *cy, tw, size_h, &all) } else { inline(ui, tx, *cy, tw, size_h, &all) };
        hits.extend(hs);
        *cy += h;
    };
    match &view.body {
        RowBody::Deleted => {
            let mut d = Run::plain(items::DELETED_TEXT, tok::DIM, 19.0);
            d.italic = true;
            text_runs(ui, &mut cy, vec![d], 28.5)
        }
        RowBody::Decrypting => text_runs(ui, &mut cy, vec![Run::plain(items::DECRYPTING_TEXT, tok::DIM, 19.0)], 28.5),
        RowBody::Failure { text, action, .. } => {
            let mut runs = vec![Run::plain(text, tok::DIM, 19.0)];
            if let Some(a) = action {
                let label = match a {
                    UtdAction::Unlock => "Unlock",
                    UtdAction::Verify => "Verify",
                };
                let mut l = Run::plain(label, tok::LINK, 16.0);
                l.pad = 8.0;
                l.link = Some("unlock:".into());
                runs.push(l);
            }
            text_runs(ui, &mut cy, runs, 28.5);
        }
        RowBody::Picture(c) => {
            let cap = format!("\u{1f4ce} {}", c.body);
            paint::text(ui, tx, cy + 12.0, &paint::ellipsize(ui, &cap, 16.0, tw), 16.0, tok::DIM);
            cy += 24.0 + 6.0;
            cy += picture(ui, chat, media, c, o.max_pic_w.min(tw), pos2(tx, cy), acts);
        }
        RowBody::File(f) => {
            cy += 6.0;
            let k = media::file_key(f);
            let video = pa_matrix::model::attach::is_playable_video(f);
            let glyph = if video { "\u{25b6}" } else { "\u{1f4ce}" };
            let downloading = media.downloading.contains(&k);
            let sub = if downloading {
                "Downloading\u{2026}".to_owned()
            } else if let Some(e) = media.file_errors.get(&k) {
                format!("{e} \u{2014} click to retry")
            } else if video {
                describe_file(f).replace("click to play", "click to save")
            } else {
                describe_file(f)
            };
            let tip = if downloading {
                f.body.clone()
            } else if video {
                format!("Save {} \u{2014} {}", f.body, state::VIDEO_SAVE_HINT)
            } else {
                format!("Save {}", f.body)
            };
            let rr = Rect::from_min_size(pos2(tx, cy), vec2(tw.min(18.0 * tok::REM), 52.0));
            let resp = ui.interact(rr, ui.id().with(("mx-file", r.key())), Sense::click()).on_hover_text(tip);
            let fill = if resp.hovered() { tok::SEGMENT_ON } else { tok::RAISED };
            paint::raised(ui, rr, fill, 9);
            paint::text(ui, rr.left() + 12.0, rr.center().y, glyph, 20.0, tok::TEXT);
            let nx = rr.left() + 47.0;
            let mw = rr.right() - 12.0 - nx;
            paint::text(ui, nx, rr.top() + 10.0 + 8.5, &paint::ellipsize(ui, &f.body, 17.0, mw), 17.0, tok::TEXT);
            let sc = if media.file_errors.contains_key(&k) { FAILED } else { tok::DIM };
            paint::text(ui, nx, rr.top() + 27.0 + 7.5, &paint::ellipsize(ui, &sub, 15.0, mw), 15.0, sc);
            if resp.clicked() && !downloading {
                acts.push(Act::Save((**f).clone()));
            }
            cy += 52.0;
        }
        RowBody::NoAddress(t) => text_runs(ui, &mut cy, vec![Run::plain(t, base, 19.0)], 28.5),
        RowBody::Rich(rendered) => {
            let mut first = true;
            for blk in &rendered.blocks {
                if !first {
                    cy += 8.0;
                }
                first = false;
                match blk {
                    Block::Text(t) => {
                        let mut runs = runs_of(t, base, 19.0);
                        if view.emote {
                            runs.insert(0, Run::plain("* ", base, 19.0));
                        }
                        text_runs(ui, &mut cy, runs, 28.5);
                    }
                    Block::Code { text, .. } => {
                        let body = text.trim_end_matches('\n');
                        let lines: Vec<&str> = body.split('\n').collect();
                        let h = lines.len() as f32 * 24.65 + 2.0 * 9.0 + 4.0;
                        let rr = Rect::from_min_size(pos2(tx, cy + 7.0), vec2(tw, h));
                        paint::well(ui, rr, 7);
                        for (i, l) in lines.iter().enumerate() {
                            ui.painter().text(
                                pos2(rr.left() + 13.0, rr.top() + 11.0 + 24.65 * i as f32 + 12.3),
                                egui::Align2::LEFT_CENTER,
                                l,
                                egui::FontId::monospace(17.0),
                                tok::TEXT,
                            );
                        }
                        if ui.rect_contains_pointer(rr) {
                            let b = Rect::from_min_size(pos2(rr.right() - 5.0 - 30.0, rr.top() + 5.0), vec2(30.0, 28.0));
                            if paint::button(ui, b, "\u{1f4cb}", Tone::Plain, 17.0).on_hover_text("Copy").clicked() {
                                acts.push(Act::Copy(text.strip_suffix('\n').unwrap_or(text).to_owned()));
                            }
                        }
                        cy += h + 14.0;
                    }
                }
            }
            if rendered.truncated {
                cy += 4.0;
                paint::text(ui, tx, cy + 8.0, TRUNCATED_NOTE, 16.0, tok::WARN);
                cy += 16.0;
            }
        }
        RowBody::Plain(t) => {
            let mut runs = runs_of(t, base, 19.0);
            if view.emote {
                runs.insert(0, Run::plain("* ", base, 19.0));
            }
            text_runs(ui, &mut cy, runs, 28.5);
        }
    }
    // Reactions (MATRIX-63).
    if !r.reactions.is_empty() && !r.redacted {
        cy += 5.0;
        let mut rx = tx;
        for re in &r.reactions {
            let label = reaction_label(&re.key);
            let cnt = re.count.to_string();
            let kw = paint::width(ui, &label, 17.0);
            let nw = paint::width(ui, &cnt, 15.6);
            let bw = 9.0 + kw + 5.0 + nw + 9.0;
            if rx + bw > tx + tw && rx > tx {
                rx = tx;
                cy += 31.5 + 5.0;
            }
            let rr = Rect::from_min_size(pos2(rx, cy), vec2(bw, 31.5));
            let tip = format!("{} reacted with {}", re.sender_names.join(", "), re.key);
            let resp = ui.interact(rr, ui.id().with(("mx-react", r.key(), &re.key)), Sense::click()).on_hover_text(tip);
            let (fill, ink) = if re.mine {
                (kit::fill_for(&resp, tok::PRIMARY), Color32::WHITE)
            } else {
                // `.mx-react:hover{color:#f1efec}`
                (tok::SEGMENT_ON, if resp.hovered() { tok::TEXT } else { tok::MUTED })
            };
            let fill = if re.pending { fill.gamma_multiply(0.6) } else { fill };
            paint::boxed(ui, rr, fill, 12);
            if re.mine {
                kit::paint_bevel(ui, rr, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, 12);
            } else {
                kit::paint_bevel(ui, rr, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 12);
            }
            paint::text(ui, rr.left() + 9.0, rr.center().y - 0.5, &label, 17.0, ink);
            paint::text(ui, rr.left() + 9.0 + kw + 5.0, rr.center().y, &cnt, 15.6, ink);
            if resp.clicked() && actions.react {
                acts.push(Act::React(r.key(), re.key.clone()));
            }
            rx += bw + 5.0;
        }
        cy += 31.5;
    }
    // Thread summary (MATRIX-79).
    if let Some(t) = r.thread.as_ref().filter(|_| !r.redacted && !o.in_thread) {
        cy += 6.0;
        let n = state::summary_count(t.count);
        let last = if t.last_sender_name.is_empty() { String::new() } else { format!("{}: {}", t.last_sender_name, t.last_preview) };
        let h = if last.is_empty() { 31.0 } else { 52.0 };
        let rr = Rect::from_min_size(pos2(tx, cy), vec2(tw, h));
        let tip = if t.unread > 0 {
            format!("Open thread \u{2014} {} unread", t.unread)
        } else if t.participated {
            "Open thread \u{2014} you are in it".to_owned()
        } else {
            "Open thread".to_owned()
        };
        let resp = ui.interact(rr, ui.id().with(("mx-thread", r.key())), Sense::click()).on_hover_text(tip);
        paint::boxed(ui, rr, if resp.hovered() { tok::SEGMENT_ON } else { tok::INSET }, 7);
        kit::paint_bevel(ui, rr, tok::SEGMENT_ON, tok::BEVEL_BOTTOM, 7);
        let color = if t.highlight > 0 { tok::PRIMARY_TOP } else if t.unread > 0 { tok::TEXT_BRIGHT } else { tok::LINK };
        paint::text(ui, rr.left() + 11.0, rr.top() + 15.5, "\u{21b3}", 17.0, tok::TEXT);
        paint::bold(ui, rr.left() + 36.0, rr.top() + 9.0 + 8.0, &n, 15.6, color);
        if !last.is_empty() {
            paint::text(ui, rr.left() + 36.0, rr.top() + 9.0 + 16.0 + 1.0 + 8.0, &paint::ellipsize(ui, &last, 15.6, tw - 48.0), 15.6, tok::DIM);
        }
        if resp.clicked()
            && let Some(id) = &r.event_id
        {
            acts.push(Act::Thread(id.clone()));
        }
        cy += h;
    }
    // The gutter: readers, else the check (MATRIX-52).
    let readers = r.event_id.as_ref().and_then(|id| tl.readers.get(id)).filter(|v| !v.is_empty());
    if let Some(rs) = readers {
        cy += 2.0;
        let names: Vec<&str> = rs.iter().map(|x| x.display_name.as_str()).collect();
        let extra_n = rs.len().saturating_sub(items::MAX_RECEIPT_AVATARS);
        let mut rx = x + w;
        let band = Rect::from_min_size(pos2(x, cy), vec2(w, 25.0));
        for u in rs.iter().take(items::MAX_RECEIPT_AVATARS).rev() {
            rx -= 25.0;
            paint::avatar(ui, media, &mut chat.out, pos2(rx, cy), paint::Av::TINY, &u.user_id, &u.display_name, u.avatar_mxc.as_deref());
            rx -= 3.0;
        }
        if extra_n > 0 {
            let s = format!("+{extra_n}");
            let sw = paint::width(ui, &s, 14.0);
            paint::text(ui, rx - sw, cy + 12.5, &s, 14.0, tok::DIM);
        }
        ui.interact(band, ui.id().with(("mx-readers", r.key())), Sense::hover()).on_hover_text(format!("Read by {}", names.join(", ")));
        cy += 25.0;
    } else if o.sent_check {
        cy += 2.0;
        let cw = paint::width(ui, "\u{2713}", 16.0);
        paint::text(ui, x + w - cw, cy + 8.0, "\u{2713}", 16.0, Color32::from_rgb(0x7f, 0xbf, 0x6a));
        cy += 16.0;
    }
    let h = cy - y;
    let row_rect = Rect::from_min_size(pos2(x, y), vec2(w, h));
    if let Some(t) = o.flash {
        let a = (1.0 - (chat.now - t) / FLASH_SECS).clamp(0.0, 1.0) as f32;
        ui.painter().rect_filled(row_rect, 0, Color32::from_rgba_unmultiplied(231, 218, 0, (0.22 * a * 255.0) as u8));
        if chat.now - t < 0.05 {
            ui.scroll_to_rect(row_rect, Some(Align::Center));
        }
    }
    for (hr, link) in hits {
        let resp = ui.interact(hr, ui.id().with(("mx-link", r.key(), hr.min.x as i32, hr.min.y as i32)), Sense::click());
        if resp.clicked() {
            if let Some(why) = link.strip_prefix("retry:") {
                let _ = why;
                if let Some(t) = &r.txn_id {
                    acts.push(Act::Retry(t.clone()));
                }
            } else if link == "unlock:" {
                acts.push(Act::Unlock);
            } else {
                match user_id_from_permalink(&link) {
                    Some(u) => acts.push(Act::User(u, [hr.left(), hr.bottom()])),
                    None => acts.push(Act::Url(link)),
                }
            }
        }
    }
    // The `⋯` button on hover (MATRIX-66).
    let hovered = ui.rect_contains_pointer(row_rect.expand2(vec2(0.0, 0.0)));
    if actions.any && (hovered || o.menu_open) {
        let b = Rect::from_min_size(pos2(x + w - 37.0, y - 4.0), vec2(37.0, 25.8));
        let resp = ui.interact(b, ui.id().with(("mx-menu-btn", r.key())), Sense::click());
        paint::raised(ui, b, tok::RAISED, 7);
        paint::text(ui, b.center().x - paint::width(ui, "\u{22ef}", 19.0) / 2.0, b.center().y, "\u{22ef}", 19.0, if resp.hovered() { tok::TEXT } else { tok::MUTED });
        if resp.on_hover_text("Message actions").clicked() {
            acts.push(Act::Menu(r.key(), [b.right(), b.bottom()]));
        }
    }
    if let RowBody::Failure { code, .. } = &view.body {
        ui.interact(row_rect, ui.id().with(("mx-code", r.key())), Sense::hover()).on_hover_text(code);
    }
    h
}

/// How far beyond the viewport (points) a picture is still fetched and kept drawn: about a screen,
/// so scrolling in finds it loaded.
const PICTURE_PREFETCH: f32 = 600.0;

/// A picture: a well of the event's own proportions, the bytes inside once they arrive. Returns
/// its height.
fn picture(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    c: &pa_matrix::model::attach::ImageContent,
    max_w: f32,
    at: egui::Pos2,
    acts: &mut Vec<Act>,
) -> f32 {
    let k = media::image_key(c);
    let size_for = |w: f32, h: f32| {
        let width = w.min(max_w).max(16.0);
        let mut hh = width * h / w.max(1.0);
        let mut ww = width;
        if hh > 16.0 * tok::REM {
            hh = 16.0 * tok::REM;
            ww = (hh * w / h.max(1.0)).min(width);
        }
        vec2(ww, hh)
    };
    let (iw, ih) = (c.w.map(|v| v as f32), c.h.map(|v| v as f32));
    // A picture well away from the viewport is neither fetched nor drawn, only measured: the
    // timeline lays out up to 400 rows, and counting all of their pictures as on screen would
    // leave the texture budget nothing to evict. The height is what the drawn branches below give.
    let placeholder = || match (iw, ih) {
        (Some(w), Some(h)) => size_for(w, h),
        _ => Vec2::splat((8.0 * tok::REM).min(max_w)),
    };
    let height = match media.peek(&k) {
        Some(PicState::Failed(_)) => 40.0,
        Some(PicState::Ready(p)) => size_for(iw.unwrap_or(p.size[0] as f32), ih.unwrap_or(p.size[1] as f32)).y,
        _ => placeholder().y,
    };
    let near = Rect::from_min_size(at, vec2(max_w, height)).expand(PICTURE_PREFETCH);
    if !near.intersects(ui.clip_rect()) {
        return height;
    }
    media.want_image(c, &mut chat.out);
    match media.pic(&k) {
        Some(PicState::Failed(e)) => {
            let text = if e.contains("format") || e.contains("could not be read") {
                format!("\u{1f4ce} {} \u{2014} {}", c.body, tt::PICTURE_UNDISPLAYABLE)
            } else {
                format!("\u{1f4ce} {} \u{2014} {e} (click to retry)", c.body)
            };
            let sz = vec2(max_w.min(18.0 * tok::REM), 40.0);
            let rr = Rect::from_min_size(at, sz);
            paint::boxed(ui, rr, tok::DEEP_INSET, 9);
            ui.painter().rect_stroke(rr, CornerRadius::same(9), Stroke::new(tok::BORDER_W, tok::DANGER), StrokeKind::Inside);
            paint::text(ui, rr.left() + 10.0, rr.center().y, &paint::ellipsize(ui, &text, 16.0, sz.x - 20.0), 16.0, tok::DIM);
            if ui.interact(rr, ui.id().with(("mx-pic", &k)), Sense::click()).clicked() {
                acts.push(Act::RetryPic(k));
            }
            sz.y
        }
        Some(PicState::Ready(p)) => {
            let (tex, next) = p.frame_at(chat.now);
            let sz = size_for(iw.unwrap_or(p.size[0] as f32), ih.unwrap_or(p.size[1] as f32));
            let rr = Rect::from_min_size(at, sz);
            paint::well(ui, rr, 9);
            let inner = rr.shrink(2.0);
            let ar = p.size[0] as f32 / (p.size[1] as f32).max(1.0);
            let fit = if inner.width() / inner.height().max(1.0) > ar {
                vec2(inner.height() * ar, inner.height())
            } else {
                vec2(inner.width(), inner.width() / ar.max(0.01))
            };
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(inner.center(), fit),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            if let Some(n) = next {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(n.max(0.016)));
            }
            let resp = ui
                .interact(rr, ui.id().with(("mx-pic", &k)), Sense::click())
                .on_hover_text(&c.body)
                .on_hover_cursor(egui::CursorIcon::ZoomIn);
            if resp.clicked() {
                let full = media.want_full_image(c, &mut chat.out);
                acts.push(Act::Lightbox(full, c.body.clone()));
            }
            sz.y
        }
        _ => {
            let sz = placeholder();
            let rr = Rect::from_min_size(at, sz);
            let a = widgets::pulse_alpha(chat.now);
            let mut cc = ui.new_child(egui::UiBuilder::new().max_rect(rr));
            cc.multiply_opacity(a);
            paint::well(&cc, rr, 9);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            sz.y
        }
    }
}

fn full_time(ts: i64, clock: &SystemClock) -> String {
    use pa_matrix::text::fmt::LocalClock;
    let c = clock.civil(ts);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        c.year,
        c.month0 + 1,
        c.day,
        c.hour,
        c.minute
    )
}


struct RowOpts {
    sent_check: bool,
    menu_open: bool,
    flash: Option<f64>,
    composer_usable: bool,
    max_pic_w: f32,
    in_thread: bool,
}

/// What the reply/edit bar, the upload lines and the box need below the timeline.
fn bottom_height(chat: &Chat, key: &RoomKey) -> f32 {
    let typing = 22.0;
    if !chat.composer_usable() {
        return typing + 2.0 + 20.0 + 50.0;
    }
    let mut rows = 1;
    let mut h = 132.0_f32.max(composer_box_h(chat));
    if chat.composer.mode != ComposerMode::Plain {
        h += 48.0 + 10.0;
        rows += 1;
    }
    if chat.upload.as_ref().is_some_and(|u| u.key == *key) {
        h += 16.0 + 10.0;
    }
    if chat.upload_error.as_ref().is_some_and(|(k, _)| k == key) {
        h += 16.0 + 10.0;
    }
    let _ = rows;
    typing + 2.0 + 20.0 + h
}

/// The message box's height: two lines, growing to `max-height: 7.5rem` plus padding.
fn composer_box_h(chat: &Chat) -> f32 {
    let lines = chat.composer.text.split('\n').count().max(2) as f32;
    (lines * 28.5 + 20.0).min(7.5 * tok::REM + 20.0)
}

/// Typing line, upload status, reply/edit bar, composer, in `area` (the column's bottom).
fn bottom(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, key: &RoomKey, area: Rect, padx: f32) {
    let line = chat.timelines.get(key).and_then(|t| typing_line(&t.typing));
    if let Some(line) = line {
        paint::text(ui, area.left() + padx, area.top() + 7.0, &paint::ellipsize(ui, &line, 15.0, area.width() - 2.0 * padx), 15.0, tok::DIM);
    }
    let comp = Rect::from_min_max(pos2(area.left(), area.top() + 22.0), area.max);
    ui.painter().rect_filled(comp, 0, tok::SURFACE);
    paint::rule_h(ui, comp.left(), comp.right(), comp.top(), 2.0, tok::BORDER);
    let mut y = comp.top() + 2.0 + 10.0;
    let x = comp.left() + padx;
    let w = comp.width() - 2.0 * padx;
    if !chat.composer_usable() {
        let r = Rect::from_min_size(pos2(x, y), vec2(w, 50.0));
        paint::raised(ui, r, tok::INSET, 9);
        let lines = kit::wrap_words(ui.painter(), st::ENCRYPTION_UNAVAILABLE_COMPOSER, &paint::font(17.0), w - 24.0);
        for (i, l) in lines.iter().enumerate() {
            paint::text(ui, r.left() + 14.0, r.top() + 18.0 + 20.0 * i as f32, l, 17.0, tok::WARN);
        }
        return;
    }
    if let Some(u) = chat.upload.as_ref().filter(|u| u.key == *key) {
        let s = if u.percent > 0 { format!("Sending {}\u{2026} {}%", u.name, u.percent) } else { format!("Sending {}\u{2026}", u.name) };
        paint::text(ui, x, y + 8.0, &paint::ellipsize(ui, &s, 16.0, w), 16.0, tok::MUTED);
        y += 26.0;
    }
    if let Some((k, e)) = &chat.upload_error
        && k == key
    {
        paint::text(ui, x, y + 8.0, &paint::ellipsize(ui, e, 16.0, w), 16.0, FAILED);
        y += 26.0;
    }
    // Reply / edit bar (MATRIX-56).
    let ctx = match chat.composer.mode.clone() {
        ComposerMode::Plain => None,
        ComposerMode::Reply { name, body, .. } => Some((format!("Replying to {name}"), body, "\u{21a9}")),
        ComposerMode::Edit { .. } => Some((tt::EDITING_TITLE.to_owned(), tt::EDITING_HINT.to_owned(), "\u{270e}")),
    };
    if let Some((who, what, glyph)) = ctx {
        let r = Rect::from_min_size(pos2(x, y), vec2(w, 48.0));
        paint::raised(ui, r, tok::INSET, 9);
        paint::text(ui, r.left() + 11.0, r.center().y, glyph, 20.0, tok::LINK);
        let tx = r.left() + 32.5;
        let bw = 36.3;
        let mw = r.right() - 11.0 - bw - 9.0 - tx;
        paint::text(ui, tx, r.top() + 8.0 + 7.5, &paint::ellipsize(ui, &who, 15.2, mw), 15.2, tok::MUTED);
        paint::text(ui, tx, r.top() + 8.0 + 16.0 + 8.0, &paint::ellipsize(ui, &what.replace('\n', " "), 16.0, mw), 16.0, tok::DIM);
        let b = Rect::from_min_size(pos2(r.right() - 11.0 - bw, r.top() + 8.0), vec2(bw, 32.0));
        if paint::button(ui, b, "\u{2715}", Tone::Plain, 17.0).on_hover_text("Cancel").clicked() {
            chat.cancel_mode();
        }
        y += 48.0 + 10.0;
    }
    composer(ui, chat, media, key, Rect::from_min_max(pos2(x, y), pos2(x + w, area.bottom() - 10.0)), comp.top());
}

/// The message box's widget id (a paste checks whether it has the focus).
pub fn composer_id() -> egui::Id {
    egui::Id::new("pa-mx-composer-text")
}

fn composer(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, key: &RoomKey, rect: Rect, comp_top: f32) {
    let id = composer_id();
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    // The mention list (MATRIX-58) gets ↑/↓/Enter/Tab/Escape first.
    let caret = egui::TextEdit::load_state(ui.ctx(), id)
        .and_then(|s| s.cursor.char_range())
        .filter(|r| r.is_empty())
        .map(|r| r.primary.index.0);
    let query = caret
        .and_then(|c| mentions::query_at(&chat.composer.text, c))
        .filter(|_| focused);
    let candidates = chat.mention_candidates();
    let suggestions: Vec<mentions::Candidate> = query
        .as_ref()
        .map(|q| {
            mentions::suggestions(&candidates, &q.query, &chat.recent_speakers)
                .into_iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut pick: Option<mentions::Candidate> = None;
    if !suggestions.is_empty() {
        let at = suggestions
            .iter()
            .position(|s| Some(&s.user_id) == chat.composer.mention_pick.as_ref())
            .unwrap_or(0);
        let n = suggestions.len();
        let (up, down, enter, esc) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        let mut at = at;
        if up {
            at = (at + n - 1) % n;
        }
        if down {
            at = (at + 1) % n;
        }
        chat.composer.mention_pick = Some(suggestions[at].user_id.clone());
        if enter {
            pick = Some(suggestions[at].clone());
        }
        egui::Area::new(egui::Id::new("pa-mx-mentions"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(pos2(rect.left(), comp_top - 5.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(tok::SURFACE)
                    .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(5))
                    .show(ui, |ui| {
                        ui.set_width(rect.width() - 10.0);
                        for (i, s) in suggestions.iter().enumerate() {
                            let (rr, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
                            if i == at {
                                paint::boxed(ui, rr, tok::SEGMENT_ON, 9);
                            }
                            paint::avatar(ui, media, &mut chat.out, pos2(rr.left() + 9.0, rr.top() + 4.0), paint::Av::MENTION, &s.user_id, &s.name, s.avatar_mxc.as_deref());
                            let nw = paint::text(ui, rr.left() + 9.0 + 34.0 + 10.0, rr.center().y, &s.name, 20.0, tok::TEXT);
                            let ux = rr.left() + 9.0 + 34.0 + 10.0 + nw + 10.0;
                            paint::text(ui, ux, rr.center().y, &paint::ellipsize(ui, &s.user_id, 16.0, rr.right() - 9.0 - ux), 16.0, tok::DIM);
                            if resp.hovered() {
                                chat.composer.mention_pick = Some(s.user_id.clone());
                            }
                            if resp.clicked() {
                                pick = Some(s.clone());
                            }
                        }
                    });
            });
        if esc {
            chat.composer.mention_pick = None;
            // Closing the list: move the caret out of the query by inserting nothing; the next
            // keystroke reopens it, as the TypeScript's does.
        }
    }
    if let (Some(c), Some(q), Some(caret)) = (pick, &query, caret) {
        let chars: Vec<char> = chat.composer.text.chars().collect();
        let before: String = chars[..q.start].iter().collect();
        let after: String = chars[caret.min(chars.len())..].iter().collect();
        let ins = mentions::mention_text(&c);
        let new_caret = before.chars().count() + ins.chars().count();
        chat.composer.text = format!("{before}{ins}{after}");
        set_caret(ui.ctx(), id, new_caret);
        chat.composer.mention_pick = None;
    }
    // While `Send this picture?` is open the keyboard belongs to the dialog: the box gives its
    // focus up (the dialog's Send takes it) and owns no key, so the Enter that answers the dialog
    // cannot also send what is typed here. It gets the focus back when the dialog is answered.
    let dialog_open = chat.pending_file.is_some();
    if dialog_open {
        ui.ctx().memory_mut(|m| m.surrender_focus(id));
    }
    // Enter sends, Shift+Enter is a newline, Escape cancels reply/edit then blurs (MATRIX-100).
    let focused = !dialog_open && ui.ctx().memory(|m| m.has_focus(id));
    let mut submit = false;
    if focused {
        let (enter, esc) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        submit = enter;
        if esc {
            if chat.composer.mode != ComposerMode::Plain {
                chat.cancel_mode();
            } else {
                ui.ctx().memory_mut(|m| m.surrender_focus(id));
            }
        }
    }
    // The box and the 😊 / 📎 / ➤ column beside it, bottom-aligned.
    let btn_w = 53.2;
    let col_x = rect.right() - btn_w;
    let box_w = col_x - 10.0 - rect.left();
    let box_h = composer_box_h(chat);
    let box_r = Rect::from_min_size(pos2(rect.left(), rect.bottom() - box_h), vec2(box_w, box_h));
    ui.painter().rect(box_r, CornerRadius::same(7), tok::INSET, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
    kit::paint_bevel(ui, box_r, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    let inner = Rect::from_min_max(box_r.min + vec2(13.0, 8.0), box_r.max - vec2(13.0, 8.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(Align::Min)));
    child.visuals_mut().override_text_color = Some(tok::TEXT);
    child.spacing_mut().item_spacing = Vec2::ZERO;
    let edit = egui::TextEdit::multiline(&mut chat.composer.text)
        .id(id)
        .font(egui::FontId::proportional(19.0))
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::ZERO)
        .desired_rows(2)
        .desired_width(inner.width());
    let resp = egui::ScrollArea::vertical()
        .id_salt("pa-mx-composer-scroll")
        .max_height(inner.height())
        .show(&mut child, |ui| ui.add(edit))
        .inner;
    if std::mem::take(&mut chat.composer.focus) {
        resp.request_focus();
        ui.ctx().request_repaint();
    }
    // The browser's focus ring: a white line outside the border (the memory's answer, not
    // `Response::has_focus`, which also wants the window focused).
    if ui.memory(|m| m.focused()) == Some(id) {
        ui.painter().rect_stroke(box_r, CornerRadius::same(7), Stroke::new(tok::BORDER_W, Color32::from_rgb(16, 16, 16)), StrokeKind::Inside);
        ui.painter().rect_stroke(box_r, CornerRadius::same(7), Stroke::new(1.0, Color32::WHITE), StrokeKind::Outside);
    }
    if std::mem::take(&mut chat.composer.caret_to_end) {
        let n = chat.composer.text.chars().count();
        set_caret(ui.ctx(), id, n);
    }
    if resp.changed() {
        if !matches!(chat.composer.mode, ComposerMode::Edit { .. }) {
            chat.drafts.insert(key.clone(), chat.composer.text.clone());
        }
        chat.typed();
    }
    let by = |i: f32| Rect::from_min_size(pos2(col_x, rect.bottom() - 132.0 + 46.0 * i), vec2(btn_w, 40.0));
    let e = paint::button(ui, by(0.0), "\u{1f60a}", Tone::Plain, 17.0).on_hover_text("Emoji");
    if e.clicked() {
        chat.popover = match chat.popover {
            Some(Popover::Emoji { react_to: None, .. }) => None,
            _ => Some(Popover::Emoji { react_to: None, at: [e.rect.right(), e.rect.top()] }),
        };
    }
    let busy = chat.upload.is_some();
    let a = ui.add_enabled_ui(!busy, |ui| paint::button(ui, by(1.0), "\u{1f4ce}", Tone::Plain, 17.0).on_hover_text("Attach a file")).inner;
    if a.clicked() {
        chat.fx.push(Fx::Pick(PickFor::Attachment(key.clone())));
    }
    let editing = matches!(chat.composer.mode, ComposerMode::Edit { .. });
    let (glyph, tip) = if editing { ("\u{2713}", "Save the edit") } else { ("\u{27a4}", "Send") };
    if paint::button(ui, by(2.0), glyph, Tone::Primary, 12.0).on_hover_text(tip).clicked() {
        submit = true;
    }
    if submit {
        chat.submit();
    }
}

fn set_caret(ctx: &egui::Context, id: egui::Id, at: usize) {
    if let Some(mut s) = egui::TextEdit::load_state(ctx, id) {
        let c = egui::text::CCursor::new(at);
        s.cursor.set_char_range(Some(egui::text::CCursorRange::one(c)));
        s.store(ctx, id);
    }
}

/// Inserts text at the composer's caret (the emoji picker, the user card's `@ Mention`).
pub fn insert_at_caret(ctx: &egui::Context, chat: &mut Chat, text: &str) {
    let id = composer_id();
    let chars: Vec<char> = chat.composer.text.chars().collect();
    let (a, b) = egui::TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| {
            let x = r.primary.index.0.min(chars.len());
            let y = r.secondary.index.0.min(chars.len());
            (x.min(y), x.max(y))
        })
        .unwrap_or((chars.len(), chars.len()));
    let before: String = chars[..a].iter().collect();
    let after: String = chars[b..].iter().collect();
    chat.composer.text = format!("{before}{text}{after}");
    set_caret(ctx, id, a + text.chars().count());
    chat.composer.focus = true;
    if let Some(k) = chat.open_key.clone()
        && !matches!(chat.composer.mode, ComposerMode::Edit { .. })
    {
        chat.drafts.insert(k, chat.composer.text.clone());
    }
}
