//! The views on top of a room: threads (MATRIX-82), pictures & files (MATRIX-85), about this chat
//! (MATRIX-86).

use bevy_egui::egui::{self, RichText, Sense, Ui, Vec2};
use pa_client_core::kit::{self, tok};
use pa_matrix::MatrixCommand;
use pa_matrix::model::RowKind;
use pa_matrix::model::attach::{FileContent, ImageContent};
use pa_matrix::text::fmt::{SystemClock, describe_file, fmt_relative};

use super::widgets::{self, badge, dim, group_label, muted};
use crate::media::{self, MediaStore, PicState};
use crate::state::{self, Chat, SaveRequest, now_ms};

/// The threads list of a room.
pub fn threads(ui: &mut Ui, chat: &mut Chat, room: &str) {
    if widgets::sub_head(ui, "\u{21b3} Threads", "Back") {
        chat.nav.back();
        return;
    }
    let (mut list, loading, error) = chat.threads.get(room).cloned().unwrap_or_default();
    list.sort_by(|a, b| (b.unread > 0).cmp(&(a.unread > 0)).then(b.last_ts.cmp(&a.last_ts)));
    if !error.is_empty() {
        widgets::error_line(ui, &format!("Couldn\u{2019}t load older threads \u{2014} {error}"));
    } else if loading && list.is_empty() {
        muted(ui, "Loading threads\u{2026}");
    } else if list.is_empty() {
        muted(
            ui,
            "No threads here yet. Pick \u{2026} on a message and \u{201c}Reply in thread\u{201d} to start one.",
        );
    }
    let clock = SystemClock::new();
    let now = now_ms();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("pa-mx-threads")
        .show(ui, |ui| {
            for t in &list {
                let resp = kit::list_row(ui, false, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            let head = if t.root_sender_name.is_empty() {
                                "Thread".to_owned()
                            } else {
                                format!("{}: {}", t.root_sender_name, t.root_preview)
                            };
                            widgets::one_line(ui, RichText::new(head).color(tok::TEXT_BRIGHT));
                            let mut line = state::list_count(t.count);
                            if !t.last_sender_name.is_empty() {
                                line.push_str(&format!(" \u{b7} {}: {}", t.last_sender_name, t.last_preview));
                            }
                            widgets::one_line(ui, RichText::new(line).size(12.0).color(tok::MUTED));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            badge(ui, t.unread, t.highlight > 0);
                            if t.last_ts > 0 {
                                dim(ui, &fmt_relative(t.last_ts as i64, now, &clock));
                            }
                        });
                    });
                });
                let tip = if t.participated {
                    "You are in this thread"
                } else {
                    "Open thread"
                };
                if resp.on_hover_text(tip).clicked() {
                    chat.open_thread(room, &t.root_id);
                }
            }
        });
}

/// Pictures and files of the loaded messages, newest first.
pub fn media_view(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, room: &str) {
    if widgets::sub_head(ui, "\u{1f5bc} Pictures & files", "Back") {
        chat.nav.back();
        return;
    }
    let mut pics: Vec<(ImageContent, String, u64)> = Vec::new();
    let mut files: Vec<(FileContent, String, u64)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let (loading, hit_start, error) =
        chat.timelines
            .iter()
            .filter(|(k, _)| k.room_id == room)
            .fold((false, false, String::new()), |acc, (k, t)| {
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
                if k.thread.is_none() {
                    (t.loading, t.hit_start, t.error.clone())
                } else {
                    acc
                }
            });
    pics.sort_by_key(|p| std::cmp::Reverse(p.2));
    files.sort_by_key(|f| std::cmp::Reverse(f.2));
    let clock = SystemClock::new();
    let now = now_ms();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("pa-mx-media")
        .show(ui, |ui| {
            if pics.is_empty() && files.is_empty() {
                muted(ui, "No pictures or files in the loaded messages yet.");
            }
            if !pics.is_empty() {
                group_label(ui, &format!("PICTURES ({})", pics.len()));
                let tile = 72.0;
                ui.horizontal_wrapped(|ui| {
                    for (c, who, ts) in &pics {
                        media.want_image(c, &mut chat.out);
                        let k = media::image_key(c);
                        let tip = format!(
                            "{} \u{b7} {who} \u{b7} {}",
                            c.body,
                            fmt_relative(*ts as i64, now, &clock)
                        );
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(tile), Sense::click());
                        match media.pic(&k) {
                            Some(PicState::Ready(p)) => {
                                let s = Vec2::new(p.size[0] as f32, p.size[1] as f32);
                                let f = (tile / s.x).max(tile / s.y);
                                let shown = s * f;
                                let uv = egui::Rect::from_center_size(
                                    egui::pos2(0.5, 0.5),
                                    Vec2::new(tile / shown.x, tile / shown.y),
                                );
                                ui.painter().image(p.tex.id(), rect, uv, egui::Color32::WHITE);
                                if resp.clicked() {
                                    chat.lightbox = Some((k.clone(), c.body.clone()));
                                }
                            }
                            Some(PicState::Failed(e)) => {
                                let e = e.clone();
                                ui.painter().rect_filled(rect, 4.0, tok::DANGER.gamma_multiply(0.5));
                                if resp.clicked() {
                                    media.retry(&k);
                                }
                                resp.clone().on_hover_text(e);
                            }
                            _ => {
                                ui.painter().rect_filled(
                                    rect,
                                    4.0,
                                    tok::INSET.gamma_multiply(widgets::pulse_alpha(chat.now)),
                                );
                                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                            }
                        }
                        resp.on_hover_text(tip);
                    }
                });
            }
            if !files.is_empty() {
                group_label(ui, &format!("FILES ({})", files.len()));
                for (f, who, ts) in &files {
                    let k = media::file_key(f);
                    let busy = media.downloading.contains(&k);
                    let sub = match media.file_errors.get(&k) {
                        Some(e) => format!("{e} \u{2014} click to retry"),
                        None if busy => "Downloading\u{2026}".to_owned(),
                        None => describe_file(f),
                    };
                    let resp = kit::list_row(ui, false, |ui| {
                        widgets::one_line(
                            ui,
                            RichText::new(format!("\u{1f4ce} {}", f.body)).color(tok::TEXT_BRIGHT),
                        );
                        widgets::one_line(ui, RichText::new(sub).size(11.0).color(tok::DIM));
                    });
                    let tip = format!(
                        "{} \u{b7} {who} \u{b7} {}",
                        f.body,
                        fmt_relative(*ts as i64, now, &clock)
                    );
                    if resp.on_hover_text(tip).clicked() && !busy {
                        media.file_errors.remove(&k);
                        media.downloading.insert(k.clone());
                        chat.saves.push(SaveRequest {
                            key: format!("save:{k}"),
                            name: pa_matrix::model::attach::sanitize_filename(&f.body, "file"),
                        });
                        chat.send(MatrixCommand::FetchFile {
                            key: format!("save:{k}"),
                            content: f.clone(),
                        });
                    }
                }
            }
            ui.add_space(6.0);
            if !hit_start {
                let label = if loading {
                    "Loading\u{2026}"
                } else {
                    "Load older messages"
                };
                if widgets::button(ui, label, kit::Tone::Plain, !loading).clicked() {
                    let key = pa_matrix::RoomKey::room(room);
                    if let Some(t) = chat.timelines.get_mut(&key) {
                        t.loading = true;
                    }
                    chat.send(MatrixCommand::Paginate(key));
                }
            }
            if !error.is_empty() {
                widgets::error_line(ui, &error);
            } else if hit_start {
                dim(ui, "That covers this whole conversation.");
            } else {
                dim(
                    ui,
                    "Showing what this session has loaded \u{2014} older messages may hold more.",
                );
            }
        });
}

/// About this chat (MATRIX-86): what the room list knows (name, members, encryption) plus the topic
/// and history visibility the service reads from the room's state.
pub fn info(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, room: &str) {
    if widgets::sub_head(ui, "\u{2139}\u{fe0f} About this chat", "Back") {
        chat.nav.back();
        return;
    }
    let Some(r) = chat.row(room).cloned() else {
        muted(
            ui,
            "This chat isn't loaded on this device, so its settings can't be shown.",
        );
        return;
    };
    ui.horizontal(|ui| {
        widgets::avatar(
            ui,
            media,
            &mut chat.out,
            &r.room_id,
            &r.name,
            r.avatar_mxc.as_deref(),
            48.0,
            Sense::hover(),
        );
        ui.vertical(|ui| {
            ui.label(RichText::new(&r.name).size(16.0).color(tok::TEXT_BRIGHT));
            muted(ui, &state::member_line(&r));
        });
    });
    let meta = chat.manage.meta.get(room).cloned().flatten();
    group_label(ui, "DESCRIPTION");
    match meta.as_ref().and_then(|m| m.topic.as_deref()) {
        Some(t) => {
            ui.label(RichText::new(t).color(tok::TEXT_BRIGHT));
        }
        None if r.is_dm => muted(ui, "No description \u{2014} a direct message rarely has one."),
        None => muted(ui, "No description set."),
    }
    group_label(ui, "PRIVACY");
    if r.encrypted {
        ui.label(RichText::new("\u{1f512} End-to-end encrypted").color(tok::TEXT_BRIGHT));
        muted(
            ui,
            "Only the people in this chat can read what is said here \u{2014} the homeserver keeps the messages, but not the keys.",
        );
    } else {
        ui.label(RichText::new("\u{1f513} Not encrypted").color(tok::TEXT_BRIGHT));
        muted(ui, "Whoever runs the homeserver can read what is said here.");
    }
    ui.add_space(4.0);
    let (icon, head, detail, notes) = crate::manage::history_fact(meta.as_ref(), r.encrypted);
    ui.label(RichText::new(format!("{icon} {head}")).color(tok::TEXT_BRIGHT));
    muted(ui, detail);
    for n in notes {
        dim(ui, n);
    }
    ui.add_space(4.0);
    dim(ui, &r.room_id);
}
