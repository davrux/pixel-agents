//! The room view (MATRIX-46..66, 75..81): header, rail, timeline, typing strip, upload status and
//! composer.

use bevy_egui::egui::{self, Align, Color32, CornerRadius, Key, Modifiers, RichText, Sense, Stroke, Ui, Vec2};
use pa_client_core::kit::{self, tok};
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

use super::widgets::{self, dim, muted};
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

/// Draws the room view for the open timeline.
pub fn room(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, compact: bool, app_visible: bool) {
    let Some(key) = chat.open_key.clone() else { return };
    let Some(row) = chat.row(&key.room_id).cloned() else {
        // Not (or no longer) in the list: the id stands in until the next rooms signal.
        header_bare(ui, chat, &key);
        timeline_column(ui, chat, media, &key, compact, app_visible);
        return;
    };
    header(ui, chat, media, &key, &row);
    // Room notices (MATRIX-34).
    if row.encrypted {
        if chat.newly_encrypted.contains(&row.room_id) {
            widgets::notice(ui, st::ROOM_NOW_ENCRYPTED, false);
        } else if chat.crypto == CryptoState::Locked {
            if widgets::notice(ui, &format!("{} Unlock", st::UNLOCK_TO_READ_OLDER), true)
                .interact(Sense::click())
                .clicked()
            {
                chat.enc.focus_unlock = true;
                chat.nav.show_root_view(View::Encryption);
            }
        } else if chat.crypto == CryptoState::Unavailable {
            widgets::notice(ui, st::ENCRYPTION_UNAVAILABLE_NOTICE, true);
        }
    }
    let rail = key.thread.is_none() && {
        let squares = state::rail_rooms(&chat.rooms, Some(&key.room_id)).len();
        let invites = chat.rooms.iter().filter(|r| r.is_invite).count();
        squares >= 2 || invites > 0
    };
    if rail {
        egui::Panel::left(egui::Id::new("pa-mx-rail"))
            .resizable(false)
            .exact_size(if compact { 40.0 } else { 46.0 })
            .frame(
                egui::Frame::new()
                    .fill(tok::DEEP_INSET)
                    .inner_margin(egui::Margin::same(4)),
            )
            .show(ui, |ui| draw_rail(ui, chat, media, &key.room_id));
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(4, 0)))
        .show(ui, |ui| timeline_column(ui, chat, media, &key, compact, app_visible));
}

fn header_bare(ui: &mut Ui, chat: &mut Chat, key: &RoomKey) {
    ui.horizontal(|ui| {
        if widgets::back_button(ui, "Back") {
            chat.nav.back();
        }
        widgets::one_line(ui, RichText::new(&key.room_id).color(tok::TEXT_BRIGHT));
    });
    widgets::separator(ui);
}

fn header(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, key: &RoomKey, row: &pa_matrix::model::RoomRowVm) {
    let in_thread = key.thread.is_some();
    ui.horizontal(|ui| {
        if widgets::back_button(ui, "Back") {
            chat.nav.back();
        }
        if !in_thread {
            let r = widgets::avatar(
                ui,
                media,
                &mut chat.out,
                &row.room_id,
                &row.name,
                row.avatar_mxc.as_deref(),
                26.0,
                if row.avatar_mxc.is_some() {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            if let Some(mxc) = &row.avatar_mxc
                && r.on_hover_text("View this chat\u{2019}s picture").clicked()
            {
                let k = media.want_full(mxc, &mut chat.out);
                chat.lightbox = Some((k, format!("{}.png", row.name)));
            }
        } else {
            ui.label(RichText::new("\u{21b3}").size(15.0))
                .on_hover_text("You are in a thread");
        }
        let title_tip = if in_thread {
            format!("Thread in {}", row.name)
        } else {
            row.name.clone()
        };
        let avail = ui.available_width();
        let buttons_w = if in_thread { 30.0 } else { 150.0 };
        ui.allocate_ui_with_layout(
            Vec2::new((avail - buttons_w).max(40.0), 24.0),
            egui::Layout::left_to_right(Align::Center),
            |ui| {
                widgets::one_line(ui, RichText::new(&row.name).size(15.0).strong().color(tok::TEXT_BRIGHT))
                    .on_hover_text(title_tip);
                if row.encrypted {
                    let c = if chat.crypto.lock_is_warning() {
                        tok::WARN
                    } else {
                        tok::DIM
                    };
                    ui.label(RichText::new("\u{1f512}").size(12.0).color(c))
                        .on_hover_text(chat.crypto.lock_title());
                }
            },
        );
        if in_thread {
            return;
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, "\u{2139}\u{fe0f}", "About this chat", false).clicked() {
                chat.open_info(&row.room_id);
            }
            let members = ui
                .add(
                    egui::Button::new(RichText::new(format!("\u{1f465} {}", row.joined_count)).size(13.0))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE),
                )
                .on_hover_text(format!("Members \u{2014} {}", state::member_line(row)));
            if members.clicked() {
                chat.open_members(&row.room_id);
            }
            if widgets::icon_button(ui, "\u{1f5bc}", "Pictures & files shared in this chat", false).clicked() {
                chat.nav.push_room_view(View::Media, &row.room_id);
            }
            let unread: u32 = chat
                .threads
                .get(&row.room_id)
                .map(|t| t.0.iter().filter(|x| x.unread > 0).count() as u32)
                .unwrap_or(0);
            let tip = if unread > 0 {
                format!("Threads in this chat \u{2014} {unread} unread")
            } else {
                "Threads in this chat".to_owned()
            };
            if widgets::icon_button(ui, "\u{21b3}", &tip, unread > 0).clicked() {
                chat.nav.push_room_view(View::Threads, &row.room_id);
                chat.load_threads(&row.room_id);
            }
        });
    });
    widgets::separator(ui);
}

fn draw_rail(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, open: &str) {
    let rows = chat.rooms.clone();
    let invites = rows.iter().filter(|r| r.is_invite).count();
    egui::ScrollArea::vertical()
        .id_salt("pa-mx-rail-scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            if invites > 0 {
                let n = if invites > 9 {
                    "9+".to_owned()
                } else {
                    invites.to_string()
                };
                let tip = if invites == 1 {
                    "1 invitation \u{2014} show".to_owned()
                } else {
                    format!("{invites} invitations \u{2014} show")
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new(format!("\u{2709}\u{fe0f}{n}")).size(12.0))
                            .min_size(Vec2::splat(34.0)),
                    )
                    .on_hover_text(tip)
                    .clicked()
                {
                    chat.nav.go_root();
                }
            }
            for r in state::rail_rooms(&rows, Some(open)) {
                let here = r.room_id == open;
                let resp = widgets::avatar(
                    ui,
                    media,
                    &mut chat.out,
                    &r.room_id,
                    &r.name,
                    r.avatar_mxc.as_deref(),
                    34.0,
                    Sense::click(),
                );
                if here {
                    ui.painter().rect_stroke(
                        resp.rect.expand(1.5),
                        CornerRadius::same(5),
                        Stroke::new(2.0, tok::TEXT_BRIGHT),
                        egui::StrokeKind::Outside,
                    );
                    if chat.pin_bottom {
                        resp.scroll_to_me(None);
                    }
                }
                if r.unread > 0 {
                    let c = if r.highlight > 0 { tok::PRIMARY } else { tok::LIVE };
                    ui.painter()
                        .circle_filled(resp.rect.right_top() + Vec2::new(-3.0, 3.0), 4.0, c);
                }
                let tip = if r.unread > 0 {
                    format!("{} \u{2014} {} unread", r.name, r.unread)
                } else {
                    r.name.clone()
                };
                if resp.on_hover_text(tip).clicked() && !here {
                    chat.open_room(&r.room_id);
                }
            }
        });
}

fn timeline_column(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    key: &RoomKey,
    compact: bool,
    app_visible: bool,
) {
    egui::Panel::bottom(egui::Id::new("pa-mx-composer"))
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 4)))
        .show(ui, |ui| bottom(ui, chat, media, key));
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        let Some(tl) = chat.timelines.remove(key) else { return };
        let mut tl = tl;
        let acts = timeline(ui, chat, media, key, &mut tl, compact, app_visible);
        chat.timelines.insert(key.clone(), tl);
        apply_acts(ui, chat, media, key, acts);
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

#[allow(clippy::too_many_arguments)]
fn timeline(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    key: &RoomKey,
    tl: &mut Timeline,
    compact: bool,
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
    let mut sa = egui::ScrollArea::vertical()
        .id_salt(scroll_id)
        .auto_shrink([false, false])
        .stick_to_bottom(true);
    if chat.pin_bottom {
        sa = sa.vertical_scroll_offset(f32::MAX / 4.0);
        chat.pin_bottom = false;
    }
    let menu_row = match &chat.popover {
        Some(Popover::Menu { row, .. }) => Some(row.clone()),
        _ => None,
    };
    let jump = chat.jump.clone();
    let composer_usable = chat.composer_usable();
    let max_pic_w = if compact { f32::INFINITY } else { 18.0 * tok::REM };
    let out = sa.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let rows = &tl.rows[layout.first_row..layout.first_row + layout.rows];
        for item in &layout.items {
            match item {
                Item::Top => {
                    ui.vertical_centered(|ui| match &top {
                        TopState::More => {
                            if widgets::link(ui, tt::LOAD_EARLIER).clicked() {
                                tl.loading = true;
                                chat.out.push(MatrixCommand::Paginate(key.clone()));
                            }
                        }
                        TopState::Loading => dim(ui, "Loading\u{2026}"),
                        TopState::Start(t) => dim(ui, t),
                        TopState::Error(e) => {
                            ui.horizontal_wrapped(|ui| {
                                widgets::error_line(ui, &format!("Could not load messages. {e}"));
                                if widgets::link(ui, "Retry").clicked() {
                                    tl.error.clear();
                                    tl.loading = true;
                                    chat.out.push(MatrixCommand::Paginate(key.clone()));
                                }
                            });
                        }
                    });
                }
                Item::Notice => {}
                Item::Day(d) => {
                    ui.add_space(4.0);
                    ui.vertical_centered(|ui| dim(ui, d));
                }
                Item::Header(i) => {
                    let r = &rows[*i];
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let mxc = tl
                            .readers
                            .values()
                            .flatten()
                            .find(|x| x.user_id == r.sender)
                            .and_then(|x| x.avatar_mxc.clone());
                        let av = widgets::avatar(
                            ui,
                            media,
                            &mut chat.out,
                            &r.sender,
                            &r.sender_name,
                            mxc.as_deref(),
                            24.0,
                            Sense::click(),
                        );
                        let name = ui.add(
                            egui::Label::new(RichText::new(&r.sender_name).strong().color(tok::TEXT_BRIGHT))
                                .truncate()
                                .sense(Sense::click()),
                        );
                        if av.clicked() || name.clicked() {
                            let at = name.rect.left_bottom();
                            acts.push(Act::User(r.sender.clone(), [at.x, at.y]));
                        }
                        name.on_hover_text(&r.sender);
                        let full = full_time(r.ts as i64, &clock);
                        ui.label(
                            RichText::new(fmt_relative(r.ts as i64, now, &clock))
                                .size(11.0)
                                .color(tok::DIM),
                        )
                        .on_hover_text(full);
                    });
                }
                Item::Row(i) => {
                    let r = &rows[*i];
                    let flash = jump.as_ref().filter(|(k, _)| *k == r.key()).map(|(_, t)| *t);
                    let menu_open = menu_row.as_deref() == Some(r.key().as_str());
                    let sent_check = layout.sent_check.as_deref() == r.event_id.as_deref() && r.event_id.is_some();
                    draw_row(
                        ui,
                        chat,
                        media,
                        tl,
                        r,
                        RowOpts {
                            now,
                            sent_check,
                            menu_open,
                            flash,
                            composer_usable,
                            max_pic_w,
                            in_thread,
                        },
                        &mut acts,
                    );
                }
                Item::Empty => {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        muted(
                            ui,
                            if in_thread {
                                items::EMPTY_THREAD
                            } else {
                                items::EMPTY_ROOM
                            },
                        )
                    });
                }
            }
        }
        ui.add_space(4.0);
    });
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
    ui.ctx()
        .data_mut(|d| d.insert_temp(scroll_id.with("prev"), (offset, content_h)));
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
    now: i64,
    sent_check: bool,
    menu_open: bool,
    flash: Option<f64>,
    composer_usable: bool,
    max_pic_w: f32,
    in_thread: bool,
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    tl: &Timeline,
    r: &EventVm,
    o: RowOpts,
    acts: &mut Vec<Act>,
) {
    let view = classify(r);
    let actions = message_actions_for(r, o.composer_usable);
    let dimmed = r.echo == SendState::Sending;
    let flash_alpha = o
        .flash
        .map(|t| (1.0 - (chat.now - t) / FLASH_SECS).clamp(0.0, 1.0) as f32);
    let fill = match flash_alpha {
        Some(a) => Color32::from_rgba_unmultiplied(231, 218, 0, (0.22 * a * 255.0) as u8),
        None => Color32::TRANSPARENT,
    };
    let frame = egui::Frame::new().fill(fill).inner_margin(egui::Margin {
        left: 30,
        right: 2,
        top: 1,
        bottom: 1,
    });
    let resp = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        if dimmed {
            ui.multiply_opacity(0.6);
        }
        // The quote (MATRIX-61); a deleted row draws none.
        if let Some(q) = r.reply.as_ref().filter(|_| !r.redacted) {
            let (who, what, tip) = if q.missing {
                (
                    tt::QUOTE_MISSING_WHO.to_owned(),
                    tt::QUOTE_MISSING_WHAT.to_owned(),
                    tt::QUOTE_MISSING_TIP.to_owned(),
                )
            } else {
                let tip = if q.text.is_empty() {
                    format!("In reply to {}", q.sender_name)
                } else {
                    format!("In reply to {}: {}", q.sender_name, q.text)
                };
                (q.sender_name.clone(), q.text.clone(), tip)
            };
            let qr = egui::Frame::new()
                .fill(tok::INSET)
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(who).size(12.0).strong().color(tok::MUTED));
                        widgets::one_line(ui, RichText::new(what).size(12.0).color(tok::DIM));
                    });
                })
                .response
                .interact(Sense::click())
                .on_hover_text(tip);
            if qr.clicked() {
                acts.push(Act::Jump(q.event_id.clone()));
            }
        }
        ui.horizontal(|ui| {
            let body_w = (ui.available_width() - 56.0).max(60.0);
            ui.allocate_ui_with_layout(Vec2::new(body_w, 0.0), egui::Layout::top_down(Align::Min), |ui| {
                body(
                    ui,
                    chat,
                    media,
                    r,
                    &view.body,
                    view.notice,
                    view.emote,
                    o.max_pic_w,
                    acts,
                );
                if shows_edited(r, &view) {
                    dim(ui, "(edited)");
                }
                if let SendState::Failed(why) = &r.echo {
                    ui.horizontal(|ui| {
                        widgets::error_line(ui, "Failed \u{2014}");
                        if widgets::link(ui, "Retry").on_hover_text(why).clicked()
                            && let Some(t) = &r.txn_id
                        {
                            acts.push(Act::Retry(t.clone()));
                        }
                    });
                }
            });
            // The gutter: readers, else the check (MATRIX-52).
            ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                let readers = r
                    .event_id
                    .as_ref()
                    .and_then(|id| tl.readers.get(id))
                    .filter(|v| !v.is_empty());
                if let Some(rs) = readers {
                    let names: Vec<&str> = rs.iter().map(|x| x.display_name.as_str()).collect();
                    let extra = rs.len().saturating_sub(items::MAX_RECEIPT_AVATARS);
                    let g = ui.horizontal(|ui| {
                        if extra > 0 {
                            let rest: Vec<&str> = names[items::MAX_RECEIPT_AVATARS..].to_vec();
                            ui.label(RichText::new(format!("+{extra}")).size(10.0).color(tok::DIM))
                                .on_hover_text(rest.join("\n"));
                        }
                        for x in rs.iter().take(items::MAX_RECEIPT_AVATARS).rev() {
                            widgets::avatar(
                                ui,
                                media,
                                &mut chat.out,
                                &x.user_id,
                                &x.display_name,
                                x.avatar_mxc.as_deref(),
                                12.0,
                                Sense::hover(),
                            )
                            .on_hover_text(&x.display_name);
                        }
                    });
                    g.response.on_hover_text(format!("Read by {}", names.join(", ")));
                } else if o.sent_check {
                    ui.label(RichText::new("\u{2713}").size(11.0).color(tok::DIM))
                        .on_hover_text("Sent");
                }
            });
        });
        // Reactions (MATRIX-63).
        if !r.reactions.is_empty() && !r.redacted {
            ui.horizontal_wrapped(|ui| {
                for re in &r.reactions {
                    let label = format!("{} {}", reaction_label(&re.key), re.count);
                    let fill = if re.mine { tok::PRIMARY } else { tok::RAISED };
                    let mut b = egui::Button::new(RichText::new(label).size(12.0))
                        .fill(fill)
                        .stroke(Stroke::new(1.0, tok::BORDER))
                        .corner_radius(CornerRadius::same(8));
                    if re.pending {
                        b = b.fill(fill.gamma_multiply(0.6));
                    }
                    let tip = format!("{} reacted with {}", re.sender_names.join(", "), re.key);
                    if ui.add(b).on_hover_text(tip).clicked() && actions.react {
                        acts.push(Act::React(r.key(), re.key.clone()));
                    }
                }
            });
        }
        // Thread summary (MATRIX-79).
        if let Some(t) = r.thread.as_ref().filter(|_| !r.redacted && !o.in_thread) {
            let mut s = format!("\u{21b3} {}", state::summary_count(t.count));
            if !t.last_sender_name.is_empty() {
                s.push_str(&format!("  {}: {}", t.last_sender_name, t.last_preview));
            }
            let tip = if t.unread > 0 {
                format!("Open thread \u{2014} {} unread", t.unread)
            } else if t.participated {
                "Open thread \u{2014} you are in it".to_owned()
            } else {
                "Open thread".to_owned()
            };
            let color = if t.highlight > 0 {
                tok::PRIMARY_TOP
            } else if t.unread > 0 {
                tok::TEXT_BRIGHT
            } else {
                tok::LINK
            };
            let b = ui.add(
                egui::Button::new(RichText::new(s).size(12.0).color(color))
                    .fill(tok::INSET)
                    .stroke(Stroke::new(1.0, tok::BORDER))
                    .truncate(),
            );
            if b.on_hover_text(tip).clicked()
                && let Some(id) = &r.event_id
            {
                acts.push(Act::Thread(id.clone()));
            }
        }
    });
    let row_rect = resp.response.rect;
    if o.flash.is_some() && chat.now - o.flash.unwrap_or(0.0) < 0.05 {
        resp.response.scroll_to_me(Some(Align::Center));
    }
    // The `⋯` button on hover (MATRIX-66).
    let hovered = ui.rect_contains_pointer(row_rect);
    if actions.any && (hovered || o.menu_open) {
        let at = egui::pos2(row_rect.right() - 22.0, row_rect.top());
        let b = ui.put(
            egui::Rect::from_min_size(at, Vec2::new(20.0, 16.0)),
            egui::Button::new(RichText::new("\u{2026}").size(13.0))
                .fill(tok::RAISED)
                .small(),
        );
        let at = [b.rect.right(), b.rect.bottom()];
        if b.on_hover_text("Message actions").clicked() {
            acts.push(Act::Menu(r.key(), at));
        }
    }
    if let RowBody::Failure { code, .. } = &view.body {
        resp.response.on_hover_text(code);
    }
    let _ = o.now;
}

#[allow(clippy::too_many_arguments)]
fn body(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    r: &EventVm,
    b: &RowBody,
    notice: bool,
    emote: bool,
    max_pic_w: f32,
    acts: &mut Vec<Act>,
) {
    let base = if notice { tok::MUTED } else { tok::TEXT };
    match b {
        RowBody::Deleted => {
            ui.label(RichText::new(items::DELETED_TEXT).italics().color(tok::DIM));
        }
        RowBody::Decrypting => {
            ui.label(RichText::new(items::DECRYPTING_TEXT).color(tok::DIM));
        }
        RowBody::Failure { text, action, .. } => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(text).color(tok::DIM));
                if let Some(a) = action {
                    let label = match a {
                        UtdAction::Unlock => "Unlock",
                        UtdAction::Verify => "Verify",
                    };
                    if widgets::link(ui, label).clicked() {
                        acts.push(Act::Unlock);
                    }
                }
            });
        }
        RowBody::Picture(c) => picture(ui, chat, media, c, max_pic_w, acts),
        RowBody::File(f) => {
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
            let resp = egui::Frame::new()
                .fill(tok::INSET)
                .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    widgets::one_line(ui, RichText::new(format!("{glyph} {}", f.body)).color(tok::TEXT_BRIGHT));
                    widgets::one_line(ui, RichText::new(sub).size(11.0).color(tok::DIM));
                })
                .response
                .interact(Sense::click())
                .on_hover_text(tip);
            if resp.clicked() && !downloading {
                acts.push(Act::Save((**f).clone()));
            }
        }
        RowBody::NoAddress(t) => {
            ui.label(RichText::new(t).color(base));
        }
        RowBody::Rich(rendered) => {
            for blk in &rendered.blocks {
                match blk {
                    Block::Text(t) => rich(ui, t, base, emote, acts),
                    Block::Code { text, .. } => {
                        let resp = egui::Frame::new()
                            .fill(tok::DEEP_INSET)
                            .stroke(Stroke::new(1.0, tok::BORDER))
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(RichText::new(text.trim_end_matches('\n')).monospace().size(13.0))
                                        .wrap(),
                                );
                            });
                        if ui.rect_contains_pointer(resp.response.rect) {
                            let at = resp.response.rect.right_top() + Vec2::new(-24.0, 2.0);
                            let b = ui.put(
                                egui::Rect::from_min_size(at, Vec2::splat(20.0)),
                                egui::Button::new("\u{1f4cb}").small(),
                            );
                            if b.on_hover_text("Copy").clicked() {
                                let t = text.strip_suffix('\n').unwrap_or(text).to_owned();
                                acts.push(Act::Copy(t));
                            }
                        }
                    }
                }
            }
            if rendered.truncated {
                dim(ui, TRUNCATED_NOTE);
            }
        }
        RowBody::Plain(t) => rich(ui, t, base, emote, acts),
    }
    let _ = r;
}

/// Running text with links and mentions; a matrix.to user link opens the user card (MATRIX-60,
/// 69). No bidi: egui lays every run out left to right.
fn rich(ui: &mut Ui, t: &Rich, base: Color32, emote: bool, acts: &mut Vec<Act>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if emote {
            ui.label(RichText::new("* ").color(base));
        }
        for s in &t.spans {
            let mut rt = RichText::new(&s.text).color(match s.style.color {
                Some([r, g, b, _]) => Color32::from_rgb(r, g, b),
                None => base,
            });
            if s.style.bold {
                rt = rt.strong();
            }
            if s.style.italic {
                rt = rt.italics();
            }
            if s.style.code {
                rt = rt.code();
            }
            if s.style.strike {
                rt = rt.strikethrough();
            }
            let href = s
                .style
                .mention
                .as_ref()
                .map(|u| mentions::mention_href(u))
                .or_else(|| s.style.link.clone());
            match href {
                Some(h) => {
                    let resp = ui.add(egui::Label::new(rt.color(tok::LINK).underline()).sense(Sense::click()));
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&h);
                    if resp.clicked() {
                        match user_id_from_permalink(&h) {
                            Some(u) => {
                                let at = resp.rect.left_bottom();
                                acts.push(Act::User(u, [at.x, at.y]));
                            }
                            None => acts.push(Act::Url(h)),
                        }
                    }
                }
                None => {
                    ui.label(rt);
                }
            }
        }
    });
}

fn picture(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    c: &pa_matrix::model::attach::ImageContent,
    max_w: f32,
    acts: &mut Vec<Act>,
) {
    media.want_image(c, &mut chat.out);
    let k = media::image_key(c);
    let avail = ui.available_width().min(max_w);
    let size_for = |w: f32, h: f32| {
        let width = w.min(avail).max(16.0);
        Vec2::new(width, (width * h / w.max(1.0)).min(24.0 * tok::REM))
    };
    let reserved = match (c.w, c.h) {
        (Some(w), Some(h)) => size_for(w as f32, h as f32),
        _ => Vec2::splat((8.0 * tok::REM).min(avail)),
    };
    match media.pic(&k) {
        Some(PicState::Ready(p)) => {
            let (tex, next) = p.frame_at(chat.now);
            let size = size_for(p.size[0] as f32, p.size[1] as f32);
            let resp = ui
                .add(
                    egui::Image::new((tex.id(), size))
                        .sense(Sense::click())
                        .corner_radius(4.0),
                )
                .on_hover_text(&c.body)
                .on_hover_cursor(egui::CursorIcon::ZoomIn);
            if let Some(n) = next {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(n.max(0.016)));
            }
            if resp.clicked() {
                acts.push(Act::Lightbox(k, c.body.clone()));
            }
        }
        Some(PicState::Failed(e)) => {
            let text = if e.contains("format") || e.contains("could not be read") {
                format!("\u{1f4ce} {} \u{2014} {}", c.body, tt::PICTURE_UNDISPLAYABLE)
            } else {
                format!("\u{1f4ce} {} \u{2014} {e} (click to retry)", c.body)
            };
            if ui
                .add(egui::Label::new(RichText::new(text).color(tok::DIM)).sense(Sense::click()))
                .clicked()
            {
                acts.push(Act::RetryPic(k));
            }
        }
        _ => {
            let (rect, _) = ui.allocate_exact_size(reserved, Sense::hover());
            let a = widgets::pulse_alpha(chat.now);
            ui.painter().rect_filled(rect, 4.0, tok::INSET.gamma_multiply(a));
            ui.painter().text(
                rect.left_bottom() + Vec2::new(6.0, -6.0),
                egui::Align2::LEFT_BOTTOM,
                format!("\u{1f4ce} {}", c.body),
                egui::FontId::proportional(12.0),
                tok::DIM,
            );
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
}

/// Typing strip, upload status, reply/edit bar, composer.
fn bottom(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, key: &RoomKey) {
    if let Some(line) = chat.timelines.get(key).and_then(|t| typing_line(&t.typing)) {
        dim(ui, &line);
    }
    if let Some(u) = chat.upload.as_ref().filter(|u| u.key == *key) {
        let line = if u.percent > 0 {
            format!("Sending {}\u{2026} {}%", u.name, u.percent)
        } else {
            format!("Sending {}\u{2026}", u.name)
        };
        dim(ui, &line);
    }
    if let Some((k, e)) = &chat.upload_error
        && k == key
    {
        widgets::error_line(ui, e);
    }
    if !chat.composer_usable() {
        widgets::notice(ui, st::ENCRYPTION_UNAVAILABLE_COMPOSER, true);
        return;
    }
    // Reply / edit bar (MATRIX-56).
    match chat.composer.mode.clone() {
        ComposerMode::Plain => {}
        ComposerMode::Reply { name, body, .. } => {
            ui.horizontal(|ui| {
                if widgets::icon_button(ui, "\u{2715}", "Cancel", false).clicked() {
                    chat.cancel_mode();
                }
                widgets::one_line(
                    ui,
                    RichText::new(format!("\u{21a9} Replying to {name}  {body}"))
                        .size(12.0)
                        .color(tok::MUTED),
                );
            });
        }
        ComposerMode::Edit { .. } => {
            ui.horizontal(|ui| {
                if widgets::icon_button(ui, "\u{2715}", "Cancel", false).clicked() {
                    chat.cancel_mode();
                }
                ui.label(RichText::new(tt::EDITING_TITLE).size(12.0).color(tok::MUTED));
                dim(ui, tt::EDITING_HINT);
            });
        }
    }
    composer(ui, chat, media, key);
}

/// The message box's widget id (a paste checks whether it has the focus).
pub fn composer_id() -> egui::Id {
    egui::Id::new("pa-mx-composer-text")
}

fn composer(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, key: &RoomKey) {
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
        egui::Frame::new()
            .fill(tok::RAISED)
            .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
            .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                for (i, s) in suggestions.iter().enumerate() {
                    let resp = kit::list_row(ui, i == at, |ui| {
                        ui.horizontal(|ui| {
                            widgets::avatar(
                                ui,
                                media,
                                &mut chat.out,
                                &s.user_id,
                                &s.name,
                                s.avatar_mxc.as_deref(),
                                18.0,
                                Sense::hover(),
                            );
                            ui.label(RichText::new(&s.name).color(tok::TEXT_BRIGHT));
                            dim(ui, &s.user_id);
                        });
                    });
                    if resp.hovered() {
                        chat.composer.mention_pick = Some(s.user_id.clone());
                    }
                    if resp.clicked() {
                        pick = Some(s.clone());
                    }
                }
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
    ui.horizontal(|ui| {
        let buttons_w = 3.0 * 30.0;
        let w = (ui.available_width() - buttons_w).max(60.0);
        let edit = egui::TextEdit::multiline(&mut chat.composer.text)
            .id(id)
            .desired_rows(1)
            .desired_width(w)
            .hint_text(RichText::new("Message").color(tok::DIM))
            .background_color(tok::DEEP_INSET)
            .margin(egui::Margin::symmetric(8, 6));
        let resp = egui::ScrollArea::vertical()
            .id_salt("pa-mx-composer-scroll")
            .max_height(5.0 * 20.0)
            .max_width(w)
            .show(ui, |ui| ui.add(edit))
            .inner;
        if std::mem::take(&mut chat.composer.focus) {
            resp.request_focus();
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
        ui.vertical(|ui| {
            let editing = matches!(chat.composer.mode, ComposerMode::Edit { .. });
            let (glyph, tip) = if editing {
                ("\u{2713}", "Save the edit")
            } else {
                ("\u{27a4}", "Send")
            };
            if widgets::icon_button(ui, glyph, tip, true).clicked() {
                submit = true;
            }
        });
        ui.vertical(|ui| {
            let e = widgets::icon_button(ui, "\u{1f60a}", "Emoji", false);
            if e.clicked() {
                chat.popover = match chat.popover {
                    Some(Popover::Emoji { react_to: None, .. }) => None,
                    _ => Some(Popover::Emoji {
                        react_to: None,
                        at: [e.rect.right(), e.rect.top()],
                    }),
                };
            }
            let busy = chat.upload.is_some();
            let a = ui
                .add_enabled_ui(!busy, |ui| {
                    widgets::icon_button(ui, "\u{1f4ce}", "Attach a file", false)
                })
                .inner;
            if a.clicked() {
                chat.fx.push(Fx::Pick(PickFor::Attachment(key.clone())));
            }
        });
    });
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
