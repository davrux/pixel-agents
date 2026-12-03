//! Small text rules shared with `@pixel/shared` (`protocol.ts`).

/// `MAX_NAME_LEN`.
pub const MAX_NAME_LEN: usize = 32;

/// `cleanName`: whitespace runs collapse to one space, trimmed, at most `max` UTF-16 code units —
/// never cutting a character in half (the TypeScript drops a lone surrogate, which is the same).
pub fn clean_name(input: &str, max: usize) -> String {
    let collapsed = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    let mut units = 0;
    for c in collapsed.chars() {
        units += c.len_utf16();
        if units > max {
            break;
        }
        out.push(c);
    }
    // A cut may leave a trailing space that the TypeScript would keep too (it trims first).
    out
}

/// Minimal HTML escaping for the few strings a server-rendered page interpolates.
pub fn escape_html(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

/// URL-safe base64 of `n` random bytes (`crypto.randomBytes(n).toString('base64url')`).
pub fn random_b64url(n: usize) -> String {
    use base64::Engine;
    use rand::RngCore;
    let mut b = vec![0u8; n];
    rand::rng().fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// Lower-case hex.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_name_like_typescript() {
        assert_eq!(clean_name("  a \t b\n\u{a0}c ", 32), "a b c");
        assert_eq!(clean_name(&"x".repeat(40), 32).len(), 32);
        // An emoji is two UTF-16 units: a cap of 3 after "ab" drops it rather than halving it.
        assert_eq!(clean_name("ab\u{1F600}", 3), "ab");
    }
}
