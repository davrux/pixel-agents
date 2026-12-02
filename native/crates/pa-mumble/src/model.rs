//! The roster: channels and users merged from the server's deltas, and what a view needs to draw
//! them (MUMBLE-15, MUMBLE-16, MUMBLE-22).

use std::collections::{BTreeMap, BTreeSet};

/// Murmur's per-channel ACL bits (`ChanACL::Perm`), as they arrive in a permission answer. The
/// whole table is here although only `LISTEN` (and `WRITE` as the blanket grant) is read: a
/// bitfield checked against a partial list is a trap for whoever adds the next check.
pub mod perm {
    /// Write: Murmur's blanket grant, counts for any bit.
    pub const WRITE: u32 = 0x1;
    /// Traverse.
    pub const TRAVERSE: u32 = 0x2;
    /// Enter.
    pub const ENTER: u32 = 0x4;
    /// Speak.
    pub const SPEAK: u32 = 0x8;
    /// Mute and deafen others.
    pub const MUTE_DEAFEN: u32 = 0x10;
    /// Move others.
    pub const MOVE: u32 = 0x20;
    /// Make channels.
    pub const MAKE_CHANNEL: u32 = 0x40;
    /// Link channels.
    pub const LINK_CHANNEL: u32 = 0x80;
    /// Whisper.
    pub const WHISPER: u32 = 0x100;
    /// Text message.
    pub const TEXT_MESSAGE: u32 = 0x200;
    /// Make temporary channels.
    pub const MAKE_TEMP_CHANNEL: u32 = 0x400;
    /// Listen (ChannelListener, Mumble 1.4).
    pub const LISTEN: u32 = 0x800;
    /// Root only: kick.
    pub const KICK: u32 = 0x1_0000;
    /// Root only: ban.
    pub const BAN: u32 = 0x2_0000;
    /// Root only: register others.
    pub const REGISTER: u32 = 0x4_0000;
    /// Root only: register oneself.
    pub const SELF_REGISTER: u32 = 0x8_0000;
    /// Root only: reset user content.
    pub const RESET_USER_CONTENT: u32 = 0x10_0000;
}

/// A channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    /// Id.
    pub id: u32,
    /// Parent (the root names itself; a delta that never named a parent leaves 0).
    pub parent: u32,
    /// Name (`channel <id>` until the server names it).
    pub name: String,
    /// Description, when the server sent one in full.
    pub description: Option<String>,
    /// Position among siblings.
    pub position: i32,
}

/// A user. Every field a delta leaves out keeps its previous value, never a default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// Session id.
    pub session: u32,
    /// Display name (`user <session>` until the server names them).
    pub name: String,
    /// The channel they are in.
    pub channel: u32,
    /// Self-muted.
    pub self_mute: bool,
    /// Self-deafened.
    pub self_deaf: bool,
    /// Muted by an admin.
    pub mute: bool,
    /// Deafened by an admin.
    pub deaf: bool,
    /// Suppressed by the server.
    pub suppress: bool,
    /// Present once the server reports a registered account.
    pub user_id: Option<u32>,
    /// Channels they have an ear in, in the order the ears were placed.
    pub listening: Vec<u32>,
}

impl User {
    /// Whether the server knows this user as a registered account.
    pub fn registered(&self) -> bool {
        self.user_id.is_some()
    }
}

/// Everything a view needs to draw the server it is on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Roster {
    /// Channels in the order the server announced them.
    pub channels: Vec<Channel>,
    /// Users in the order the server announced them.
    pub users: Vec<User>,
    /// Sessions that are talking right now (we are in it while our mic is on and the gate open).
    pub talking: BTreeSet<u32>,
    /// Our session id; 0 before the sync.
    pub me: u32,
    /// The server's welcome text, kept but never shown (MUMBLE-26).
    pub welcome: Option<String>,
    /// What we may do per channel (the ACL bitfield), for the channels the server has answered.
    pub permissions: BTreeMap<u32, u32>,
}

impl Roster {
    /// A channel by id.
    pub fn channel(&self, id: u32) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }

    /// A user by session.
    pub fn user(&self, session: u32) -> Option<&User> {
        self.users.iter().find(|u| u.session == session)
    }

    /// Our own user.
    pub fn me_user(&self) -> Option<&User> {
        self.user(self.me)
    }

    /// Whether we have an ear in `id`. Read from the roster rather than tracked separately: the
    /// server decides whether an ear was accepted.
    pub fn is_listening(&self, id: u32) -> bool {
        self.me_user().is_some_and(|u| u.listening.contains(&id))
    }

    /// Whether one ACL bit is granted in a channel. Write is the blanket grant, so it counts for
    /// any bit. Unknown is false: better a control that appears a round trip late than one that
    /// is there and refused. The server stays the authority either way.
    pub fn allowed(&self, id: u32, bit: u32) -> bool {
        self.permissions
            .get(&id)
            .is_some_and(|p| p & (bit | perm::WRITE) != 0)
    }

    /// May we place an ear in this channel? Never in our own: we already listen to that one.
    pub fn can_listen(&self, id: u32, my_channel: u32) -> bool {
        id != my_channel && self.allowed(id, perm::LISTEN)
    }

    /// The channels in tree order: roots (a channel whose parent is itself or unknown) by
    /// position then name, then depth first, children by position then name. A cycle that holds
    /// no such root is never reached. Each entry is `(channel, depth)`.
    pub fn walk(&self) -> Vec<(&Channel, usize)> {
        let ids: BTreeSet<u32> = self.channels.iter().map(|c| c.id).collect();
        let mut by_parent: BTreeMap<u32, Vec<&Channel>> = BTreeMap::new();
        let mut roots: Vec<&Channel> = Vec::new();
        for c in &self.channels {
            if c.id == c.parent || !ids.contains(&c.parent) {
                roots.push(c);
            } else {
                by_parent.entry(c.parent).or_default().push(c);
            }
        }
        let order = |a: &&Channel, b: &&Channel| {
            a.position
                .cmp(&b.position)
                .then_with(|| locale_compare(&a.name, &b.name))
        };
        roots.sort_by(order);
        for list in by_parent.values_mut() {
            list.sort_by(order);
        }
        // Depth first with an explicit stack: the depth is whatever chain of parents the SERVER
        // announced (Murmur's own limit is configurable), so recursion here would let a hostile or
        // misconfigured server overflow a worker's stack, on every roster event.
        let mut out = Vec::with_capacity(self.channels.len());
        let mut seen = BTreeSet::new();
        let mut stack: Vec<(&Channel, usize)> = Vec::new();
        for r in roots.into_iter().rev() {
            stack.push((r, 0));
        }
        // Roots were pushed last-first so the first root is popped first.
        while let Some((c, depth)) = stack.pop() {
            if !seen.insert(c.id) {
                continue;
            }
            out.push((c, depth));
            if let Some(kids) = by_parent.get(&c.id) {
                for k in kids.iter().rev() {
                    stack.push((k, depth + 1));
                }
            }
        }
        out
    }
}

/// An approximation of `String.prototype.localeCompare` for names: case-insensitive first, then
/// lower case before upper (as ICU orders them). It decides only the order rows are listed in.
pub fn locale_compare(a: &str, b: &str) -> std::cmp::Ordering {
    let fold = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<String>();
    fold(a).cmp(&fold(b)).then_with(|| {
        // lower case sorts before upper case at the tertiary level
        b.cmp(a)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(id: u32, parent: u32, name: &str, position: i32) -> Channel {
        Channel {
            id,
            parent,
            name: name.into(),
            description: None,
            position,
        }
    }

    #[test]
    fn mumble_22_walk_order_and_cycles() {
        let r = Roster {
            channels: vec![
                ch(0, 0, "Root", 0),
                ch(2, 0, "beta", 1),
                ch(1, 0, "Alpha", 1),
                ch(3, 1, "child", 0),
                ch(9, 8, "x", 0),
                ch(8, 9, "y", 0),
                ch(7, 99, "orphan", -5),
            ],
            ..Default::default()
        };
        let names: Vec<(&str, usize)> = r
            .walk()
            .into_iter()
            .map(|(c, d)| (c.name.as_str(), d))
            .collect();
        // Roots by position then name: orphan (-5), Root (0). The 8<->9 cycle has no root.
        assert_eq!(
            names,
            vec![
                ("orphan", 0),
                ("Root", 0),
                ("Alpha", 1),
                ("child", 2),
                ("beta", 1)
            ]
        );
    }

    #[test]
    fn mumble_15_a_very_deep_channel_chain_does_not_exhaust_the_stack() {
        // 200 000 nested channels: a recursive walk dies on a 2 MiB worker stack long before this.
        let n = 200_000u32;
        let mut channels = vec![ch(0, 0, "Root", 0)];
        channels.extend((1..n).map(|i| ch(i, i - 1, "c", 0)));
        let r = Roster {
            channels,
            ..Default::default()
        };
        let walked = r.walk();
        assert_eq!(walked.len(), n as usize);
        assert_eq!(walked[0].1, 0);
        assert_eq!(walked[n as usize - 1].1, n as usize - 1);
    }

    #[test]
    fn mumble_22_write_is_the_blanket_grant() {
        let mut r = Roster::default();
        r.permissions.insert(1, perm::WRITE);
        r.permissions.insert(2, perm::LISTEN);
        r.permissions.insert(3, perm::TRAVERSE);
        assert!(r.allowed(1, perm::LISTEN));
        assert!(r.allowed(2, perm::LISTEN));
        assert!(!r.allowed(3, perm::LISTEN));
        assert!(!r.allowed(4, perm::LISTEN), "unknown is false");
        assert!(!r.can_listen(2, 2), "never in our own channel");
        assert!(r.can_listen(2, 1));
    }
}
