//! The room list (MATRIX-36..42): tabs, filter, pinned invitations, rows.

use bevy_egui::egui::{self, RichText, Sense, Ui};
use pa_client_core::kit::{self, tok};
use pa_matrix::model::RoomRowVm;
use pa_matrix::text::fmt::{SystemClock, fmt_relative};

use super::widgets::{self, badge, dim, muted};
use crate::media::MediaStore;
use crate::state::{self, Chat, Tab, list_view, now_ms};

/// Draws the list.
pub fn rooms(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, compact: bool) {
    let rows = chat.rooms.clone();
    let v = list_view(&rows, chat.tab, &chat.filter);
    // MATRIX-87..89: the three ways to a new room.
    ui.horizontal_wrapped(|ui| {
        if kit::button(ui, "\u{271a} New chat", kit::Tone::Plain).clicked() {
            chat.open_new_dm();
        }
        if kit::button(ui, "\u{229e} New group", kit::Tone::Plain).clicked() {
            chat.open_new_group();
        }
        if kit::button(ui, "\u{21e5} Join room", kit::Tone::Plain).clicked() {
            chat.open_join();
        }
    });
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        let mut tab = chat.tab;
        kit::segmented(
            ui,
            &mut tab,
            &[
                (Tab::People, &format!("People ({})", v.people)),
                (Tab::Groups, &format!("Groups ({})", v.groups)),
            ],
        );
        chat.tab = tab;
    });
    let w = ui.available_width();
    kit::text_field(ui, &mut chat.filter, "Filter rooms\u{2026}", w).on_hover_text("Filter rooms");
    ui.add_space(2.0);
    let clock = SystemClock::new();
    let now = now_ms();
    let lock_warn = chat.crypto.lock_is_warning();
    let lock_title = chat.crypto.lock_title();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("pa-mx-rooms")
        .show(ui, |ui| {
            if !v.invites.is_empty() {
                widgets::group_label(
                    ui,
                    &if v.invites.len() == 1 {
                        "Invitation".to_owned()
                    } else {
                        format!("Invitations ({})", v.invites.len())
                    },
                );
                for r in &v.invites {
                    invite_row(ui, chat, media, r, &clock, now, lock_warn, lock_title);
                }
                if !v.rooms.is_empty() {
                    widgets::group_label(ui, if chat.tab == Tab::People { "People" } else { "Groups" });
                }
            }
            if v.rooms.is_empty() && v.invites.is_empty() {
                ui.add_space(8.0);
                muted(ui, "No rooms yet.");
            }
            for r in &v.rooms {
                if room_row(ui, chat, media, r, compact, &clock, now, lock_warn, lock_title).clicked() {
                    chat.open_room(&r.room_id);
                }
            }
        });
}

fn right_slot(ui: &mut Ui, r: &RoomRowVm, clock: &SystemClock, now: i64, lock_warn: bool, lock_title: &str) {
    if r.encrypted {
        let c = if lock_warn { tok::WARN } else { tok::DIM };
        ui.label(RichText::new("\u{1f512}").size(12.0).color(c))
            .on_hover_text(lock_title);
    } else if r.last_ts > 0 {
        dim(ui, &fmt_relative(r.last_ts as i64, now, clock));
    }
}

#[allow(clippy::too_many_arguments)]
fn room_row(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    r: &RoomRowVm,
    compact: bool,
    clock: &SystemClock,
    now: i64,
    lock_warn: bool,
    lock_title: &str,
) -> egui::Response {
    let here = chat.nav.room() == Some(r.room_id.as_str());
    let resp = kit::list_row(ui, here, |ui| {
        ui.horizontal(|ui| {
            widgets::avatar(
                ui,
                media,
                &mut chat.out,
                &r.room_id,
                &r.name,
                r.avatar_mxc.as_deref(),
                34.0,
                Sense::hover(),
            );
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let avail = ui.available_width();
                    ui.allocate_ui_with_layout(
                        egui::vec2((avail - 70.0).max(40.0), 18.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let name = RichText::new(&r.name).color(tok::TEXT_BRIGHT);
                            let name = if r.unread > 0 { name.strong() } else { name };
                            widgets::one_line(ui, name).on_hover_text(&r.name);
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        badge(ui, r.unread, r.highlight > 0);
                        right_slot(ui, r, clock, now, lock_warn, lock_title);
                    });
                });
                if !compact && !r.preview.is_empty() {
                    widgets::one_line(ui, RichText::new(&r.preview).size(12.0).color(tok::MUTED));
                }
            });
        });
    });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[allow(clippy::too_many_arguments)]
fn invite_row(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    r: &RoomRowVm,
    clock: &SystemClock,
    now: i64,
    lock_warn: bool,
    lock_title: &str,
) {
    kit::inset_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            widgets::avatar(
                ui,
                media,
                &mut chat.out,
                &r.room_id,
                &r.name,
                r.avatar_mxc.as_deref(),
                34.0,
                Sense::hover(),
            );
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    widgets::one_line(ui, RichText::new(&r.name).color(tok::TEXT_BRIGHT)).on_hover_text(&r.name);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        right_slot(ui, r, clock, now, lock_warn, lock_title);
                    });
                });
                let line = state::invite_line(r);
                widgets::one_line(ui, RichText::new(&line).size(12.0).color(tok::MUTED)).on_hover_text(&line);
                let busy = chat.manage.answering.contains(&r.room_id);
                ui.horizontal(|ui| {
                    if widgets::button(ui, "Accept", kit::Tone::Primary, !busy).clicked() {
                        chat.accept_invite(r);
                    }
                    if widgets::button(ui, "Decline", kit::Tone::Plain, !busy).clicked() {
                        chat.decline_invite(&r.room_id);
                    }
                });
                if let Some(e) = chat.manage.invite_errors.get(&r.room_id).cloned() {
                    widgets::error_line(ui, &e);
                }
            });
        });
    });
}
