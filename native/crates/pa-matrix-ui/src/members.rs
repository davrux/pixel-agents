//! The member snapshot of the members view (MATRIX-84) and the room info facts (MATRIX-86).

use pa_matrix_model::compat::collate::locale_compare;

use crate::texts;

/// One member of the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberVm {
    /// MXID.
    pub user_id: String,
    /// Display name in this room (MXID when none).
    pub display_name: String,
    /// Picture.
    pub avatar_mxc: Option<String>,
    /// Invited rather than joined.
    pub invited: bool,
}

/// Joined before invited, then by display name (`localeCompare`).
pub fn sort_members(members: &mut [MemberVm]) {
    members.sort_by(|a, b| {
        a.invited
            .cmp(&b.invited)
            .then_with(|| locale_compare(&a.display_name, &b.display_name))
    });
}

/// `m.room.history_visibility`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum History {
    /// Anyone can read.
    WorldReadable,
    /// Members see all.
    Shared,
    /// From the invite.
    Invited,
    /// From the join.
    Joined,
}

/// Everything the info view reads (`MxRoomInfo`).
#[derive(Debug, Clone, PartialEq)]
pub struct RoomInfoVm {
    /// Name.
    pub name: String,
    /// Picture.
    pub avatar_mxc: Option<String>,
    /// Topic, `None` when absent or empty.
    pub topic: Option<String>,
    /// A direct message.
    pub is_direct: bool,
    /// Encrypted.
    pub encrypted: bool,
    /// Joined members.
    pub joined_count: u32,
    /// Invited members.
    pub invited_count: u32,
    /// History visibility.
    pub history: History,
    /// The room never set it (matrix default `shared`).
    pub history_defaulted: bool,
}

/// One row of the privacy block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    /// The icon.
    pub icon: &'static str,
    /// The headline.
    pub head: &'static str,
    /// The sentence.
    pub detail: &'static str,
    /// Notes under it.
    pub notes: Vec<&'static str>,
}

/// The encryption and history facts (matrix.md 3.10).
pub fn info_facts(info: &RoomInfoVm) -> Vec<Fact> {
    let enc = if info.encrypted {
        Fact {
            icon: "\u{1f512}",
            head: "End-to-end encrypted",
            detail: "Only the people in this chat can read what is said here \u{2014} the homeserver keeps the messages, but not the keys.",
            notes: vec![],
        }
    } else {
        Fact {
            icon: "\u{1f513}",
            head: "Not encrypted",
            detail: "Whoever runs the homeserver can read what is said here.",
            notes: vec![],
        }
    };
    let (icon, head, detail) = match info.history {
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
    let mut hist = Fact {
        icon,
        head,
        detail,
        notes: vec![],
    };
    if info.history_defaulted {
        hist.notes.push(texts::HISTORY_DEFAULTED);
    }
    if info.encrypted && info.history != History::Joined {
        hist.notes.push(texts::HISTORY_NEEDS_KEYS);
    }
    vec![enc, hist]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, name: &str, invited: bool) -> MemberVm {
        MemberVm {
            user_id: id.into(),
            display_name: name.into(),
            avatar_mxc: None,
            invited,
        }
    }

    #[test]
    fn matrix_84_members_joined_first_then_by_name() {
        let mut v = vec![
            m("@z:x", "Zed", false),
            m("@b:x", "bob", true),
            m("@a:x", "alice", false),
            m("@c:x", "Carl", true),
        ];
        sort_members(&mut v);
        let ids: Vec<&str> = v.iter().map(|m| m.user_id.as_str()).collect();
        assert_eq!(ids, ["@a:x", "@z:x", "@b:x", "@c:x"]);
    }

    fn info(encrypted: bool, history: History, defaulted: bool) -> RoomInfoVm {
        RoomInfoVm {
            name: "r".into(),
            avatar_mxc: None,
            topic: None,
            is_direct: false,
            encrypted,
            joined_count: 2,
            invited_count: 0,
            history,
            history_defaulted: defaulted,
        }
    }

    #[test]
    fn matrix_86_facts_and_notes() {
        let f = info_facts(&info(true, History::Shared, true));
        assert_eq!(f[0].head, "End-to-end encrypted");
        assert_eq!(f[1].head, "New members see the whole history");
        assert_eq!(f[1].notes.len(), 2);
        let f = info_facts(&info(false, History::Joined, false));
        assert_eq!(f[0].head, "Not encrypted");
        assert!(f[1].notes.is_empty());
        let f = info_facts(&info(true, History::Joined, false));
        assert!(f[1].notes.is_empty());
    }

    #[test]
    fn matrix_86_member_line() {
        assert_eq!(texts::member_line(true, 2, 0), "Direct message");
        assert_eq!(texts::member_line(false, 1, 0), "1 member");
        assert_eq!(texts::member_line(false, 4, 1), "4 members, 1 invited");
    }
}
