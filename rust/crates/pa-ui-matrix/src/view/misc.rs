//! The views on top of a room: threads (MATRIX-82), pictures & files (MATRIX-85), about this chat
//! (MATRIX-86).

use bevy_egui::egui::{self, Color32, Rect, Sense, Ui, pos2, vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_matrix::MatrixCommand;
use pa_matrix::model::RowKind;
use pa_matrix::model::attach::{FileContent, ImageContent};
use pa_matrix::text::fmt::{SystemClock, describe_file, fmt_relative};

use super::paint::{self, G};
use crate::media::{self, MediaStore, PicState};
use crate::state::{self, Chat, SaveRequest, now_ms};

/// The faded red of an error line.
const ERR: Color32 = Color32::from_rgb(0xf6, 0xcd, 0xd4);

/// A `.mx-subhead` inside a padded section, with the section's gap after it.
fn sub_head(ui: &mut Ui, g: G, title: &str) -> bool {
    let back = paint::subhead(ui, g, title, None);
    ui.add_space(g.gap());
    back
}

/// The threads list of a room.
pub fn threads(ui: &mut Ui, chat: &mut Chat, g: G, room: &str) {
    if sub_head(ui, g, "\u{1f9f5} Threads") {
        chat.nav.back();
        return;
    }
    let (mut list, loading, error) = chat.threads.get(room).cloned().unwrap_or_default();
    list.sort_by(|a, b| (b.unread > 0).cmp(&(a.unread > 0)).then(b.last_ts.cmp(&a.last_ts)));
    let clock = SystemClock::new();
    let now = now_ms();
    let (_, side, _) = g.pad();
    let w = g.w - 2.0 * side;
    let mut open: Option<String> = None;
    let msg = if !error.is_empty() {
        Some((format!("Couldn\u{2019}t load older threads \u{2014} {error}"), ERR))
    } else if loading && list.is_empty() {
        Some(("Loading threads\u{2026}".to_owned(), tok::DIM))
    } else if list.is_empty() {
        Some(("No threads here yet. Pick \u{22ef} on a message and \u{201c}Reply in thread\u{201d} to start one.".to_owned(), tok::DIM))
    } else {
        None
    };
    if let Some((m, c)) = msg {
        let lines = kit::wrap_words(ui.painter(), &m, &paint::font(20.0), w);
        let r = paint::row(ui, g.w, 24.0 * lines.len() as f32);
        for (i, l) in lines.iter().enumerate() {
            paint::text(ui, r.left() + side, r.top() + 12.0 + 24.0 * i as f32, l, 20.0, c);
        }
    }
    for t in &list {
        let r = paint::row(ui, g.w, 62.0);
        let rect = Rect::from_min_size(pos2(r.left() + side, r.top()), vec2(w, 62.0));
        let resp = ui.interact(rect, ui.id().with(("mx-thread", &t.root_id)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, 0, tok::SEGMENT_ON);
        }
        paint::hairline(ui, rect);
        let mut right = rect.right() - 12.0;
        if t.unread > 0 {
            right -= paint::badge(ui, right, rect.center().y, &t.unread.to_string(), t.highlight > 0) + 8.0;
        }
        if t.last_ts > 0 {
            let rel = fmt_relative(t.last_ts as i64, now, &clock);
            right -= paint::text_right(ui, right, rect.center().y, &rel, 15.6, tok::DIM) + 8.0;
        }
        let head = if t.root_sender_name.is_empty() { "Thread".to_owned() } else { format!("{}: {}", t.root_sender_name, t.root_preview) };
        let mw = right - rect.left() - 12.0;
        let color = if t.unread > 0 { tok::TEXT_BRIGHT } else { paint::NAME };
        paint::text(ui, rect.left() + 12.0, rect.top() + 19.0, &paint::ellipsize(ui, &head, 19.0, mw), 19.0, color);
        let mut line = state::list_count(t.count);
        if !t.last_sender_name.is_empty() {
            line.push_str(&format!(" \u{b7} {}: {}", t.last_sender_name, t.last_preview));
        }
        paint::text(ui, rect.left() + 12.0, rect.top() + 43.0, &paint::ellipsize(ui, &line, 16.0, mw), 16.0, tok::MUTED);
        let tip = if t.participated { "You are in this thread" } else { "Open thread" };
        if resp.on_hover_text(tip).clicked() {
            open = Some(t.root_id.clone());
        }
    }
    if let Some(id) = open {
        chat.open_thread(room, &id);
    }
}

/// A `.mx-file` row of the media view (full width, 52 px).
fn file_row(ui: &mut Ui, rect: Rect, f: &FileContent, sub: &str, tip: &str, failed: bool) -> egui::Response {
    let resp = ui.interact(rect, ui.id().with(("mx-media-file", &f.body, rect.top() as i32)), Sense::click()).on_hover_text(tip);
    paint::raised(ui, rect, if resp.hovered() { tok::SEGMENT_ON } else { tok::RAISED }, 9);
    paint::text(ui, rect.left() + 12.0, rect.center().y, "\u{1f4ce}", 20.0, tok::TEXT);
    let nx = rect.left() + 47.0;
    let mw = rect.right() - 12.0 - nx;
    paint::text(ui, nx, rect.top() + 18.5, &paint::ellipsize(ui, &f.body, 17.0, mw), 17.0, tok::TEXT);
    paint::text(ui, nx, rect.top() + 34.5, &paint::ellipsize(ui, sub, 15.0, mw), 15.0, if failed { ERR } else { tok::DIM });
    resp
}

/// Pictures and files of the loaded messages, newest first.
pub fn media_view(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, g: G, room: &str) {
    let mut pics: Vec<(ImageContent, String, u64)> = Vec::new();
    let mut files: Vec<(FileContent, String, u64)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let (loading, hit_start, error) = chat.timelines.iter().filter(|(k, _)| k.room_id == room).fold((false, false, String::new()), |acc, (k, t)| {
        for r in t.rows.iter().rev() {
            if r.redacted {
                continue;
            }
            if let RowKind::Message { image, file, .. } = &r.kind {
                if let Some(i) = image
                    && seen.insert(media::image_key(i))
                {
                    pics.push(((**i).clone(), r.sender_name.clone(), r.ts));
                }
                if let Some(f) = file
                    && seen.insert(media::file_key(f))
                {
                    files.push(((**f).clone(), r.sender_name.clone(), r.ts));
                }
            }
        }
        if k.thread.is_none() { (t.loading, t.hit_start, t.error.clone()) } else { acc }
    });
    pics.sort_by_key(|p| std::cmp::Reverse(p.2));
    files.sort_by_key(|f| std::cmp::Reverse(f.2));
    let clock = SystemClock::new();
    let now = now_ms();
    let mut back = false;
    let mut lightbox: Option<(String, String)> = None;
    let mut retry: Option<String> = None;
    let mut save: Option<FileContent> = None;
    let mut older = false;
    paint::section(ui, g, "media", |ui, s| {
        back = s.back(ui);
        if pics.is_empty() && files.is_empty() {
            s.text(ui, "No pictures or files in the loaded messages yet.", 20.0, 24.0, tok::DIM, true);
        }
        if !pics.is_empty() {
            s.label(ui, &format!("PICTURES ({})", pics.len()), tok::DIM);
            let cols = (((s.w() + 8.0) / (90.0 + 8.0)).floor() as usize).max(1);
            let tile = (s.w() - 8.0 * (cols as f32 - 1.0)) / cols as f32;
            let rows = pics.len().div_ceil(cols);
            let area = s.row(ui, rows as f32 * tile + 8.0 * (rows as f32 - 1.0), true);
            for (i, (c, who, ts)) in pics.iter().enumerate() {
                let (cx, cy) = (i % cols, i / cols);
                let rect = Rect::from_min_size(pos2(area.left() + cx as f32 * (tile + 8.0), area.top() + cy as f32 * (tile + 8.0)), vec2(tile, tile));
                // Only what is in view is fetched and drawn: a room's whole picture history would
                // otherwise be on screen, as far as the texture budget can tell.
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                media.want_image(c, &mut chat.out);
                let k = media::image_key(c);
                let tip = format!("{} \u{b7} {who} \u{b7} {}", c.body, fmt_relative(*ts as i64, now, &clock));
                let resp = ui.interact(rect, ui.id().with(("mx-thumb", &k)), Sense::click()).on_hover_text(tip);
                match media.pic(&k) {
                    Some(PicState::Ready(p)) => {
                        paint::well(ui, rect, 7);
                        let inner = rect.shrink(2.0);
                        let sz = vec2(p.size[0] as f32, p.size[1] as f32);
                        let f = (inner.width() / sz.x).max(inner.height() / sz.y);
                        let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(inner.width() / (sz.x * f), inner.height() / (sz.y * f)));
                        ui.painter().image(p.tex.id(), inner, uv, Color32::WHITE);
                        if resp.hovered() {
                            paint::hot(ui, rect, 7);
                        }
                        if resp.clicked() {
                            lightbox = Some((media.want_full_image(c, &mut chat.out), c.body.clone()));
                        }
                    }
                    Some(PicState::Failed(_)) => {
                        paint::well(ui, rect, 7);
                        ui.painter().rect_stroke(rect, egui::CornerRadius::same(7), egui::Stroke::new(tok::BORDER_W, tok::DANGER), egui::StrokeKind::Inside);
                        paint::text(ui, rect.center().x - paint::width(ui, "\u{1f5bc}", 22.0) / 2.0, rect.center().y, "\u{1f5bc}", 22.0, tok::DIM);
                        if resp.clicked() {
                            retry = Some(k.clone());
                        }
                    }
                    _ => {
                        let mut cc = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                        cc.multiply_opacity(widgets_pulse(chat.now));
                        paint::well(&cc, rect, 7);
                        paint::text(&cc, rect.center().x - paint::width(&cc, "\u{1f5bc}", 22.0) / 2.0, rect.center().y, "\u{1f5bc}", 22.0, tok::DIM);
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                    }
                }
            }
        }
        if !files.is_empty() {
            s.label(ui, &format!("FILES ({})", files.len()), tok::DIM);
            for (f, who, ts) in &files {
                let k = media::file_key(f);
                let busy = media.downloading.contains(&k);
                let failed = media.file_errors.contains_key(&k);
                let sub = match media.file_errors.get(&k) {
                    Some(e) => format!("{e} \u{2014} click to retry"),
                    None if busy => "Downloading\u{2026}".to_owned(),
                    None => describe_file(f),
                };
                let tip = format!("{} \u{b7} {who} \u{b7} {}", f.body, fmt_relative(*ts as i64, now, &clock));
                let r = s.row(ui, 52.0, false);
                if file_row(ui, r, f, &sub, &tip, failed).clicked() && !busy {
                    save = Some(f.clone());
                }
                ui.add_space(6.0);
            }
            ui.add_space(s.gap - 6.0);
        }
        let note = if !error.is_empty() {
            (error.clone(), ERR)
        } else if hit_start {
            ("That covers this whole conversation.".to_owned(), tok::DIM)
        } else {
            ("Showing what this session has loaded \u{2014} older messages may hold more.".to_owned(), tok::DIM)
        };
        s.text(ui, &note.0, 15.0, 15.0, note.1, true);
        if !hit_start {
            let label = if loading { "Loading\u{2026}" } else { "Load older messages" };
            let r = s.row(ui, 48.0, false);
            older = ui.add_enabled_ui(!loading, |ui| paint::button(ui, r, label, Tone::Plain, 20.0).clicked()).inner;
        }
    });
    if back {
        chat.nav.back();
    }
    if let Some((k, n)) = lightbox {
        chat.lightbox = Some((k, n));
    }
    if let Some(k) = retry {
        media.retry(&k);
    }
    if let Some(f) = save {
        let k = media::file_key(&f);
        media.file_errors.remove(&k);
        media.downloading.insert(k.clone());
        chat.saves.push(SaveRequest { key: format!("save:{k}"), name: pa_matrix::model::attach::sanitize_filename(&f.body, "file") });
        chat.send(MatrixCommand::FetchFile { key: format!("save:{k}"), content: f });
    }
    if older {
        let key = pa_matrix::RoomKey::room(room);
        if let Some(t) = chat.timelines.get_mut(&key) {
            t.loading = true;
        }
        chat.send(MatrixCommand::Paginate(key));
    }
}

/// The pulse of a loading picture (`mx-img-pulse`).
fn widgets_pulse(now: f64) -> f32 {
    super::widgets::pulse_alpha(now)
}

/// About this chat (MATRIX-86): what the room list knows (name, members, encryption) plus the topic
/// and history visibility the service reads from the room's state.
pub fn info(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, g: G, room: &str) {
    if sub_head(ui, g, "\u{2139}\u{fe0f} About this chat") {
        chat.nav.back();
        return;
    }
    let (_, side, _) = g.pad();
    let w = g.w - 2.0 * side;
    let gap = g.gap();
    let Some(r) = chat.row(room).cloned() else {
        let lines = kit::wrap_words(ui.painter(), "This chat isn't loaded on this device, so its settings can't be shown.", &paint::font(20.0), w);
        let rr = paint::row(ui, g.w, 24.0 * lines.len() as f32);
        for (i, l) in lines.iter().enumerate() {
            paint::text(ui, rr.left() + side, rr.top() + 12.0 + 24.0 * i as f32, l, 20.0, tok::DIM);
        }
        return;
    };
    let meta = chat.manage.meta.get(room).cloned().flatten();
    // Who it is.
    let id = paint::row(ui, g.w, 61.0);
    let x = id.left() + side;
    paint::avatar(ui, media, &mut chat.out, pos2(x + 3.0, id.top() + 3.0), paint::Av::INFO, &r.room_id, &r.name, r.avatar_mxc.as_deref());
    let tx = x + 3.0 + 56.0 + 10.0;
    paint::bold(ui, tx, id.top() + 12.0 + 10.0, &paint::ellipsize(ui, &r.name, 20.0, w - 69.0), 20.0, tok::TEXT_BRIGHT);
    paint::text(ui, tx, id.top() + 34.0 + 8.0, &state::member_line(&r), 16.0, tok::MUTED);
    ui.add_space(gap);
    // The label (14 above, 5 below, the gap after).
    let label = |ui: &mut Ui, s: &str| {
        ui.add_space(14.0);
        let rr = paint::row(ui, g.w, 15.0);
        paint::group_label(ui, rr.left() + side + 3.0, rr.center().y, s, tok::DIM);
        ui.add_space(5.0 + gap);
    };
    label(ui, "DESCRIPTION");
    let (topic, dim) = match meta.as_ref().and_then(|m| m.topic.as_deref()) {
        Some(t) => (t.to_owned(), false),
        None if r.is_dm => ("No description \u{2014} a direct message rarely has one.".to_owned(), true),
        None => ("No description set.".to_owned(), true),
    };
    let lines = kit::wrap_words(ui.painter(), &topic, &paint::font(18.0), w - 28.0);
    let h = 4.0 + 20.0 + lines.len() as f32 * 27.0;
    let rr = paint::row(ui, g.w, h);
    let box_r = Rect::from_min_size(pos2(rr.left() + side, rr.top()), vec2(w, h));
    paint::boxed(ui, box_r, tok::DEEP_INSET, 9);
    for (i, l) in lines.iter().enumerate() {
        let (x, y, c) = (box_r.left() + 14.0, box_r.top() + 12.0 + 13.5 + 27.0 * i as f32, if dim { tok::DIM } else { tok::TEXT });
        if dim {
            paint::text_italic(ui, x, y, l, 18.0, c);
        } else {
            paint::text(ui, x, y, l, 18.0, c);
        }
    }
    ui.add_space(gap);
    label(ui, "PRIVACY");
    let (hicon, hhead, hdetail, hnotes) = crate::manage::history_fact(meta.as_ref(), r.encrypted);
    let enc = if r.encrypted {
        (
            "\u{1f512}",
            "End-to-end encrypted",
            "Only the people in this chat can read what is said here \u{2014} the homeserver keeps the messages, but not the keys.",
            Vec::new(),
        )
    } else {
        ("\u{1f513}", "Not encrypted", "Whoever runs the homeserver can read what is said here.", Vec::new())
    };
    let facts = [enc, (hicon, hhead, hdetail, hnotes)];
    for (i, (icon, head, detail, notes)) in facts.iter().enumerate() {
        if i > 0 {
            ui.add_space(8.0);
        }
        let mw = w - 4.0 - 24.0 - 25.0 - 10.0;
        let dl = kit::wrap_words(ui.painter(), detail, &paint::font(16.0), mw);
        let nl: Vec<Vec<String>> = notes.iter().map(|n| kit::wrap_words(ui.painter(), n, &paint::font(15.0), mw)).collect();
        let mut inner = 18.0 + 3.0 + dl.len() as f32 * 23.2;
        for l in &nl {
            inner += 3.0 + l.len() as f32 * 21.75;
        }
        let h = inner + 24.0;
        let rr = paint::row(ui, g.w, h);
        let fr = Rect::from_min_size(pos2(rr.left() + side, rr.top()), vec2(w, h));
        paint::raised(ui, fr, tok::RAISED, 9);
        paint::text(ui, fr.left() + 14.0, fr.top() + 12.0 + 13.0, icon, 20.0, tok::TEXT);
        let mx = fr.left() + 49.0;
        let mut y = fr.top() + 12.0;
        paint::bold(ui, mx, y + 9.0, head, 18.0, tok::TEXT);
        y += 18.0 + 3.0;
        for l in &dl {
            paint::text(ui, mx, y + 11.6, l, 16.0, tok::MUTED);
            y += 23.2;
        }
        for ls in &nl {
            y += 3.0;
            for l in ls {
                paint::text(ui, mx, y + 10.9, l, 15.0, tok::DIM);
                y += 21.75;
            }
        }
    }
}
