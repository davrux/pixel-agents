//! JavaScript string and regular-expression semantics the ported code depends on.
//!
//! The TypeScript's patterns are written for a JavaScript engine: `\s` is a fixed set (it includes
//! U+FEFF and excludes U+0085), `\w` and `\d` are ASCII, `.` excludes the four line terminators.
//! [`rx`] translates a pattern written in that dialect into `fancy-regex` syntax, so the patterns in
//! this crate read like the originals and cannot silently drift to Unicode classes.
//!
//! Ported from `native/crates/pa-matrix-timeline/src/js.rs`.

use fancy_regex::Regex;

/// `\s` of a JavaScript regular expression (WhiteSpace and LineTerminator).
pub fn is_space(c: char) -> bool {
    crate::model::text::is_js_space(c)
}

/// `\w` of a JavaScript regular expression (no `u` flag): ASCII only.
pub fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `String.prototype.trim`.
pub fn trim(s: &str) -> &str {
    crate::model::text::js_trim(s)
}

/// UTF-16 length.
pub fn len16(s: &str) -> usize {
    crate::model::text::utf16_len(s)
}

const SPACE_RANGES: &str =
    "\\t\\n\\x0B\\x0C\\r \\x{A0}\\x{1680}\\x{2000}-\\x{200A}\\x{2028}\\x{2029}\\x{202F}\\x{205F}\\x{3000}\\x{FEFF}";
const WORD_RANGES: &str = "A-Za-z0-9_";
const LINE_TERMINATORS: &str = "\\n\\r\\x{2028}\\x{2029}";

/// Translates a JavaScript-dialect pattern (`\s \S \w \W \d .` with their JavaScript meanings) to
/// `fancy-regex` syntax. `\S`, `\W` and `.` are not supported inside a character class (none of
/// the ported patterns needs them there).
pub fn translate(p: &str) -> String {
    let mut out = String::with_capacity(p.len() * 2);
    let mut in_class = false;
    let mut it = p.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' => {
                let Some(n) = it.next() else {
                    out.push('\\');
                    break;
                };
                match (n, in_class) {
                    ('s', true) => out.push_str(SPACE_RANGES),
                    ('s', false) => {
                        out.push('[');
                        out.push_str(SPACE_RANGES);
                        out.push(']');
                    }
                    ('S', false) => {
                        out.push_str("[^");
                        out.push_str(SPACE_RANGES);
                        out.push(']');
                    }
                    ('w', true) => out.push_str(WORD_RANGES),
                    ('w', false) => {
                        out.push('[');
                        out.push_str(WORD_RANGES);
                        out.push(']');
                    }
                    ('W', false) => {
                        out.push_str("[^");
                        out.push_str(WORD_RANGES);
                        out.push(']');
                    }
                    ('d', true) => out.push_str("0-9"),
                    ('d', false) => out.push_str("[0-9]"),
                    (n, _) => {
                        out.push('\\');
                        out.push(n);
                    }
                }
            }
            '[' if !in_class => {
                in_class = true;
                out.push('[');
                if it.peek() == Some(&'^') {
                    out.push('^');
                    it.next();
                }
                if it.peek() == Some(&']') {
                    out.push_str("\\]");
                    it.next();
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '.' if !in_class => {
                out.push_str("[^");
                out.push_str(LINE_TERMINATORS);
                out.push(']');
            }
            c => out.push(c),
        }
    }
    out
}

/// Compiles a JavaScript-dialect pattern. Panics on a pattern that does not compile: every call
/// site passes a literal, and the tests run each of them.
pub fn rx(pattern: &str) -> Regex {
    Regex::new(&translate(pattern)).unwrap_or_else(|e| panic!("bad pattern {pattern:?}: {e}"))
}

/// `text.replace(re, f)` with the global flag: leftmost non-overlapping matches. A match that
/// errors (backtrack limit) ends the scan and leaves the rest as it is.
pub fn replace_all(re: &Regex, text: &str, mut f: impl FnMut(&fancy_regex::Captures<'_, str>) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut pos = 0;
    while pos <= text.len() {
        match re.captures_from_pos(text, pos) {
            Ok(Some(caps)) => {
                let m = caps.get(0).expect("group 0");
                out.push_str(&text[last..m.start()]);
                out.push_str(&f(&caps));
                last = m.end();
                pos = if m.end() == m.start() {
                    // An empty match advances by one character, as RegExp.prototype[@@replace] does.
                    let step = text[m.end()..].chars().next().map_or(1, char::len_utf8);
                    if m.end() < text.len() {
                        out.push_str(&text[m.end()..m.end() + step]);
                    }
                    last = (m.end() + step).min(text.len());
                    m.end() + step
                } else {
                    m.end()
                };
            }
            _ => break,
        }
    }
    out.push_str(&text[last.min(text.len())..]);
    out
}

/// Whether `re` matches anywhere (`RegExp.prototype.test` without state).
pub fn test(re: &Regex, text: &str) -> bool {
    re.is_match(text).unwrap_or(false)
}
