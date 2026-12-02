//! `Intl.Collator()` with the default (root) locale, as far as user ids, names and room names need
//! it (matrix.md MATRIX-38 ties, MATRIX-52 reader order, §3.8 member order): the Unicode
//! Collation Algorithm's three levels over the root collation's order of ASCII punctuation,
//! digits and Latin letters, with accents as the secondary and case as the tertiary difference.
//! Characters outside that repertoire sort after every letter by code point, which is a recorded
//! deviation (DEV-MXM-01): ICU knows tens of thousands of them.

use std::cmp::Ordering;

use unicode_normalization::UnicodeNormalization;

/// CLDR root order of the ASCII punctuation and symbols, lowest first.
const PUNCT: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

#[derive(Clone, Copy)]
struct Key {
    primary: u32,
    secondary: u32,
    tertiary: u8,
}

fn primary_of(c: char) -> (u32, u8) {
    if c.is_whitespace() {
        return (1 + (c as u32 & 0xff), 0);
    }
    if let Some(i) = PUNCT.find(c) {
        return (0x100 + i as u32, 0);
    }
    if c.is_ascii_digit() {
        return (0x200 + (c as u32 - '0' as u32), 0);
    }
    if c.is_ascii_alphabetic() {
        let lower = c.to_ascii_lowercase();
        return (
            0x300 + (lower as u32 - 'a' as u32),
            u8::from(c.is_ascii_uppercase()),
        );
    }
    (0x1_0000 + c as u32, 0)
}

fn keys(s: &str) -> Vec<Key> {
    let mut out: Vec<Key> = Vec::new();
    // ß expands to "ss" with a tertiary difference.
    let expanded: String = s
        .chars()
        .flat_map(|c| if c == 'ß' { vec!['s', 's'] } else { vec![c] })
        .collect();
    for c in expanded.nfd() {
        if ('\u{0300}'..='\u{036f}').contains(&c) {
            if let Some(last) = out.last_mut() {
                last.secondary = last.secondary * 0x400 + (c as u32 - 0x2ff);
            }
            continue;
        }
        let (primary, tertiary) = primary_of(c);
        out.push(Key {
            primary,
            secondary: 0,
            tertiary,
        });
    }
    out
}

/// Compares two strings the way `new Intl.Collator().compare` does for the supported repertoire.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (ka, kb) = (keys(a), keys(b));
    let p = ka
        .iter()
        .map(|k| k.primary)
        .cmp(kb.iter().map(|k| k.primary));
    if p != Ordering::Equal {
        return p;
    }
    let s = ka
        .iter()
        .map(|k| k.secondary)
        .cmp(kb.iter().map(|k| k.secondary));
    if s != Ordering::Equal {
        return s;
    }
    ka.iter()
        .map(|k| k.tertiary)
        .cmp(kb.iter().map(|k| k.tertiary))
}

/// `String.prototype.localeCompare` in the default locale: the same collation.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    compare(a, b)
}
