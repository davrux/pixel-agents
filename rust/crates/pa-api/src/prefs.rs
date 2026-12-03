//! The id tables a stored preference is validated against, mirrored from `@pixel/shared`:
//! `office/effects.ts` (`WARP_STYLES`), `office/race/helmets.ts` (`HELMETS`) and
//! `office/race/kartSpec.ts` (`KART_SPECS`). A pref row is reachable by a restore or a hand edit,
//! so it is checked on the way out as well as on the way in.
//!
//! These are copies of shared tables, kept here so this crate stays free of the world crates;
//! when `pa-world` grows the same tables, these should read from there instead.

pub const WARP_STYLE_IDS: &[&str] = &["matrix", "beam", "phoenix", "implode", "smoke", "fold"];

const HELMET_SHELLS: &[&str] = &[
    "cherry", "midnight", "sun", "moss", "amber", "plum", "lagoon", "blossom", "chalk", "soot", "rust", "mint",
];
const HELMET_PATTERNS: &[&str] = &["plain", "stripe", "twin", "halves", "spots"];

pub const KART_SPEC_IDS: &[&str] = &["balanced", "sprinter", "gripper"];
pub const DEFAULT_KART_SPEC: &str = "balanced";

pub fn is_warp_style_id(id: &str) -> bool {
    WARP_STYLE_IDS.contains(&id)
}

/// The empty string counts: it is the derived default ("the colours of my own head").
pub fn is_helmet_id(id: &str) -> bool {
    id.is_empty()
        || id
            .split_once('-')
            .is_some_and(|(s, p)| HELMET_SHELLS.contains(&s) && HELMET_PATTERNS.contains(&p))
}

pub fn is_kart_spec_id(id: &str) -> bool {
    KART_SPEC_IDS.contains(&id)
}
