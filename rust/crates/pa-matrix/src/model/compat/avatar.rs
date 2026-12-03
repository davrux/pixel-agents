//! Avatar placeholders (MATRIX-44, matrixSkin.ts:15-117): the tint of the ring and the initials in
//! the square. Both are pure functions of a string, so a person always looks the same.
//!
//! Ported from `native/crates/pa-matrix-model/src/compat/avatar.rs`.

use crate::model::text::{is_js_space, js_trim};

/// The eight hues of the chrome (`MX_AVATAR_TINTS`).
pub const TINTS: [&str; 8] = [
    "#c51a1b", "#7c2634", "#a86a2e", "#5aa348", "#4998c0", "#e7da00", "#37342f", "#818586",
];

/// `avatarTint(seed)`: FNV-1a 32 over the UTF-16 code units, folded into [`TINTS`].
pub fn avatar_tint(seed: &str) -> &'static str {
    let mut h: u32 = 0x811c_9dc5;
    for unit in seed.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(0x0100_0193);
    }
    TINTS[(h % TINTS.len() as u32) as usize]
}

/// `initialsOf(label)`: one leading sigil stripped, the first `[A-Za-z0-9]` of each of the first
/// two words, else the first one anywhere, else `?`; at most two characters, upper-cased.
pub fn initials_of(label: &str) -> String {
    let unsigiled = label.strip_prefix(['@', '#', '!']).unwrap_or(label);
    let stripped = js_trim(unsigiled);
    if stripped.is_empty() {
        return "?".to_owned();
    }
    let first_alnum = |s: &str| s.chars().find(char::is_ascii_alphanumeric);
    let mut out = String::new();
    for w in stripped.split(is_js_space).filter(|w| !w.is_empty()).take(2) {
        if let Some(c) = first_alnum(w) {
            out.push(c);
        }
    }
    if out.is_empty() {
        out.push(first_alnum(stripped).unwrap_or('?'));
    }
    out.chars().take(2).collect::<String>().to_uppercase()
}
