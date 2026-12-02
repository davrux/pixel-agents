//! `linkify` of `client/src/ui/chatUI.ts` (UI-57): split a chat line into plain text and
//! `http(s)://` links. Nothing is ever interpreted as markup, so the TS's HTML escaping has no
//! counterpart here; the segments are what the TS's anchors and text nodes were made of.
//!
//! The TS regex is `/(https?:\/\/[^\s<]+)/g`: case-sensitive scheme, at least one character after
//! `://`, the run ends at whitespace (JavaScript's `\s`) or `<`. A trailing run of `[.,!?;:]` is cut
//! off the link and stays plain text after it.

use pa_shared::js::is_js_whitespace;

/// One piece of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    /// The text as shown.
    pub text: String,
    /// The link target when this piece is a link (always `http://` or `https://`).
    pub link: Option<String>,
}

fn plain(text: &str) -> Seg {
    Seg {
        text: text.to_owned(),
        link: None,
    }
}

/// Where a match of `https?://[^\s<]+` starts at `i`, as the byte length of the match.
fn match_at(text: &str, i: usize) -> Option<usize> {
    let rest = &text[i..];
    let scheme = if rest.starts_with("https://") {
        "https://".len()
    } else if rest.starts_with("http://") {
        "http://".len()
    } else {
        return None;
    };
    let body: usize = rest[scheme..]
        .chars()
        .take_while(|&c| !is_js_whitespace(c) && c != '<')
        .map(char::len_utf8)
        .sum();
    (body > 0).then_some(scheme + body)
}

/// Splits `text` into plain and link segments, in order, covering every character exactly once.
///
/// Deviation DEV-HUD-1: a match that is nothing but a scheme and punctuation (`http://.`) leaves
/// no host after the trailing punctuation is cut; the TS made a link to `http://` out of it, here
/// the whole match stays plain text.
pub fn linkify(text: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut plain_from = 0;
    let mut i = 0;
    while i < text.len() {
        let Some(len) = match_at(text, i) else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let whole = &text[i..i + len];
        let url = whole.trim_end_matches(['.', ',', '!', '?', ';', ':']);
        let scheme_only = url == "http://" || url == "https://";
        if scheme_only {
            // Not a link: keep scanning after the scheme so a later URL in the run is found.
            i += whole.find("://").map_or(1, |p| p + 3);
            continue;
        }
        if plain_from < i {
            out.push(plain(&text[plain_from..i]));
        }
        out.push(Seg {
            text: url.to_owned(),
            link: Some(url.to_owned()),
        });
        if url.len() < whole.len() {
            out.push(plain(&whole[url.len()..]));
        }
        i += len;
        plain_from = i;
    }
    if plain_from < text.len() {
        out.push(plain(&text[plain_from..]));
    }
    // A link's trailing punctuation and the text after it are one run.
    let mut merged: Vec<Seg> = Vec::with_capacity(out.len());
    for seg in out {
        match merged.last_mut() {
            Some(last) if last.link.is_none() && seg.link.is_none() => {
                last.text.push_str(&seg.text)
            }
            _ => merged.push(seg),
        }
    }
    merged
}

/// The TS's `esc`: `& < > "` to entities (used to compare against the TypeScript's HTML).
pub fn escape_html(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}

/// The TS's output for `segs`: escaped text and `<a>` anchors, byte for byte.
pub fn to_html(segs: &[Seg]) -> String {
    let mut o = String::new();
    for s in segs {
        match &s.link {
            Some(url) => {
                let safe = escape_html(url);
                o.push_str(&format!(
                    "<a href=\"{safe}\" target=\"_blank\" rel=\"noopener noreferrer nofollow\">{safe}</a>"
                ));
            }
            None => o.push_str(&escape_html(&s.text)),
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_punctuation_leaves_the_link() {
        let s = linkify("see https://a.example/x?y=1, ok");
        assert_eq!(s[1].link.as_deref(), Some("https://a.example/x?y=1"));
        assert_eq!(s[2].text, ", ok");
    }

    #[test]
    fn scheme_only_is_text() {
        assert!(linkify("http://.").iter().all(|s| s.link.is_none()));
        assert!(linkify("https://").iter().all(|s| s.link.is_none()));
        let s = linkify("http://. and http://b.c");
        assert_eq!(s.iter().filter(|s| s.link.is_some()).count(), 1);
    }

    #[test]
    fn case_sensitive_and_no_other_schemes() {
        assert!(
            linkify("HTTP://A.B javascript:alert(1) ftp://x")
                .iter()
                .all(|s| s.link.is_none())
        );
    }

    #[test]
    fn stops_at_lt_and_whitespace() {
        let s = linkify("http://a.b<script> http://c.d\u{a0}x");
        let links: Vec<_> = s.iter().filter_map(|s| s.link.as_deref()).collect();
        assert_eq!(links, ["http://a.b", "http://c.d"]);
    }
}
