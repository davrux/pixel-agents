//! The live quotes lint (EDITORS-19): the editor's copy of the server's `parseQuotes`, used for
//! feedback while typing. Ported from `checkQuotes` (`client/src/admin/main.ts:1030-1052`) and
//! proven line by line against it (`tests/fixtures/admin_lint.json`, from `native/oracle/pa-admin`).
//!
//! The three tests apply in that order and only the first failing one is reported per line; only
//! ACCEPTED lines enter the duplicate table; line numbers are 1-based in the split, comments and
//! blanks included; "trim" is ECMAScript's (not Rust's); lengths are UTF-16 units.

use std::collections::HashMap;

use pa_shared::js::{trim, utf16_len};

/// The server's `MAX_QUOTE_LEN` (the editor takes the live value from the answer; this is the
/// default of [`lint_quotes`]).
pub const MAX_QUOTE_LEN: usize = 120;

/// One rejected line, as the server's `rejected` list shapes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    /// 1-based line number.
    pub line: usize,
    /// The trimmed line.
    pub text: String,
    /// Why.
    pub why: String,
}

impl Rejected {
    /// `Line <n>: <why> — <text, cut to 60 UTF-16 units + …>`.
    pub fn display(&self) -> String {
        let cut = pa_shared::js::truncate_utf16(&self.text, 60);
        let tail = if utf16_len(&self.text) > 60 {
            format!("{cut}…")
        } else {
            self.text.clone()
        };
        format!("Line {}: {} — {}", self.line, self.why, tail)
    }
}

/// The lint's verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuoteCheck {
    /// Accepted quotes.
    pub count: usize,
    /// Rejected lines, in order.
    pub rejected: Vec<Rejected>,
}

/// `[\u0000-\u001f\u007f-\u009f]`.
fn is_control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}')
}

/// Splits on `\r\n?|\n` (and nothing else: U+2028 and U+0085 stay inside their line).
fn split_lines(text: &str) -> Vec<&str> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                out.push(&text[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                out.push(&text[start..i]);
                i += 1;
                if b.get(i) == Some(&b'\n') {
                    i += 1;
                }
                start = i;
            }
            _ => i += 1,
        }
    }
    out.push(&text[start..]);
    out
}

/// `checkQuotes(text, maxLen)`.
pub fn check_quotes(text: &str, max_len: usize) -> QuoteCheck {
    let mut out = QuoteCheck::default();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for (i, raw) in split_lines(text).into_iter().enumerate() {
        let line = trim(raw);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let n = i + 1;
        let len = utf16_len(line);
        if len > max_len {
            out.rejected.push(Rejected {
                line: n,
                text: line.to_owned(),
                why: format!("{len} characters, at most {max_len}"),
            });
        } else if line.chars().any(is_control) {
            out.rejected.push(Rejected {
                line: n,
                text: line.to_owned(),
                why: "contains a control character".to_owned(),
            });
        } else if let Some(first) = seen.get(line) {
            out.rejected.push(Rejected {
                line: n,
                text: line.to_owned(),
                why: format!("the same quote as line {first}"),
            });
        } else {
            seen.insert(line, n);
            out.count += 1;
        }
    }
    out
}

/// One quotes-lint finding (the scaffold's shape: a line and a message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintIssue {
    /// 1-based line.
    pub line: usize,
    /// `<why> — <text>` as the problem list shows it, without the `Line <n>: ` prefix.
    pub message: String,
}

/// The live quotes lint at the server's default limit.
pub fn lint_quotes(text: &str) -> Vec<LintIssue> {
    check_quotes(text, MAX_QUOTE_LEN)
        .rejected
        .into_iter()
        .map(|r| {
            let shown = r.display();
            let message = shown
                .strip_prefix(&format!("Line {}: ", r.line))
                .unwrap_or(&shown)
                .to_owned();
            LintIssue {
                line: r.line,
                message,
            }
        })
        .collect()
}

/// `quote` or `quotes` after a count, and the ` · unsaved changes` tail of the status text.
pub fn status_text(count: usize, dirty: bool) -> String {
    format!(
        "{count} quote{}{}",
        if count == 1 { "" } else { "s" },
        if dirty { " · unsaved changes" } else { "" }
    )
}
