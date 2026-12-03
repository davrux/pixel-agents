//! The room-management views: members (MATRIX-84), new chat (MATRIX-87), new group (MATRIX-88)
//! and join (MATRIX-89). State and rules live in [`crate::manage`]; these only draw and forward.

use bevy_egui::egui::{self, Key, RichText, Sense, Ui};
use pa_client_core::kit::{self, tok};

use super::widgets::{self, dim, group_label, muted};
use crate::media::MediaStore;
use crate::state::{Chat, is_mxid};

/// The members of a room: a snapshot, the invite field and `Leave room`.
pub fn members(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, room: &str) {
    if widgets::sub_head(ui, "\u{1f465} Members", "Back") {
        chat.nav.back();
        return;
    }
    let m = chat.manage.members.get(room).cloned().unwrap_or_default();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("pa-mx-members")
        .show(ui, |ui| {
            if let Some(e) = &m.error {
                widgets::error_line(ui, e);
                if widgets::link(ui, "Retry").clicked() {
                    chat.load_members(room);
                }
            } else if m.loading && m.list.is_none() {
                muted(ui, "Loading members\u{2026}");
            }
            if let Some(list) = &m.list {
                let joined: Vec<_> = list.iter().filter(|x| !x.invited).collect();
                let invited: Vec<_> = list.iter().filter(|x| x.invited).collect();
                group_label(ui, &format!("MEMBERS ({})", joined.len()));
                for p in &joined {
                    member_row(ui, chat, media, p, false);
                }
                if !invited.is_empty() {
                    group_label(ui, &format!("INVITED ({})", invited.len()));
                    for p in &invited {
                        member_row(ui, chat, media, p, true);
                    }
                }
            }
            group_label(ui, "INVITE");
            let w = ui.available_width();
            let entry = chat.manage.members.entry(room.to_owned()).or_default();
            kit::text_field(ui, &mut entry.invite, "@user:server", w).on_hover_text("Invite by address");
            let inviting = entry.inviting;
            let err = entry.invite_error.clone();
            if widgets::button(ui, "Invite", kit::Tone::Primary, !inviting).clicked() {
                chat.invite_member(room);
            }
            if let Some(e) = err {
                widgets::error_line(ui, &e);
            }
            ui.add_space(10.0);
            if kit::button(ui, "Leave room", kit::Tone::Danger).clicked() {
                chat.manage.confirm_leave = Some(room.to_owned());
            }
        });
}

fn member_row(
    ui: &mut Ui,
    chat: &mut Chat,
    media: &mut MediaStore,
    p: &pa_matrix::model::ops::MemberVm,
    invited: bool,
) {
    let faded = if invited { tok::DIM } else { tok::TEXT_BRIGHT };
    ui.horizontal(|ui| {
        widgets::avatar(
            ui,
            media,
            &mut chat.out,
            &p.user_id,
            &p.display_name,
            p.avatar_mxc.as_deref(),
            26.0,
            Sense::hover(),
        );
        ui.vertical(|ui| {
            widgets::one_line(ui, RichText::new(&p.display_name).color(faded)).on_hover_text(&p.display_name);
            widgets::one_line(ui, RichText::new(&p.user_id).size(11.0).color(tok::DIM));
        });
        if invited {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                dim(ui, "invited");
            });
        }
    });
}

/// New chat: the directory search with a `Start a chat with` row for a typed address.
pub fn new_dm(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore) {
    if widgets::sub_head(ui, "\u{271a} New chat", "Back to chats") {
        chat.nav.back();
        return;
    }
    let w = ui.available_width();
    let before = chat.manage.dm.term.clone();
    kit::text_field(ui, &mut chat.manage.dm.term, "Search people or paste @user:server", w)
        .on_hover_text("Search people");
    if chat.manage.dm.term != before {
        chat.dm_typed();
    }
    chat.dm_tick();
    if let Some(at) = chat.manage.dm.typed_at {
        let left = (at + crate::manage::SEARCH_DEBOUNCE_SECS - chat.now).max(0.01);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    let term = chat.manage.dm.term.trim().to_owned();
    let d = chat.manage.dm.clone();
    let starting = d.starting.clone();
    let chat_button = |ui: &mut Ui, user: &str| -> bool {
        let label = if starting.as_deref() == Some(user) {
            "Starting\u{2026}"
        } else {
            "Chat"
        };
        widgets::button(ui, label, kit::Tone::Primary, starting.is_none()).clicked()
    };
    let mut start: Option<String> = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("pa-mx-newdm")
        .show(ui, |ui| {
            if term.is_empty() {
                muted(ui, "Search by name or paste an @user:server address.");
            }
            let mut rows = 0;
            if is_mxid(&term) {
                rows += 1;
                ui.horizontal(|ui| {
                    widgets::one_line(
                        ui,
                        RichText::new(format!("Start a chat with {term}")).color(tok::TEXT_BRIGHT),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if chat_button(ui, &term) {
                            start = Some(term.clone());
                        }
                    });
                });
            }
            for h in &d.results {
                rows += 1;
                ui.horizontal(|ui| {
                    widgets::avatar(
                        ui,
                        media,
                        &mut chat.out,
                        &h.user_id,
                        &h.display_name,
                        h.avatar_mxc.as_deref(),
                        26.0,
                        Sense::hover(),
                    );
                    ui.vertical(|ui| {
                        widgets::one_line(ui, RichText::new(&h.display_name).color(tok::TEXT_BRIGHT));
                        widgets::one_line(ui, RichText::new(&h.user_id).size(11.0).color(tok::DIM));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if chat_button(ui, &h.user_id) {
                            start = Some(h.user_id.clone());
                        }
                    });
                });
            }
            if !term.is_empty() {
                if let Some(e) = &d.error {
                    widgets::error_line(ui, e);
                } else if (d.searching || d.typed_at.is_some()) && rows == 0 {
                    muted(ui, "Searching\u{2026}");
                } else if rows == 0 {
                    muted(ui, "No matches.");
                }
            }
        });
    if let Some(u) = start {
        chat.start_chat(&u);
    }
}

/// New group: name, Private/Public, the public alias.
pub fn new_group(ui: &mut Ui, chat: &mut Chat) {
    if widgets::sub_head(ui, "\u{229e} New group", "Back to chats") {
        chat.nav.back();
        return;
    }
    let w = ui.available_width();
    kit::caption(ui, "Name");
    kit::text_field(ui, &mut chat.manage.group.name, "", w);
    ui.add_space(4.0);
    let mut public = chat.manage.group.public;
    kit::segmented(ui, &mut public, &[(false, "Private"), (true, "Public")]);
    chat.manage.group.public = public;
    dim(
        ui,
        "Private rooms are invite-only. Public rooms can be found and joined by anyone.",
    );
    if public {
        kit::caption(ui, "Address (optional)");
        kit::text_field(ui, &mut chat.manage.group.alias, "", w);
    }
    ui.add_space(6.0);
    let busy = chat.manage.group.busy;
    if widgets::button(ui, "Create", kit::Tone::Primary, !busy).clicked() {
        chat.create_group();
    }
    if let Some(e) = chat.manage.group.error.clone() {
        widgets::error_line(ui, &e);
    }
}

/// Join by alias or room id.
pub fn join(ui: &mut Ui, chat: &mut Chat) {
    if widgets::sub_head(ui, "\u{21e5} Join room", "Back to chats") {
        chat.nav.back();
        return;
    }
    let w = ui.available_width();
    let r = kit::text_field(
        ui,
        &mut chat.manage.join.input,
        "#room:server (or !roomid:server via.example.org)",
        w,
    );
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    dim(
        ui,
        "An address like #room:server is enough. A raw room id also needs the server to route through, separated by a space.",
    );
    ui.add_space(4.0);
    let busy = chat.manage.join.busy;
    if widgets::button(ui, "Join", kit::Tone::Primary, !busy).clicked() || enter {
        chat.join_room();
    }
    if let Some(e) = chat.manage.join.error.clone() {
        widgets::error_line(ui, &e);
    }
}
