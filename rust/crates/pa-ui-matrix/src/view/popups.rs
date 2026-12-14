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
        Popover::Emoji { at, .. } => (*at, "pa-mx-emoji"),
        Popover::User { at, .. } => (*at, "pa-mx-user"),
    };
    let anchor = egui::pos2(at[0], at[1]);
    let width = match &p {
        Popover::Emoji { .. } => 8.0 * 30.0 + 24.0,
        _ => 210.0,
    };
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
                    Popover::Emoji { react_to, .. } => close = picker(ui, chat, recents, react_to.as_deref()),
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

fn picker(ui: &mut egui::Ui, chat: &mut Chat, recents: &mut Recents, react_to: Option<&str>) -> bool {
    let qid = egui::Id::new("pa-mx-emoji-q");
    let mut q: String = ui.ctx().data(|d| d.get_temp(qid)).unwrap_or_default();
    let field = ui.add(
        egui::TextEdit::singleline(&mut q)
            .hint_text("Search \u{2014} or paste any emoji")
            .char_limit(64)
            .desired_width(f32::INFINITY),
    );
    if !ui.ctx().memory(|m| m.focused().is_some()) {
        field.request_focus();
    }
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let mut picked: Option<String> = None;
    if enter {
        picked = emoji::enter_pick(&q, &recents.0);
    }
    egui::ScrollArea::vertical()
        .max_height(260.0)
        .id_salt("pa-mx-emoji-grid")
        .show(ui, |ui| match emoji::body(&q, &recents.0) {
            Body::Nothing(t) => muted(ui, &t),
            Body::Sections(sections) => {
                // The curated set is the TypeScript client's, which a browser draws from the
                // system's colour emoji font; the fonts bundled here lack about a quarter of it,
                // and an empty box is not something anybody can pick on purpose. "Recent" stays
                // whole: what is in it was chosen (or pasted) by the user.
                let font = egui::FontId::proportional(18.0);
                let ctx = ui.ctx().clone();
                let drawable = |e: &str| {
                    let bare: String = e.chars().filter(|c| !matches!(c, '\u{fe0f}' | '\u{200d}')).collect();
                    ctx.fonts_mut(|f| f.has_glyphs(&font, &bare))
                };
                for s in sections {
                    let entries: Vec<&(String, String)> = s
                        .entries
                        .iter()
                        .filter(|(e, kw)| kw.is_empty() || drawable(e))
                        .collect();
                    if entries.is_empty() {
                        continue;
                    }
                    dim(ui, &s.label);
                    egui::Grid::new(("pa-mx-emoji", &s.label))
                        .spacing([2.0, 2.0])
                        .show(ui, |ui| {
                            for (i, (e, kw)) in entries.into_iter().enumerate() {
                                let b = ui.add(
                                    egui::Button::new(RichText::new(e).size(18.0))
                                        .fill(Color32::TRANSPARENT)
                                        .min_size(Vec2::splat(28.0)),
                                );
                                let b = if kw.is_empty() { b } else { b.on_hover_text(kw) };
                                if b.clicked() {
                                    picked = Some(e.clone());
                                }
                                if (i + 1) % emoji::COLS == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                }
            }
        });
    ui.ctx().data_mut(|d| d.insert_temp(qid, q));
    let Some(e) = picked else { return false };
    recents.push(&e);
    ui.ctx().data_mut(|d| d.remove::<String>(qid));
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
        None => insert_at_caret(ui.ctx(), chat, &e),
    }
    true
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
