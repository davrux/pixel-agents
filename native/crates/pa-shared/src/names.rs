//! Identity helpers and string hygiene (SHAREDLOGIC-02, -03, and the zone-id rules of -01).
//! TS: `shared/src/protocol.ts:242-346`, `OfficeScene.ts` (`isZoneId`, `migrateSkin`).

use crate::consts::{DEFAULT_ZONE, PLAYER_AVATAR_SKIN_PREFIX};
use crate::js;

/// `cleanName` on UTF-16 code units, the form that can carry a lone surrogate
/// (`protocol.ts:257-265`): every run of JS whitespace becomes one ASCII space, the result is
/// trimmed, cut to `max` units, and a high surrogate left at the very end is dropped. The cut
/// happens after the trim, so it can leave a trailing space (3.02).
pub fn clean_name_utf16(input: &[u16], max: usize) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::with_capacity(input.len());
    let mut in_ws = false;
    for &u in input {
        if js::is_js_whitespace_unit(u) {
            in_ws = true;
        } else {
            if in_ws {
                out.push(u16::from(b' '));
            }
            in_ws = false;
            out.push(u);
        }
    }
    // A leading run collapsed to one space first; the trim removes it (and a trailing one).
    let start = out
        .iter()
        .position(|&u| u != u16::from(b' '))
        .unwrap_or(out.len());
    let end = out
        .iter()
        .rposition(|&u| u != u16::from(b' '))
        .map_or(start, |i| i + 1);
    let mut s: Vec<u16> = out[start..end.max(start)].to_vec();
    s.truncate(max);
    if s.last().is_some_and(|u| (0xD800..=0xDBFF).contains(u)) {
        s.pop();
    }
    s
}

/// `cleanName(input, max)` (SHAREDLOGIC-02). Input that is not a string is `""` in the TS; a
/// Rust caller simply passes `""`.
pub fn clean_name(input: &str, max: usize) -> String {
    let units: Vec<u16> = input.encode_utf16().collect();
    let cleaned = clean_name_utf16(&units, max);
    String::from_utf16_lossy(&cleaned)
}

/// `isPlayerAvatarSkin(id)`: `id.startsWith("pa:")`.
pub fn is_player_avatar_skin(id: &str) -> bool {
    id.starts_with(PLAYER_AVATAR_SKIN_PREFIX)
}

/// `playerAvatarSkinId(u)`: `"pa:" + u`.
pub fn player_avatar_skin_id(user: &str) -> String {
    format!("{PLAYER_AVATAR_SKIN_PREFIX}{user}")
}

/// `meetingSlug(name)` (`protocol.ts:331`): trim, lower-case, every run outside `[a-z0-9]`
/// becomes `-`, leading and trailing dashes go, at most 32 characters.
pub fn meeting_slug(name: Option<&str>) -> String {
    let lowered = js::trim(name.unwrap_or("")).to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut in_run = false;
    for c in lowered.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('-');
            in_run = true;
        }
    }
    let t = out.trim_matches('-');
    // Everything left is ASCII, so a byte cut is a character cut.
    t[..t.len().min(32)].to_owned()
}

/// `conferenceKey(name, col, row)`: `"n:" + slug` or `"p:{col},{row}"` (the identity both sides
/// use for a meeting room).
pub fn conference_key(name: Option<&str>, col: i32, row: i32) -> String {
    let slug = meeting_slug(name);
    if slug.is_empty() {
        format!("p:{col},{row}")
    } else {
        format!("n:{slug}")
    }
}

/// `conferenceLabel(name, col, row)`: the trimmed name, else `"Monitor ({col}, {row})"`.
pub fn conference_label(name: Option<&str>, col: i32, row: i32) -> String {
    let t = js::trim(name.unwrap_or(""));
    if t.is_empty() {
        format!("Monitor ({col}, {row})")
    } else {
        t.to_owned()
    }
}

/// `isZoneId(z)`: non-empty and `/^[a-z0-9-]{1,32}$/` (no trailing-newline allowance: JS `$`
/// without the `m` flag matches only at the very end).
pub fn is_zone_id(z: &str) -> bool {
    (1..=32).contains(&z.len())
        && z.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The zone a client opens (3.01): the first valid of the explicit request (CLI flag or deep
/// link), the persisted last zone, and [`DEFAULT_ZONE`].
pub fn resolve_zone(requested: Option<&str>, last: Option<&str>) -> String {
    requested
        .filter(|z| is_zone_id(z))
        .or_else(|| last.filter(|z| is_zone_id(z)))
        .unwrap_or(DEFAULT_ZONE)
        .to_owned()
}

/// `migrateSkin(raw)`: `char_<digits>` is kept, bare digits become `char_<digits>`, anything else
/// (including the empty string) is `None`. `\d` is ASCII-only in JS.
pub fn migrate_skin(raw: Option<&str>) -> Option<String> {
    let raw = raw?;
    if raw.is_empty() {
        return None;
    }
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if raw.strip_prefix("char_").is_some_and(all_digits) {
        return Some(raw.to_owned());
    }
    all_digits(raw).then(|| format!("char_{raw}"))
}

/// `zoneList` keep-old rule (3.39): a missing or empty list keeps the old one.
pub fn keep_zone_list<T>(old: Vec<T>, incoming: Option<Vec<T>>) -> Vec<T> {
    match incoming {
        Some(v) if !v.is_empty() => v,
        _ => old,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_name_collapses_trims_and_cuts_by_utf16() {
        assert_eq!(clean_name("  a \t\n b  ", 16), "a b");
        assert_eq!(clean_name("ab😀", 3), "ab");
        assert_eq!(clean_name("ab cd", 3), "ab ");
        assert_eq!(clean_name("a b", 2), "a ");
        assert_eq!(clean_name("\u{FEFF}x\u{FEFF}", 8), "x");
        assert_eq!(clean_name("\u{0085}x", 8), "\u{0085}x");
        let lone = [0x61u16, 0xD83D];
        assert_eq!(clean_name_utf16(&lone, 8), vec![0x61]);
        let low = [0x61u16, 0xDE00];
        assert_eq!(clean_name_utf16(&low, 8), vec![0x61, 0xDE00]);
    }

    #[test]
    fn slugs_and_labels() {
        assert_eq!(meeting_slug(Some("Standup Room!")), "standup-room");
        assert_eq!(meeting_slug(Some("  --A--B-- ")), "a-b");
        assert_eq!(meeting_slug(Some("ÄÖ")), "");
        assert_eq!(meeting_slug(None), "");
        assert_eq!(meeting_slug(Some(&"x".repeat(40))).len(), 32);
        assert_eq!(conference_key(Some("Stand Up"), 1, 2), "n:stand-up");
        assert_eq!(conference_key(Some(""), 1, 2), "p:1,2");
        assert_eq!(conference_label(Some("  "), 3, 4), "Monitor (3, 4)");
        assert_eq!(conference_label(Some(" Foo "), 3, 4), "Foo");
    }

    #[test]
    fn zones_and_skins() {
        assert!(is_zone_id("uponu") && is_zone_id("-") && !is_zone_id("x\n") && !is_zone_id(""));
        assert!(!is_zone_id(&"a".repeat(33)) && !is_zone_id("Uponu") && !is_zone_id("zöne"));
        assert_eq!(resolve_zone(Some("Bad"), Some("raceway")), "raceway");
        assert_eq!(resolve_zone(Some("monza"), Some("raceway")), "monza");
        assert_eq!(resolve_zone(None, None), "uponu");
        assert_eq!(migrate_skin(Some("3")).as_deref(), Some("char_3"));
        assert_eq!(migrate_skin(Some("char_12")).as_deref(), Some("char_12"));
        assert_eq!(migrate_skin(Some("char_")), None);
        assert_eq!(migrate_skin(Some("٣")), None);
        assert_eq!(migrate_skin(None), None);
        assert!(is_player_avatar_skin("pa:") && !is_player_avatar_skin("PA:x"));
        assert_eq!(player_avatar_skin_id("alice"), "pa:alice");
    }

    #[test]
    fn zone_list_keep_old() {
        assert_eq!(keep_zone_list(vec![1], Some(vec![])), vec![1]);
        assert_eq!(keep_zone_list(vec![1], None), vec![1]);
        assert_eq!(keep_zone_list(vec![1], Some(vec![2])), vec![2]);
    }
}
