//! Room and member display names exactly as matrix-js-sdk 42.2 computes them (matrix.md §3.8,
//! MATRIX-43): `Room.calculateRoomName`, `RoomMember` name disambiguation and the room state's
//! display-name cache. The Rust `matrix-sdk` computes all of this differently; the model never
//! relies on its names.

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;

use super::collate;
use super::unhomoglyph_data::TABLE;

/// One member event of a room's state: what the name algorithms read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberEvent {
    /// The member's user id (the state key).
    pub user_id: String,
    /// `content.membership` (`join`, `invite`, `leave`, `ban`, `knock`, ...).
    pub membership: String,
    /// `content.displayname` when it is a string; `None` for absent, `null` or any other type.
    pub displayname: Option<String>,
}

/// JavaScript's `\s`: the ECMAScript WhiteSpace and LineTerminator set.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// The characters `removeHiddenChars` strips: U+2000-200F, U+202A-202F, U+0300-036F, U+FEFF, U+061C, U+2800,
/// U+2062-2063 and JavaScript whitespace.
fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{2000}'..='\u{200f}'
        | '\u{202a}'..='\u{202f}'
        | '\u{0300}'..='\u{036f}'
        | '\u{feff}'
        | '\u{061c}'
        | '\u{2800}'
        | '\u{2062}'..='\u{2063}')
        || is_js_space(c)
}

/// matrix-js-sdk `removeHiddenChars`: NFD, drop hidden and whitespace characters, then replace
/// look-alike glyphs (`unhomoglyph`).
pub fn remove_hidden_chars(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.nfd() {
        if is_hidden(c) {
            continue;
        }
        match TABLE.binary_search_by_key(&c, |(k, _)| *k) {
            Ok(i) => out.push_str(TABLE[i].1),
            Err(_) => out.push(c),
        }
    }
    out
}

/// matrix-js-sdk `removeDirectionOverrideChars`: drops U+202D and U+202E.
pub fn remove_direction_override_chars(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{202d}' | '\u{202e}'))
        .collect()
}

/// `/@.+:.+/` on a JS string: an `@`, at least one non-terminator, a `:` after it, at least one
/// more non-terminator.
fn looks_like_mxid(s: &str) -> bool {
    let is_term = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c != '@' {
            continue;
        }
        // `.+` right after `@`, then a `:` that is followed by `.+`.
        let mut j = i + 1;
        if j >= chars.len() || is_term(chars[j]) {
            continue;
        }
        j += 1;
        while j < chars.len() && !is_term(chars[j]) {
            if chars[j] == ':' && j + 1 < chars.len() && !is_term(chars[j + 1]) {
                return true;
            }
            j += 1;
        }
    }
    false
}

/// `/[U+200E U+200F U+202A-U+202F]/`.
fn has_ltr_rtl(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202f}'))
}

/// `calculateDisplayName` of `room-member.js`: the name a member shows, given the raw display name
/// and whether it must be disambiguated.
pub fn member_name(user_id: &str, displayname: Option<&str>, disambiguate: bool) -> String {
    let dn = displayname.unwrap_or("");
    if dn.is_empty() || dn == user_id {
        return user_id.to_owned();
    }
    if disambiguate {
        return format!("{} ({})", remove_direction_override_chars(dn), user_id);
    }
    if remove_hidden_chars(dn).is_empty() {
        return user_id.to_owned();
    }
    remove_direction_override_chars(dn)
}

/// The room state's display-name cache and every member's resulting name.
#[derive(Debug, Clone, Default)]
pub struct MemberNames {
    names: HashMap<String, String>,
    disambiguated: HashMap<String, bool>,
}

impl MemberNames {
    /// Names for the given members. The result does not depend on their order: matrix-js-sdk
    /// recalculates every affected member when a display name changes.
    pub fn new(members: &[MemberEvent]) -> MemberNames {
        // displayNameToUserIds: stripped display name -> user ids (any membership).
        let mut by_name: HashMap<String, Vec<&str>> = HashMap::new();
        for m in members {
            if let Some(dn) = m.displayname.as_deref() {
                let stripped = remove_hidden_chars(dn);
                if !stripped.is_empty() {
                    by_name.entry(stripped).or_default().push(&m.user_id);
                }
            }
        }
        let mut names = HashMap::new();
        let mut disambiguated = HashMap::new();
        for m in members {
            let dn = m.displayname.as_deref().unwrap_or("");
            let dis = should_disambiguate(&m.user_id, dn, &by_name);
            names.insert(m.user_id.clone(), member_name(&m.user_id, Some(dn), dis));
            disambiguated.insert(m.user_id.clone(), dis);
        }
        MemberNames {
            names,
            disambiguated,
        }
    }

    /// The member's name, or `None` when the room has no such member.
    pub fn get(&self, user_id: &str) -> Option<&str> {
        self.names.get(user_id).map(String::as_str)
    }

    /// The member's name, the user id for an unknown member (`room.getMember(id)?.name ?? id`).
    pub fn name_or_id(&self, user_id: &str) -> String {
        self.get(user_id).unwrap_or(user_id).to_owned()
    }

    /// Whether the member's name carries the `(@user:server)` suffix.
    pub fn is_disambiguated(&self, user_id: &str) -> bool {
        self.disambiguated.get(user_id).copied().unwrap_or(false)
    }
}

fn should_disambiguate(user_id: &str, dn: &str, by_name: &HashMap<String, Vec<&str>>) -> bool {
    if dn.is_empty() || dn == user_id {
        return false;
    }
    let stripped = remove_hidden_chars(dn);
    if stripped.is_empty() {
        return false;
    }
    if looks_like_mxid(&stripped) {
        return true;
    }
    if has_ltr_rtl(dn) {
        return true;
    }
    by_name
        .get(&stripped)
        .is_some_and(|ids| ids.iter().any(|u| *u != user_id))
}

/// Everything `Room.calculateRoomName` reads.
#[derive(Debug, Clone, Default)]
pub struct RoomNameInput {
    /// `m.room.name` `content.name` when it is a non-empty string.
    pub explicit_name: Option<String>,
    /// `m.room.canonical_alias` `content.alias` when it is a non-empty string.
    pub canonical_alias: Option<String>,
    /// The summary's heroes, own id removed; `None` when no summary ever carried heroes (the JS
    /// field is `null` then, and an empty list is a different, truthy, state).
    pub heroes: Option<Vec<String>>,
    /// Joined member count (the summary's, else counted from the members).
    pub joined: u32,
    /// Invited member count (the summary's, else counted from the members).
    pub invited: u32,
    /// Every member event of the room state, in the order matrix-js-sdk first saw them.
    pub members: Vec<MemberEvent>,
    /// `io.element.functional_members` `service_members`.
    pub functional: Vec<String>,
    /// `display_name` of every `m.room.third_party_invite` state event; `None` for one without.
    pub third_party_invites: Vec<Option<String>>,
    /// Our own user id.
    pub own_user: String,
    /// Our own membership of the room (`join`, `invite`, ...).
    pub own_membership: String,
}

/// `memberNamesToRoomName(names, count)`.
fn names_to_room_name(names: &[String], count: i64) -> String {
    let without_me = count - 1;
    if names.is_empty() {
        "Empty room".to_owned()
    } else if names.len() == 1 && without_me <= 1 {
        names[0].clone()
    } else if names.len() == 2 && without_me <= 2 {
        format!("{} and {}", names[0], names[1])
    } else if without_me > 1 {
        format!("{} and {} others", names[0], without_me)
    } else {
        format!("{} and 1 other", names[0])
    }
}

/// `Room.calculateRoomName(myUserId)`.
pub fn room_name(i: &RoomNameInput) -> String {
    if let Some(n) = i.explicit_name.as_deref().filter(|n| !n.is_empty()) {
        return n.to_owned();
    }
    if let Some(a) = i.canonical_alias.as_deref().filter(|a| !a.is_empty()) {
        return a.to_owned();
    }
    let names = MemberNames::new(&i.members);
    let mut invite_join = i64::from(i.joined) + i64::from(i.invited) - 1;
    let mut other_names: Vec<String> = Vec::new();
    if let Some(heroes) = &i.heroes {
        for h in heroes {
            if i.functional.contains(h) {
                invite_join -= 1;
                continue;
            }
            other_names.push(names.name_or_id(h));
        }
    } else {
        let mut others: Vec<&MemberEvent> = i
            .members
            .iter()
            .filter(|m| {
                m.user_id != i.own_user && (m.membership == "invite" || m.membership == "join")
            })
            .collect();
        others.retain(|m| {
            if i.functional.contains(&m.user_id) {
                invite_join -= 1;
                false
            } else {
                true
            }
        });
        others.sort_by(|a, b| collate::compare(&a.user_id, &b.user_id));
        others.truncate(5);
        other_names = others
            .iter()
            .map(|m| names.name_or_id(&m.user_id))
            .collect();
    }
    if invite_join != 0 {
        return names_to_room_name(&other_names, invite_join);
    }
    if i.own_membership == "join" && !i.third_party_invites.is_empty() {
        let tp: Vec<String> = i
            .third_party_invites
            .iter()
            .map(|n| n.clone().unwrap_or_else(|| "undefined".to_owned()))
            .collect();
        let count = tp.len() as i64 + 1;
        return format!("Inviting {}", names_to_room_name(&tp, count));
    }
    let mut left = other_names;
    if left.is_empty() {
        left = i
            .members
            .iter()
            .filter(|m| {
                m.user_id != i.own_user && m.membership != "invite" && m.membership != "join"
            })
            .map(|m| names.name_or_id(&m.user_id))
            .collect();
    }
    if left.is_empty() {
        "Empty room".to_owned()
    } else {
        let count = left.len() as i64 + 1;
        format!("Empty room (was {})", names_to_room_name(&left, count))
    }
}

/// Whether the room's avatar falls back to the other member (`Room.getAvatarFallbackMember`,
/// MATRIX-44): the user id of that member.
pub fn avatar_fallback_member(i: &RoomNameInput) -> Option<String> {
    let nonfunctional_count = i
        .members
        .iter()
        .filter(|m| {
            (m.membership == "join" || m.membership == "invite")
                && !i.functional.contains(&m.user_id)
        })
        .count();
    if nonfunctional_count > 2 {
        return None;
    }
    let heroes: Vec<&String> = i
        .heroes
        .iter()
        .flatten()
        .filter(|h| !i.functional.contains(h))
        .collect();
    if !heroes.is_empty() {
        for h in &heroes {
            if i.members.iter().any(|m| &m.user_id == *h) {
                return Some((*h).clone());
            }
        }
    }
    let nonfunctional: Vec<&MemberEvent> = i
        .members
        .iter()
        .filter(|m| !i.functional.contains(&m.user_id))
        .collect();
    if nonfunctional.len() <= 2
        && let Some(m) = nonfunctional.iter().find(|m| m.user_id != i.own_user)
    {
        return Some(m.user_id.clone());
    }
    None
}
