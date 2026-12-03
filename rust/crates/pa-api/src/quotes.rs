//! The talking objects' quote pool — a port of `server/src/quotes.ts`. One text an admin edits,
//! one quote per line, `#` comments. A save is all-or-nothing: one refused line saves nothing.
//! Lengths are counted in UTF-16 units, as the TypeScript (and the bubble) count them.

use serde::Serialize;
use serde_json::Value;

use crate::app_store::AppStore;

pub const QUOTES_SETTING: &str = "talkingQuotes";
pub const MAX_QUOTE_LEN: usize = 120;
pub const MAX_QUOTES_TEXT: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RejectedQuote {
    pub line: usize,
    pub text: String,
    pub why: String,
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// No BOM, `\n` line ends.
pub fn normalize_quotes_text(t: &str) -> String {
    t.strip_prefix('\u{feff}')
        .unwrap_or(t)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

pub fn parse_quotes(text: &str) -> (Vec<String>, Vec<RejectedQuote>) {
    let (mut quotes, mut rejected) = (Vec::<String>::new(), Vec::new());
    let mut first: Vec<(String, usize)> = Vec::new();
    for (i, raw) in normalize_quotes_text(text).split('\n').enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let n = i + 1;
        let len = units(line);
        let why = if len > MAX_QUOTE_LEN {
            Some(format!("{len} characters, the bubble shows {MAX_QUOTE_LEN}"))
        } else if line
            .chars()
            .any(|c| (c as u32) <= 0x1f || (0x7f..=0x9f).contains(&(c as u32)))
        {
            Some("contains a control character".to_owned())
        } else {
            first
                .iter()
                .find(|(q, _)| q == line)
                .map(|(_, d)| format!("the same quote as line {d}"))
        };
        match why {
            Some(why) => rejected.push(RejectedQuote {
                line: n,
                text: line.to_owned(),
                why,
            }),
            None => {
                first.push((line.to_owned(), n));
                quotes.push(line.to_owned());
            }
        }
    }
    (quotes, rejected)
}

/// The stored text, exactly as saved; empty when nobody ever saved one.
pub fn quotes_text(app: &AppStore) -> String {
    match app.setting(QUOTES_SETTING) {
        Some(Value::String(s)) => s,
        _ => String::new(),
    }
}

/// The pool the world hands its engine (re-read on [`crate::bus::ControlEvent::QuotesChanged`]).
pub fn load_quotes(app: &AppStore) -> Vec<String> {
    let text = quotes_text(app);
    if units(&text) > MAX_QUOTES_TEXT {
        tracing::warn!("[quotes] stored quote text is over the cap — ignored");
        return Vec::new();
    }
    parse_quotes(&text).0
}

/// `setQuotesText`: `Ok((text, quotes))` or `Err((error, rejected))`.
pub fn set_quotes_text(app: &AppStore, raw: &Value) -> Result<(String, Vec<String>), (String, Vec<RejectedQuote>)> {
    let Some(raw) = raw.as_str() else {
        return Err(("text must be a string".into(), vec![]));
    };
    let text = normalize_quotes_text(raw);
    let len = units(&text);
    if len > MAX_QUOTES_TEXT {
        return Err((
            format!("the text is {len} characters, at most {MAX_QUOTES_TEXT} are kept"),
            vec![],
        ));
    }
    let (quotes, rejected) = parse_quotes(&text);
    if !rejected.is_empty() {
        let n = rejected.len();
        return Err((
            format!("{n} line{} refused — nothing was saved", if n == 1 { "" } else { "s" }),
            rejected,
        ));
    }
    app.set_setting(QUOTES_SETTING, &Value::String(text.clone()));
    Ok((text, quotes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rules() {
        let (q, r) = parse_quotes("\u{feff}# c\r\nHello\n\nHello\nbad\u{7}x\n".to_owned().as_str());
        assert_eq!(q, vec!["Hello"]);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].why, "the same quote as line 4".replace('4', "2"));
        let long = "x".repeat(121);
        assert_eq!(parse_quotes(&long).1.len(), 1);
    }
}
