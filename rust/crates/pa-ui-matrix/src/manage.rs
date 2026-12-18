//! Room management in the panel: answering invitations (MATRIX-40), members, invite and leave
//! (MATRIX-84), room meta for the info view (MATRIX-86), new chat (MATRIX-87), new group
//! (MATRIX-88), join (MATRIX-89), the profile picture (MATRIX-78) and `/matrix @user` (MATRIX-01).
//! Pure data plus the [`Chat`] methods the views call and [`Chat::apply_manage`], which folds the
//! service's answers in — testable without a window or a homeserver, like the rest of the state.

use std::collections::{HashMap, HashSet};

use pa_matrix::model::RoomRowVm;
use pa_matrix::model::ops::{BAD_MXID, DirectoryHit, History, MemberVm, NAME_REQUIRED, RoomMeta};
use pa_matrix::{MatrixCommand, MatrixEvent, RoomVia};

use crate::state::{Chat, DISCOVER_DEBOUNCE_SECS, Fx, PickFor, View, is_mxid};

/// `Profile picture updated.` (MATRIX-78).
pub const PROFILE_UPDATED: &str = "Profile picture updated.";
/// The new-chat search debounce (MATRIX-87, MATRIX-99).
pub const SEARCH_DEBOUNCE_SECS: f64 = DISCOVER_DEBOUNCE_SECS;

/// The members view of one room (MATRIX-84).
#[derive(Debug, Clone, Default)]
pub struct Members {
    /// The last snapshot (drawn while a refresh runs).
    pub list: Option<Vec<MemberVm>>,
    /// A load runs.
    pub loading: bool,
    /// The load error (with `Retry`).
    pub error: Option<String>,
    /// The invite field.
    pub invite: String,
    /// An invite runs.
    pub inviting: bool,
    /// The line under the invite field.
    pub invite_error: Option<String>,
}

/// The new-chat view (MATRIX-87): persists between openings.
#[derive(Debug, Clone, Default)]
pub struct NewDm {
    /// The search field.
    pub term: String,
    /// When the field last changed (for the debounce).
    pub typed_at: Option<f64>,
    /// The directory's answer for the current term.
    pub results: Vec<DirectoryHit>,
    /// A search runs.
    pub searching: bool,
    /// The last search error.
    pub error: Option<String>,
    /// The person a chat is being started with (only one at a time).
    pub starting: Option<String>,
}

/// The new-group view (MATRIX-88).
#[derive(Debug, Clone, Default)]
pub struct NewGroup {
    /// Name.
    pub name: String,
    /// Public rather than private (kept between openings).
    pub public: bool,
    /// Alias localpart (public only).
    pub alias: String,
    /// Create runs.
    pub busy: bool,
    /// The line under the form.
    pub error: Option<String>,
}

/// The join view (MATRIX-89).
#[derive(Debug, Clone, Default)]
pub struct JoinForm {
    /// The field.
    pub input: String,
    /// Join runs.
    pub busy: bool,
    /// The line under the field.
    pub error: Option<String>,
}

/// Everything room management keeps.
#[derive(Debug, Clone, Default)]
pub struct Manage {
    /// Invitations being answered.
    pub answering: HashSet<String>,
    /// The error under an invitation row.
    pub invite_errors: HashMap<String, String>,
    /// Members per room.
    pub members: HashMap<String, Members>,
    /// The room the leave confirmation is up for.
    pub confirm_leave: Option<String>,
    /// Topic and history visibility per room (`None`: not known to the service).
    pub meta: HashMap<String, Option<RoomMeta>>,
    /// New chat.
    pub dm: NewDm,
    /// New group.
    pub group: NewGroup,
    /// Join.
    pub join: JoinForm,
    /// `/matrix @user` waiting for the service.
    pub opening_dm: Option<String>,
    /// Our own picture.
    pub own_avatar: Option<String>,
    /// The profile picture upload runs.
    pub avatar_busy: bool,
    /// "Mark all read" runs.
    pub read_all_busy: bool,
    /// The line under the tabs when "Mark all read" left rooms unread.
    pub read_all_error: Option<String>,
}

/// The line under the room list's tabs after "Mark all read" left `failed` rooms unread.
pub fn read_all_failure(failed: u32) -> String {
    if failed == 1 {
        "One room could not be marked as read.".to_owned()
    } else {
        format!("{failed} rooms could not be marked as read.")
    }
}

/// The history-visibility fact of the info view (matrix.md 3.10): icon, headline, sentence, notes.
pub fn history_fact(
    meta: Option<&RoomMeta>,
    encrypted: bool,
) -> (&'static str, &'static str, &'static str, Vec<&'static str>) {
    let set = meta.and_then(|m| m.history);
    let history = set.unwrap_or(History::Shared);
    let (icon, head, detail) = match history {
        History::WorldReadable => (
            "\u{1f310}",
            "Anyone can read the history",
            "Even somebody who never joins can read what was said here, from the beginning.",
        ),
        History::Shared => (
            "\u{1f4d6}",
            "New members see the whole history",
            "Somebody who joins later can read every earlier message.",
        ),
        History::Invited => (
            "\u{1f4e8}",
            "New members see the history from their invite",
            "Somebody who joins later can read messages from the moment they were invited, and nothing before that.",
        ),
        History::Joined => (
            "\u{1f6aa}",
            "New members see nothing older",
            "Somebody who joins later can only read messages sent after they joined.",
        ),
    };
    let mut notes = Vec::new();
    if set.is_none() {
        notes.push("This chat never set this, so it is Matrix's default.");
    }
    if encrypted && history != History::Joined {
        notes.push(
            "Because this chat is encrypted, reading older messages also needs the keys for them \u{2014} a new member may still see \"unable to decrypt\" instead.",
        );
    }
    (icon, head, detail, notes)
}

impl Chat {
    // ------------------------------------------------------------------ invitations (MATRIX-40)

    /// `Accept` under an invitation row.
    pub fn accept_invite(&mut self, r: &RoomRowVm) {
        if !self.manage.answering.insert(r.room_id.clone()) {
            return;
        }
        self.manage.invite_errors.remove(&r.room_id);
        self.send(MatrixCommand::AcceptInvite {
            room_id: r.room_id.clone(),
            inviter: r.inviter_id.clone(),
            is_direct: r.invite_is_direct,
        });
    }

    /// `Decline` under an invitation row.
    pub fn decline_invite(&mut self, room: &str) {
        if !self.manage.answering.insert(room.to_owned()) {
            return;
        }
        self.manage.invite_errors.remove(room);
        self.send(MatrixCommand::DeclineInvite(room.to_owned()));
    }

    // ------------------------------------------------------------------ /matrix @user (MATRIX-01)

    /// `/matrix @user:server` and the user card's `Message`: the service opens the direct chat it
    /// finds (by `m.direct`, else by membership) or creates one; anything that is not an MXID is
    /// ignored, and only one runs at a time.
    pub fn open_dm(&mut self, mxid: &str) {
        let mxid = mxid.trim();
        if !is_mxid(mxid) || mxid == self.own_user() || self.manage.opening_dm.is_some() {
            return;
        }
        self.manage.opening_dm = Some(mxid.to_owned());
        self.popover = None;
        self.send(MatrixCommand::OpenDm(mxid.to_owned()));
    }

    // ------------------------------------------------------------------ members (MATRIX-84)

    /// The `👥` button: the members view, with a fresh snapshot (the old one drawn meanwhile).
    pub fn open_members(&mut self, room: &str) {
        self.nav.push_room_view(View::Members, room);
        self.load_members(room);
    }

    /// Fetches the member snapshot (opening, `Retry`, after an invite).
    pub fn load_members(&mut self, room: &str) {
        let m = self.manage.members.entry(room.to_owned()).or_default();
        m.loading = true;
        m.error = None;
        self.send(MatrixCommand::LoadMembers(room.to_owned()));
    }

    /// `Invite`: the trimmed field must be an MXID.
    pub fn invite_member(&mut self, room: &str) {
        let m = self.manage.members.entry(room.to_owned()).or_default();
        if m.inviting {
            return;
        }
        let user = m.invite.trim().to_owned();
        if !is_mxid(&user) {
            m.invite_error = Some(BAD_MXID.to_owned());
            return;
        }
        m.inviting = true;
        m.invite_error = None;
        self.send(MatrixCommand::Invite {
            room_id: room.to_owned(),
            user_id: user,
        });
    }

    /// "\u{2713} Read all" is offered: a JOINED room has something unread, in either tab (the list's
    /// own counts, threads included; an invitation is nothing to read yet), or it is running.
    pub fn read_all_offered(&self) -> bool {
        self.manage.read_all_busy || self.rooms.iter().any(|r| !r.is_invite && (r.unread > 0 || r.highlight > 0))
    }

    /// `✓ Read all`: one command for every room; the badges clear as the receipts land.
    pub fn mark_all_read(&mut self) {
        if self.manage.read_all_busy {
            return;
        }
        self.manage.read_all_busy = true;
        self.manage.read_all_error = None;
        self.send(MatrixCommand::MarkAllRead);
    }

    /// `Leave` in the confirmation.
    pub fn leave_room(&mut self, room: &str) {
        self.manage.confirm_leave = None;
        self.send(MatrixCommand::Leave(room.to_owned()));
    }

    // ------------------------------------------------------------------ info (MATRIX-86)

    /// `ℹ️`: the info view, with the room's topic and history visibility asked for.
    pub fn open_info(&mut self, room: &str) {
        self.nav.push_room_view(View::Info, room);
        self.send(MatrixCommand::LoadRoomMeta(room.to_owned()));
    }

    // ------------------------------------------------------------------ new chat (MATRIX-87)

    /// `✚ New chat`: the view keeps its input and results between openings.
    pub fn open_new_dm(&mut self) {
        self.nav.show_root_view(View::NewDm);
    }

    /// The search field changed.
    pub fn dm_typed(&mut self) {
        self.manage.dm.typed_at = Some(self.now);
    }

    /// Runs the debounced search once the field rested for 300 ms; an empty term clears the
    /// results without a request.
    pub fn dm_tick(&mut self) {
        let Some(at) = self.manage.dm.typed_at else { return };
        if self.now - at < SEARCH_DEBOUNCE_SECS {
            return;
        }
        let d = &mut self.manage.dm;
        d.typed_at = None;
        let term = d.term.trim().to_owned();
        d.error = None;
        if term.is_empty() {
            d.results.clear();
            d.searching = false;
            return;
        }
        d.searching = true;
        self.send(MatrixCommand::SearchUsers(term));
    }

    /// `Chat` on a result or `Start a chat with …`: one at a time.
    pub fn start_chat(&mut self, user: &str) {
        if self.manage.dm.starting.is_some() {
            return;
        }
        self.manage.dm.starting = Some(user.to_owned());
        self.send(MatrixCommand::StartChat(user.to_owned()));
    }

    // ------------------------------------------------------------------ new group (MATRIX-88)

    /// `⊞ New group`: name, alias and error are cleared, the Private/Public choice kept.
    pub fn open_new_group(&mut self) {
        let g = &mut self.manage.group;
        g.name.clear();
        g.alias.clear();
        g.error = None;
        self.nav.show_root_view(View::NewGroup);
    }

    /// `Create`.
    pub fn create_group(&mut self) {
        let g = &mut self.manage.group;
        if g.busy {
            return;
        }
        let name = g.name.trim().to_owned();
        if name.is_empty() {
            g.error = Some(NAME_REQUIRED.to_owned());
            return;
        }
        g.busy = true;
        g.error = None;
        let alias = g.alias.trim();
        let alias = (g.public && !alias.is_empty()).then(|| alias.to_owned());
        let public = g.public;
        self.send(MatrixCommand::CreateGroup { name, public, alias });
    }

    // ------------------------------------------------------------------ join (MATRIX-89)

    /// `⇥ Join room`: the error line is cleared.
    pub fn open_join(&mut self) {
        self.manage.join.error = None;
        self.nav.show_root_view(View::Join);
    }

    /// Enter or `Join`; an empty input does nothing.
    pub fn join_room(&mut self) {
        let j = &mut self.manage.join;
        let input = j.input.trim().to_owned();
        if j.busy || input.is_empty() {
            return;
        }
        j.busy = true;
        j.error = None;
        self.send(MatrixCommand::JoinRoom(input));
    }

    // ------------------------------------------------------------------ profile picture (MATRIX-78)

    /// A click on the own avatar: the picker, unless an upload runs.
    pub fn pick_avatar(&mut self) {
        if !self.manage.avatar_busy {
            self.fx.push(Fx::Pick(PickFor::Avatar));
        }
    }

    /// The picked picture.
    pub fn set_avatar(&mut self, bytes: Vec<u8>) {
        if self.manage.avatar_busy || bytes.is_empty() {
            return;
        }
        self.manage.avatar_busy = true;
        self.send(MatrixCommand::SetAvatar(bytes));
    }

    // ------------------------------------------------------------------ answers

    /// Folds in an answer of the room-management commands; `false` for any other event.
    pub(crate) fn apply_manage(&mut self, ev: &MatrixEvent) -> bool {
        match ev {
            MatrixEvent::InviteAnswered {
                room_id,
                accepted,
                result,
            } => {
                self.manage.answering.remove(room_id);
                match result {
                    Ok(()) => {
                        self.manage.invite_errors.remove(room_id);
                        // Accepting opens the room if the list is still what the reader sees.
                        if *accepted && self.nav.top().view == View::Rooms {
                            self.open_room(room_id);
                        }
                    }
                    Err(e) => {
                        self.manage.invite_errors.insert(room_id.clone(), e.clone());
                    }
                }
            }
            MatrixEvent::RoomReady { via, result } => {
                let open = match via {
                    RoomVia::Chat(_) => {
                        self.manage.dm.starting = None;
                        result.as_ref().map_err(|e| self.toast(e.clone())).ok()
                    }
                    RoomVia::Dm(_) => {
                        self.manage.opening_dm = None;
                        result.as_ref().map_err(|e| self.toast(e.clone())).ok()
                    }
                    RoomVia::Group => {
                        self.manage.group.busy = false;
                        result
                            .as_ref()
                            .map_err(|e| self.manage.group.error = Some(e.clone()))
                            .ok()
                    }
                    RoomVia::Join => {
                        self.manage.join.busy = false;
                        match result {
                            Ok(id) => {
                                self.manage.join.input.clear();
                                Some(id)
                            }
                            Err(e) => {
                                self.manage.join.error = Some(e.clone());
                                None
                            }
                        }
                    }
                };
                if let Some(id) = open {
                    self.open_room(&id.clone());
                }
            }
            MatrixEvent::UserSearch { term, result } => {
                let d = &mut self.manage.dm;
                // A stale answer (the field changed since) is dropped.
                if d.term.trim() != term {
                    return true;
                }
                d.searching = false;
                match result {
                    Ok(hits) => {
                        d.results = hits.clone();
                        d.error = None;
                    }
                    Err(e) => {
                        d.results.clear();
                        d.error = Some(e.clone());
                    }
                }
            }
            MatrixEvent::Members { room_id, result } => {
                let m = self.manage.members.entry(room_id.clone()).or_default();
                m.loading = false;
                match result {
                    Ok(list) => {
                        m.list = Some(list.clone());
                        m.error = None;
                    }
                    Err(e) => m.error = Some(e.clone()),
                }
            }
            MatrixEvent::Invited { room_id, result, .. } => {
                let m = self.manage.members.entry(room_id.clone()).or_default();
                m.inviting = false;
                match result {
                    Ok(()) => {
                        m.invite.clear();
                        m.invite_error = None;
                        let room = room_id.clone();
                        self.load_members(&room);
                    }
                    Err(e) => m.invite_error = Some(e.clone()),
                }
            }
            MatrixEvent::Left { room_id, result } => match result {
                Ok(()) => {
                    self.manage.members.remove(room_id);
                    self.manage.meta.remove(room_id);
                    if self.nav.room() == Some(room_id.as_str()) {
                        self.nav.go_root();
                    }
                }
                Err(e) => self.toast(e.clone()),
            },
            MatrixEvent::AllMarkedRead { failed, .. } => {
                self.manage.read_all_busy = false;
                self.manage.read_all_error = (*failed > 0).then(|| read_all_failure(*failed));
            }
            MatrixEvent::RoomMeta { room_id, meta } => {
                self.manage.meta.insert(room_id.clone(), meta.clone());
            }
            MatrixEvent::AvatarSet(result) => {
                self.manage.avatar_busy = false;
                match result {
                    Ok(_) => self.toast(PROFILE_UPDATED),
                    Err(e) => self.toast(e.clone()),
                }
            }
            MatrixEvent::OwnAvatar(mxc) => self.manage.own_avatar = mxc.clone(),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Phase;

    fn ready() -> Chat {
        Chat {
            phase: Phase::Ready {
                user_id: "@me:x.y".into(),
                device_id: "D".into(),
            },
            ..Chat::default()
        }
    }

    #[test]
    fn open_dm_asks_the_service_once_and_opens_what_it_answers() {
        let mut c = ready();
        c.open_dm("not an id");
        c.open_dm("@me:x.y");
        assert!(c.out.is_empty());
        c.open_dm("@bob:x.y");
        c.open_dm("@carol:x.y");
        assert!(matches!(c.out.as_slice(), [MatrixCommand::OpenDm(u)] if u == "@bob:x.y"));
        c.apply(MatrixEvent::RoomReady {
            via: RoomVia::Dm("@bob:x.y".into()),
            result: Ok("!d:x.y".into()),
        });
        assert_eq!(c.nav.top().view, View::Room);
        assert_eq!(c.nav.top().room.as_deref(), Some("!d:x.y"));
        assert!(c.manage.opening_dm.is_none());
        c.open_dm("@carol:x.y");
        c.apply(MatrixEvent::RoomReady {
            via: RoomVia::Dm("@carol:x.y".into()),
            result: Err("nope".into()),
        });
        assert_eq!(c.toast.as_ref().map(|t| t.0.as_str()), Some("nope"));
    }

    #[test]
    fn invitations_are_answered_once_and_accept_opens_from_the_list() {
        let mut c = ready();
        let mut r = crate::state::tests::row("!i:x.y", "Bob", true, true, 0);
        r.inviter_id = "@bob:x.y".into();
        r.invite_is_direct = true;
        c.accept_invite(&r);
        c.accept_invite(&r);
        c.decline_invite("!i:x.y");
        assert_eq!(c.out.len(), 1);
        assert!(matches!(
            &c.out[0],
            MatrixCommand::AcceptInvite { room_id, inviter, is_direct: true } if room_id == "!i:x.y" && inviter == "@bob:x.y"
        ));
        c.apply(MatrixEvent::InviteAnswered {
            room_id: "!i:x.y".into(),
            accepted: true,
            result: Err("Wrong user name or password.".into()),
        });
        assert_eq!(c.manage.invite_errors["!i:x.y"], "Wrong user name or password.");
        c.accept_invite(&r);
        c.apply(MatrixEvent::InviteAnswered {
            room_id: "!i:x.y".into(),
            accepted: true,
            result: Ok(()),
        });
        assert!(c.manage.invite_errors.is_empty());
        assert_eq!(c.nav.top().room.as_deref(), Some("!i:x.y"));
    }

    #[test]
    fn members_invite_validates_and_refreshes_after_success() {
        let mut c = ready();
        c.open_members("!r:x.y");
        assert_eq!(c.nav.top().view, View::Members);
        assert!(c.manage.members["!r:x.y"].loading);
        c.out.clear();
        c.manage.members.get_mut("!r:x.y").unwrap().invite = " nobody ".into();
        c.invite_member("!r:x.y");
        assert!(c.out.is_empty());
        assert_eq!(c.manage.members["!r:x.y"].invite_error.as_deref(), Some(BAD_MXID));
        c.manage.members.get_mut("!r:x.y").unwrap().invite = " @z:x.y ".into();
        c.invite_member("!r:x.y");
        assert!(matches!(&c.out[..], [MatrixCommand::Invite { user_id, .. }] if user_id == "@z:x.y"));
        c.out.clear();
        c.apply(MatrixEvent::Invited {
            room_id: "!r:x.y".into(),
            user_id: "@z:x.y".into(),
            result: Ok(()),
        });
        let m = &c.manage.members["!r:x.y"];
        assert!(m.invite.is_empty() && !m.inviting && m.loading);
        assert!(matches!(&c.out[..], [MatrixCommand::LoadMembers(r)] if r == "!r:x.y"));
    }

    #[test]
    fn leaving_returns_to_the_list() {
        let mut c = ready();
        c.open_members("!r:x.y");
        c.leave_room("!r:x.y");
        c.apply(MatrixEvent::Left {
            room_id: "!r:x.y".into(),
            result: Ok(()),
        });
        assert_eq!(c.nav.top().view, View::Rooms);
    }

    #[test]
    fn read_all_is_offered_for_unread_joined_rooms_only_and_sends_one_command() {
        let mut c = ready();
        assert!(!c.read_all_offered());
        let mut invite = crate::state::tests::row("!i:x.y", "Bob", false, true, 0);
        invite.unread = 3;
        let quiet = crate::state::tests::row("!q:x.y", "Quiet", false, false, 0);
        c.rooms = vec![invite, quiet];
        assert!(!c.read_all_offered(), "an invitation and a read room offer nothing");
        let mut loud = crate::state::tests::row("!g:x.y", "Group", false, false, 0);
        loud.unread = 2;
        c.rooms.push(loud);
        assert!(c.read_all_offered());
        c.mark_all_read();
        c.mark_all_read();
        assert!(matches!(c.out.as_slice(), [MatrixCommand::MarkAllRead]), "busy: sent once");
        assert!(c.manage.read_all_busy);
        c.rooms.clear();
        assert!(c.read_all_offered(), "stays while it runs");
        c.apply(MatrixEvent::AllMarkedRead { marked: 1, failed: 0 });
        assert!(!c.read_all_offered());
        assert!(c.manage.read_all_error.is_none());
        c.mark_all_read();
        c.apply(MatrixEvent::AllMarkedRead { marked: 0, failed: 2 });
        assert!(!c.manage.read_all_busy);
        assert_eq!(c.manage.read_all_error.as_deref(), Some("2 rooms could not be marked as read."));
        assert_eq!(read_all_failure(1), "One room could not be marked as read.");
    }

    #[test]
    fn new_dm_search_is_debounced_and_drops_stale_answers() {
        let mut c = ready();
        c.open_new_dm();
        c.manage.dm.term = "ali".into();
        c.now = 1.0;
        c.dm_typed();
        c.now = 1.1;
        c.dm_tick();
        assert!(c.out.is_empty());
        c.now = 1.4;
        c.dm_tick();
        assert!(matches!(&c.out[..], [MatrixCommand::SearchUsers(t)] if t == "ali"));
        c.manage.dm.term = "alic".into();
        c.apply(MatrixEvent::UserSearch {
            term: "ali".into(),
            result: Ok(vec![DirectoryHit {
                user_id: "@ali:x".into(),
                display_name: "Ali".into(),
                avatar_mxc: None,
            }]),
        });
        assert!(c.manage.dm.results.is_empty(), "stale");
        c.manage.dm.term = "  ".into();
        c.dm_typed();
        c.now = 2.0;
        c.out.clear();
        c.dm_tick();
        assert!(c.out.is_empty() && !c.manage.dm.searching);
        c.start_chat("@a:x");
        c.start_chat("@b:x");
        assert_eq!(c.out.len(), 1);
    }

    #[test]
    fn new_group_and_join_forms() {
        let mut c = ready();
        c.manage.group.public = true;
        c.manage.group.error = Some("old".into());
        c.open_new_group();
        assert!(c.manage.group.public && c.manage.group.error.is_none());
        c.create_group();
        assert_eq!(c.manage.group.error.as_deref(), Some(NAME_REQUIRED));
        c.manage.group.name = " Team ".into();
        c.manage.group.alias = "  ".into();
        c.create_group();
        assert!(matches!(
            &c.out[..],
            [MatrixCommand::CreateGroup { name, public: true, alias: None }] if name == "Team"
        ));
        c.apply(MatrixEvent::RoomReady {
            via: RoomVia::Group,
            result: Err("Room alias already taken".into()),
        });
        assert_eq!(c.manage.group.error.as_deref(), Some("Room alias already taken"));

        c.out.clear();
        c.open_join();
        c.join_room();
        assert!(c.out.is_empty(), "empty input does nothing");
        c.manage.join.input = " #room:x.y ".into();
        c.join_room();
        assert!(matches!(&c.out[..], [MatrixCommand::JoinRoom(i)] if i == "#room:x.y"));
        c.apply(MatrixEvent::RoomReady {
            via: RoomVia::Join,
            result: Ok("!j:x.y".into()),
        });
        assert!(c.manage.join.input.is_empty());
        assert_eq!(c.nav.top().room.as_deref(), Some("!j:x.y"));
    }

    #[test]
    fn profile_picture_one_upload_at_a_time() {
        let mut c = ready();
        c.pick_avatar();
        assert!(matches!(c.fx.as_slice(), [Fx::Pick(PickFor::Avatar)]));
        c.set_avatar(vec![1, 2, 3]);
        c.pick_avatar();
        assert_eq!(c.fx.len(), 1);
        c.apply(MatrixEvent::OwnAvatar(Some("mxc://x/y".into())));
        c.apply(MatrixEvent::AvatarSet(Ok("mxc://x/y".into())));
        assert!(!c.manage.avatar_busy);
        assert_eq!(c.manage.own_avatar.as_deref(), Some("mxc://x/y"));
        assert_eq!(c.toast.as_ref().map(|t| t.0.as_str()), Some(PROFILE_UPDATED));
    }

    #[test]
    fn history_fact_notes() {
        let (_, head, _, notes) = history_fact(None, true);
        assert_eq!(head, "New members see the whole history");
        assert_eq!(notes.len(), 2);
        let m = RoomMeta {
            topic: None,
            history: Some(History::Joined),
        };
        let (_, head, _, notes) = history_fact(Some(&m), true);
        assert_eq!(head, "New members see nothing older");
        assert!(notes.is_empty());
    }
}
