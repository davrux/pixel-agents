//! `linkify` of `client/src/ui/chatUI.ts` (UI-57): a chat line split into plain text and
//! `http(s)://` links. The TS regex is `/(https?:\/\/[^\s<]+)/g`; a trailing run of `[.,!?;:]` is
//! cut off the link and stays text. Nothing is ever interpreted as markup.

/// One piece of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    pub text: String,
    /// The target when this piece is a link (always `http://` or `https://`).
    pub link: Option<String>,
}

fn match_at(text: &str, i: usize) -> Option<usize> {
    let rest = &text[i..];
    let scheme = if rest.starts_with("https://") {
        8
    } else if rest.starts_with("http://") {
        7
    } else {
        return None;
    };
    let body: usize = rest[scheme..]
        .chars()
        .take_while(|&c| !c.is_whitespace() && c != '<')
        .map(char::len_utf8)
        .sum();
    (body > 0).then_some(scheme + body)
}

/// Splits `text` into plain and link segments covering every character exactly once.
pub fn linkify(text: &str) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let push_plain = |out: &mut Vec<Seg>, s: &str| {
        if s.is_empty() {
            return;
        }
        match out.last_mut() {
            Some(last) if last.link.is_none() => last.text.push_str(s),
            _ => out.push(Seg {
                text: s.to_owned(),
                link: None,
            }),
        }
    };
    let (mut plain_from, mut i) = (0, 0);
    while i < text.len() {
        let Some(len) = match_at(text, i) else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let whole = &text[i..i + len];
        let url = whole.trim_end_matches(['.', ',', '!', '?', ';', ':']);
        if url == "http://" || url == "https://" {
            i += whole.find("://").map_or(1, |p| p + 3);
            continue;
        }
        push_plain(&mut out, &text[plain_from..i]);
        out.push(Seg {
            text: url.to_owned(),
            link: Some(url.to_owned()),
        });
        push_plain(&mut out, &whole[url.len()..]);
        i += len;
        plain_from = i;
    }
    push_plain(&mut out, &text[plain_from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_punctuation_leaves_the_link() {
        let s = linkify("see https://a.example/x?y=1, ok");
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].text, "see ");
        assert_eq!(s[1].link.as_deref(), Some("https://a.example/x?y=1"));
        assert_eq!(s[2].text, ", ok");
    }

    #[test]
    fn only_http_schemes_case_sensitive() {
        assert!(
            linkify("HTTP://A.B javascript:alert(1) ftp://x")
                .iter()
                .all(|s| s.link.is_none())
        );
        assert!(linkify("http://.").iter().all(|s| s.link.is_none()));
    }

    #[test]
    fn stops_at_lt_and_whitespace() {
        let links: Vec<_> = linkify("http://a.b<script> http://c.d x")
            .into_iter()
            .filter_map(|s| s.link)
            .collect();
        assert_eq!(links, ["http://a.b", "http://c.d"]);
    }

    #[test]
    fn covers_every_character() {
        let t = "a http://x.y. b https://z!";
        let joined: String = linkify(t).into_iter().map(|s| s.text).collect();
        assert_eq!(joined, t);
    }
}
