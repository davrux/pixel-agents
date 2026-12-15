//! The room-management views: members (MATRIX-84), new chat (MATRIX-87), new group (MATRIX-88)
//! and join (MATRIX-89). State and rules live in [`crate::manage`]; these only draw and forward.

use bevy_egui::egui::{self, Key, Rect, Ui, pos2, vec2};
use pa_client_core::kit::{Tone, tok};

use super::paint::{self, G};
use crate::media::MediaStore;
use crate::state::{Chat, is_mxid};

/// A list row of the management views: avatar, name, a right-hand note or button.
#[allow(clippy::too_many_arguments)]
fn person_row(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, iw: f32, side: f32, id: &str, name: &str, mxc: Option<&str>, fade: bool) -> Rect {
    let r = paint::row(ui, iw, 67.0);
    let rect = Rect::from_min_size(pos2(r.left() + side, r.top()), vec2(iw - 2.0 * side, 67.0));
    paint::hairline(ui, rect);
    paint::avatar(ui, media, &mut chat.out, pos2(rect.left() + 3.0, rect.top() + 10.0), paint::Av::ROW, id, name, mxc);
    let ink = if fade { tok::DIM } else { paint::NAME };
    let right = rect.right() - 3.0;
    let tw = paint::text_right(ui, right, rect.center().y - 0.5, id, 16.667, tok::DIM);
    let x = rect.left() + 3.0 + 46.0 + 11.0;
    paint::text(ui, x, rect.center().y - 0.5, &paint::ellipsize(ui, name, 20.0, right - tw - 11.0 - x), 20.0, ink);
    rect
}

/// The members of a room: a snapshot, the invite field and `Leave room`.
pub fn members(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, g: G, room: &str) {
    let m = chat.manage.members.get(room).cloned().unwrap_or_default();
    let mut leave = false;
    let mut retry = false;
    let mut invite = false;
    let mut back = false;
    let mut text = m.invite.clone();
    paint::section(ui, g, "members", |ui, s| {
        back = s.back(ui);
        if let Some(e) = &m.error {
            s.text(ui, e, 17.0, 20.0, tok::DANGER_TOP, true);
            let r = s.row(ui, 20.0, true);
            let resp = ui.interact(r, ui.id().with("mx-retry"), egui::Sense::click());
            paint::text(ui, r.left(), r.center().y, "Retry", 17.0, if resp.hovered() { tok::TEXT } else { tok::LINK });
            retry = resp.clicked();
        } else if m.loading && m.list.is_none() {
            s.text(ui, "Loading members\u{2026}", 20.0, 20.0, tok::DIM, true);
        }
        if let Some(list) = &m.list {
            let joined: Vec<_> = list.iter().filter(|x| !x.invited).collect();
            let invited: Vec<_> = list.iter().filter(|x| x.invited).collect();
            s.label(ui, &format!("MEMBERS ({})", joined.len()), tok::DIM);
            for p in &joined {
                person_row(ui, chat, media, s.iw, s.side, &p.user_id, &p.display_name, p.avatar_mxc.as_deref(), false);
            }
            ui.add_space(s.gap);
            if !invited.is_empty() {
                s.label(ui, &format!("INVITED ({})", invited.len()), tok::DIM);
                for p in &invited {
                    let r = person_row(ui, chat, media, s.iw, s.side, &p.user_id, &p.display_name, p.avatar_mxc.as_deref(), true);
                    paint::text_right(ui, r.right() - 3.0 - paint::width(ui, &p.user_id, 16.667) - 11.0, r.center().y - 0.5, "invited", 16.667, tok::DIM);
                }
            }
            ui.add_space(s.gap);
        }
        s.label(ui, "INVITE", tok::DIM);
        let r = s.row(ui, 39.0, true);
        paint::input(ui, r, "invite", &mut text, "@user:server", false, false).on_hover_text("Invite by address");
        let r = s.row(ui, 37.0, true);
        let busy = m.inviting;
        invite = ui.add_enabled_ui(!busy, |ui| paint::button(ui, r, "Invite", Tone::Primary, 17.0).clicked()).inner;
        if let Some(e) = &m.invite_error {
            s.text(ui, e, 17.0, 20.0, tok::DANGER_TOP, true);
        }
        let r = s.row(ui, 48.0, false);
        leave = paint::button(ui, r, "Leave room", Tone::Danger, 20.0).clicked();
    });
    if let Some(e) = chat.manage.members.get_mut(room) {
        e.invite = text;
    }
    if back {
        chat.nav.back();
    }
    if retry {
        chat.load_members(room);
    }
    if invite {
        chat.invite_member(room);
    }
    if leave {
        chat.manage.confirm_leave = Some(room.to_owned());
    }
}

/// New chat: the directory search with a `Start a chat with` row for a typed address.
pub fn new_dm(ui: &mut Ui, chat: &mut Chat, media: &mut MediaStore, g: G) {
    let mut start: Option<String> = None;
    let mut back = false;
    let before = chat.manage.dm.term.clone();
    let mut term_text = before.clone();
    let d = chat.manage.dm.clone();
    let term_now = before.trim().to_owned();
    paint::section(ui, g, "newdm", |ui, s| {
        back = s.back(ui);
        s.input(ui, "dm", &mut term_text, "Search people or paste @user:server", true, true).on_hover_text("Search people");
        let starting = d.starting.clone();
        let btn = |ui: &mut Ui, r: Rect, user: &str| -> bool {
            let label = if starting.as_deref() == Some(user) { "Starting\u{2026}" } else { "Chat" };
            ui.add_enabled_ui(starting.is_none(), |ui| paint::button(ui, r, label, Tone::Primary, 17.0).clicked()).inner
        };
        if term_now.is_empty() {
            s.text(ui, "Search by name or paste an @user:server address.", 20.0, 20.0, tok::DIM, true);
        }
        let mut rows = 0;
        if is_mxid(&term_now) {
            rows += 1;
            let r = s.row(ui, 44.0, false);
            paint::text(ui, r.left() + 3.0, r.center().y, &paint::ellipsize(ui, &format!("Start a chat with {term_now}"), 20.0, r.width() - 120.0), 20.0, tok::TEXT_BRIGHT);
            let b = Rect::from_min_size(pos2(r.right() - 3.0 - 70.0, r.center().y - 18.5), vec2(70.0, 37.0));
            if btn(ui, b, &term_now) {
                start = Some(term_now.clone());
            }
        }
        for h in &d.results {
            rows += 1;
            let rect = person_row(ui, chat, media, s.iw, s.side, &h.user_id, &h.display_name, h.avatar_mxc.as_deref(), false);
            let b = Rect::from_min_size(pos2(rect.right() - 3.0 - 70.0, rect.center().y - 18.5), vec2(70.0, 37.0));
            if btn(ui, b, &h.user_id) {
                start = Some(h.user_id.clone());
            }
        }
        if !term_now.is_empty() {
            if let Some(e) = &d.error {
                s.text(ui, e, 17.0, 20.0, tok::DANGER_TOP, true);
            } else if (d.searching || d.typed_at.is_some()) && rows == 0 {
                s.text(ui, "Searching\u{2026}", 20.0, 20.0, tok::DIM, true);
            } else if rows == 0 {
                s.text(ui, "No matches.", 20.0, 20.0, tok::DIM, true);
            }
        }
    });
    chat.manage.dm.term = term_text;
    if back {
        chat.nav.back();
        return;
    }
    if chat.manage.dm.term != before {
        chat.dm_typed();
    }
    chat.dm_tick();
    if let Some(at) = chat.manage.dm.typed_at {
        let left = (at + crate::manage::SEARCH_DEBOUNCE_SECS - chat.now).max(0.01);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    if let Some(u) = start {
        chat.start_chat(&u);
    }
}

/// New group: name, Private/Public, the public alias.
pub fn new_group(ui: &mut Ui, chat: &mut Chat, g: G) {
    let mut back = false;
    let mut create = false;
    let mut name = chat.manage.group.name.clone();
    let mut alias = chat.manage.group.alias.clone();
    let mut public = chat.manage.group.public;
    let busy = chat.manage.group.busy;
    let err = chat.manage.group.error.clone();
    paint::section(ui, g, "newgroup", |ui, s| {
        back = s.back(ui);
        s.input(ui, "gname", &mut name, "Name", true, true);
        let r = s.row(ui, 51.0, false);
        ui.add_space(17.0 + s.gap);
        if let Some(i) = pa_client_core::kit::seg_at(ui, r, &["Private", "Public"], usize::from(public)) {
            public = i == 1;
        }
        s.text(ui, "Private rooms are invite-only. Public rooms can be found and joined by anyone.", 20.0, 20.0, tok::DIM, true);
        if public {
            s.input(ui, "galias", &mut alias, "Address (optional)", false, true);
        }
        let r = s.row(ui, 48.0, true);
        create = ui.add_enabled_ui(!busy, |ui| paint::button(ui, r, "Create", Tone::Primary, 20.0).clicked()).inner;
        if let Some(e) = &err {
            s.text(ui, e, 17.0, 20.0, tok::DANGER_TOP, true);
        }
    });
    chat.manage.group.name = name;
    chat.manage.group.alias = alias;
    chat.manage.group.public = public;
    if back {
        chat.nav.back();
    } else if create {
        chat.create_group();
    }
}

/// Join by alias or room id.
pub fn join(ui: &mut Ui, chat: &mut Chat, g: G) {
    let mut back = false;
    let mut go = false;
    let mut input = chat.manage.join.input.clone();
    let busy = chat.manage.join.busy;
    let err = chat.manage.join.error.clone();
    paint::section(ui, g, "join", |ui, s| {
        back = s.back(ui);
        let r = s.input(ui, "join", &mut input, "#room:server (or !roomid:server via.example.org)", true, true);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        s.text(
            ui,
            "An address like #room:server is enough. A raw room id also needs the server to route through, separated by a space.",
            20.0,
            20.0,
            tok::DIM,
            true,
        );
        let r = s.row(ui, 48.0, true);
        go = ui.add_enabled_ui(!busy, |ui| paint::button(ui, r, "Join", Tone::Primary, 20.0).clicked()).inner || enter;
        if let Some(e) = &err {
            s.text(ui, e, 17.0, 20.0, tok::DANGER_TOP, true);
        }
    });
    chat.manage.join.input = input;
    if back {
        chat.nav.back();
    } else if go {
        chat.join_room();
    }
}
