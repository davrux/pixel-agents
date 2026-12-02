//! The pure half of the room list and the rail: tabs and counts, filter, sort, invitations, the
//! second line of an invite and the badge total (MATRIX-04, 37, 39, 40, 41, 47).

use pa_matrix_model::vm::{Membership, RoomRowVm};

use crate::texts;

/// The two tabs (MATRIX-37). Default `People`, not persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// Direct messages.
    #[default]
    People,
    /// Everything else (a space is an ordinary group).
    Groups,
}

/// What the room list shows for one tab and one filter.
#[derive(Debug, Clone, PartialEq)]
pub struct ListModel {
    /// `People (<n>)`: every direct room, whatever the filter.
    pub people: usize,
    /// `Groups (<n>)`.
    pub groups: usize,
    /// The pinned invitations matching the filter.
    pub invites: Vec<RoomRowVm>,
    /// The active tab's rooms matching the filter, sorted.
    pub rows: Vec<RoomRowVm>,
    /// The active tab holds no room at all (before the filter).
    pub pool_empty: bool,
}

/// Case-insensitive substring of the room name (MATRIX-39).
pub fn matches_filter(name: &str, term: &str) -> bool {
    term.is_empty() || name.to_lowercase().contains(&term.to_lowercase())
}

/// Classifies and filters (MatrixUI.ts `classify`, `renderRoomsView`).
pub fn list_model(rooms: &[RoomRowVm], tab: Tab, filter: &str) -> ListModel {
    let mut people = Vec::new();
    let mut groups = Vec::new();
    let mut invites = Vec::new();
    for r in rooms {
        if r.membership == Membership::Invite || r.is_invite {
            invites.push(r);
        } else if r.is_dm {
            people.push(r);
        } else {
            groups.push(r);
        }
    }
    let (n_people, n_groups) = (people.len(), groups.len());
    let pool = match tab {
        Tab::People => people,
        Tab::Groups => groups,
    };
    let pool_empty = pool.is_empty();
    let mut rows: Vec<RoomRowVm> = pool
        .into_iter()
        .filter(|r| matches_filter(&r.name, filter))
        .cloned()
        .collect();
    // The store already orders its list; sorting again is stable, so equal rows keep that order.
    pa_matrix_model::room_list::sort_rows(&mut rows);
    ListModel {
        people: n_people,
        groups: n_groups,
        invites: invites
            .into_iter()
            .filter(|r| matches_filter(&r.name, filter))
            .cloned()
            .collect(),
        rows,
        pool_empty,
    }
}

/// The name a row is drawn and labelled with: the room name, or the room id when the name is empty
/// (an empty name would leave the row without an accessible name).
pub fn display_name(r: &RoomRowVm) -> &str {
    if r.name.trim().is_empty() {
        &r.room_id
    } else {
        &r.name
    }
}

/// The second line of an invitation (MATRIX-40).
pub fn invite_line(room: &RoomRowVm) -> String {
    let who = room.inviter_name.as_str();
    if room.invite_is_direct {
        if !who.is_empty() && who != room.name {
            format!("{who} wants to chat with you")
        } else {
            texts::WANTS_TO_CHAT.to_owned()
        }
    } else if !who.is_empty() {
        format!("Invited by {who}")
    } else {
        texts::YOU_WERE_INVITED.to_owned()
    }
}

/// `totalUnread + inviteCount` (MATRIX-04).
pub fn unread_total(rooms: &[RoomRowVm]) -> u32 {
    let unread: u32 = rooms.iter().map(|r| r.unread).sum();
    let invites = rooms
        .iter()
        .filter(|r| r.membership == Membership::Invite)
        .count();
    unread.saturating_add(u32::try_from(invites).unwrap_or(u32::MAX))
}

/// The most squares the rail keeps.
pub const RAIL_MAX: usize = 100;

/// The rail of the room view (MATRIX-47).
#[derive(Debug, Clone, PartialEq)]
pub struct Rail {
    /// Pending invitations (the `✉️` square).
    pub invites: usize,
    /// The joined rooms, newest first, the open one always among them.
    pub squares: Vec<RoomRowVm>,
    /// Fewer than two squares and no invitation: not drawn.
    pub hidden: bool,
}

/// Builds the rail.
pub fn rail(rooms: &[RoomRowVm], open_room: &str) -> Rail {
    let invites = rooms
        .iter()
        .filter(|r| r.membership == Membership::Invite)
        .count();
    let mut joined: Vec<&RoomRowVm> = rooms
        .iter()
        .filter(|r| r.membership == Membership::Join)
        .collect();
    joined.sort_by_key(|r| std::cmp::Reverse(r.last_ts));
    let mut shown: Vec<&RoomRowVm> = joined.iter().take(RAIL_MAX).copied().collect();
    if !shown.iter().any(|r| r.room_id == open_room)
        && let Some(open) = joined.iter().find(|r| r.room_id == open_room)
    {
        shown.truncate(RAIL_MAX - 1);
        shown.push(open);
    }
    let hidden = shown.len() < 2 && invites == 0;
    Rail {
        invites,
        squares: shown.into_iter().cloned().collect(),
        hidden,
    }
}

/// The tooltip and name of a rail square.
pub fn rail_label(r: &RoomRowVm) -> String {
    if r.unread > 0 {
        format!("{} \u{2014} {} unread", display_name(r), r.unread)
    } else {
        display_name(r).to_owned()
    }
}

/// `9+` above 9.
pub fn rail_count(n: usize) -> String {
    if n > 9 {
        "9+".to_owned()
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn row(id: &str, name: &str) -> RoomRowVm {
        RoomRowVm {
            room_id: id.into(),
            membership: Membership::Join,
            name: name.into(),
            is_dm: false,
            is_invite: false,
            encrypted: false,
            joined_count: 3,
            invited_count: 0,
            unread: 0,
            highlight: 0,
            preview: String::new(),
            last_ts: 0,
            inviter_id: String::new(),
            inviter_name: String::new(),
            invite_is_direct: false,
            avatar_mxc: None,
        }
    }

    fn invite(id: &str, name: &str, who: &str, direct: bool) -> RoomRowVm {
        RoomRowVm {
            membership: Membership::Invite,
            is_invite: true,
            inviter_name: who.into(),
            invite_is_direct: direct,
            is_dm: direct,
            ..row(id, name)
        }
    }

    #[test]
    fn matrix_37_tabs_split_by_direct_flag_and_exclude_invites() {
        let mut dm = row("!a", "Alice");
        dm.is_dm = true;
        let rooms = vec![
            dm,
            row("!b", "Team"),
            row("!c", "Ops"),
            invite("!d", "Zed", "Zed", true),
        ];
        let m = list_model(&rooms, Tab::People, "");
        assert_eq!((m.people, m.groups), (1, 2));
        assert_eq!(m.rows.len(), 1);
        assert_eq!(m.invites.len(), 1);
        let g = list_model(&rooms, Tab::Groups, "");
        assert_eq!(g.rows.len(), 2);
    }

    #[test]
    fn matrix_38_sort_unread_first_then_newest() {
        let mut a = row("!a", "a");
        a.last_ts = 100;
        let mut b = row("!b", "b");
        b.last_ts = 300;
        let mut c = row("!c", "c");
        c.last_ts = 50;
        c.unread = 2;
        let z = row("!z", "z");
        let m = list_model(&[a, b, c, z], Tab::Groups, "");
        let ids: Vec<&str> = m.rows.iter().map(|r| r.room_id.as_str()).collect();
        assert_eq!(ids, ["!c", "!b", "!a", "!z"]);
    }

    #[test]
    fn matrix_39_filter_is_case_insensitive_and_covers_invites_not_counts() {
        let rooms = vec![
            row("!a", "Alpha Team"),
            row("!b", "beta"),
            invite("!i", "ALPHA club", "", false),
        ];
        let m = list_model(&rooms, Tab::Groups, "alpha");
        assert_eq!(m.rows.len(), 1);
        assert_eq!(m.invites.len(), 1);
        // the tab counts are not filtered
        assert_eq!(m.groups, 2);
        assert!(matches_filter("anything", ""));
    }

    #[test]
    fn matrix_40_invite_second_line() {
        assert_eq!(
            invite_line(&invite("!1", "Room", "Bob", false)),
            "Invited by Bob"
        );
        assert_eq!(
            invite_line(&invite("!1", "Room", "", false)),
            "You were invited"
        );
        assert_eq!(
            invite_line(&invite("!1", "Bob", "Bob", true)),
            "Wants to chat with you"
        );
        assert_eq!(
            invite_line(&invite("!1", "Bob", "", true)),
            "Wants to chat with you"
        );
        assert_eq!(
            invite_line(&invite("!1", "Chat", "Bob", true)),
            "Bob wants to chat with you"
        );
    }

    #[test]
    fn matrix_04_badge_counts_unread_and_invites() {
        let mut a = row("!a", "a");
        a.unread = 3;
        let mut b = row("!b", "b");
        b.unread = 4;
        let i = invite("!i", "x", "", false);
        assert_eq!(unread_total(&[a, b, i]), 8);
        assert_eq!(texts::bar_badge(100).as_deref(), Some("99+"));
        assert_eq!(texts::bar_badge(0), None);
        assert_eq!(
            texts::tray_tooltip(1),
            "Pixel Agents \u{2014} 1 new message"
        );
        assert_eq!(
            texts::tray_tooltip(7),
            "Pixel Agents \u{2014} 7 new messages"
        );
        assert_eq!(texts::tray_tooltip(0), "Pixel Agents");
    }

    #[test]
    fn matrix_47_rail_caps_at_100_and_keeps_the_open_room() {
        let rooms: Vec<RoomRowVm> = (0..150)
            .map(|i| {
                let mut r = row(&format!("!{i:03}"), &format!("r{i}"));
                r.last_ts = 1000 - i;
                r
            })
            .collect();
        let rl = rail(&rooms, "!140");
        assert_eq!(rl.squares.len(), RAIL_MAX);
        assert_eq!(rl.squares.last().unwrap().room_id, "!140");
        assert_eq!(rl.squares[0].room_id, "!000");
        let rl = rail(&rooms, "!005");
        assert_eq!(rl.squares.len(), RAIL_MAX);
        assert!(rl.squares.iter().any(|r| r.room_id == "!005"));
    }

    #[test]
    fn matrix_47_rail_hidden_and_invite_square() {
        let one = vec![row("!a", "a")];
        assert!(rail(&one, "!a").hidden);
        let with_invite = vec![row("!a", "a"), invite("!i", "x", "", false)];
        let r = rail(&with_invite, "!a");
        assert!(!r.hidden);
        assert_eq!(r.invites, 1);
        assert_eq!(texts::invitations_show(1), "1 invitation \u{2014} show");
        assert_eq!(texts::invitations_show(3), "3 invitations \u{2014} show");
        assert_eq!(rail_count(12), "9+");
        let mut u = row("!u", "Room");
        u.unread = 4;
        assert_eq!(rail_label(&u), "Room \u{2014} 4 unread");
    }
}
