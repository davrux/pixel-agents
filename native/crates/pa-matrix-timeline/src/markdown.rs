//! Composer markdown to the `formatted_body` subset (markdown.ts, matrix.md §3.5.2): a documented
//! subset rather than CommonMark, every path from user text to HTML going through one escaper.
//! Pinned by `tests/fixtures/markdown.json` (hand-written and seeded-random composer text).
//!
//! One deliberate departure, DEV-TL-01: the TypeScript loops forever on a line that is a block
//! start but matches no block rule (a fence opener with words after the language, ```` ```a b ````),
//! because its paragraph loop then consumes nothing. Here such a line is taken as paragraph text.

use std::sync::LazyLock;

use fancy_regex::Regex;

use crate::fmt::{LinkSeg, esc, linkify_with};
use crate::js::{replace_all, rx, test};
use crate::mentions::{
    Mention, TokenMatcher, fence_marker, mention_href, strip_indent, token_matcher,
};

/// `/^\s{0,3}(#{1,6}\s|>\s?|[-*+]\s|\d{1,9}[.)]\s|(-{3,}|\*{3,}|_{3,})\s*$)/m`: with the `m` flag `^`
/// and `$` also sit at the four line terminators, and the `\s` that ends a construct may be the
/// line break itself (`*` + newline is a bullet), so the whole text is searched, not its lines.
static HAS_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"(?:^|(?<=[\n\r\x{2028}\x{2029}]))\s{0,3}(#{1,6}\s|>\s?|[-*+]\s|\d{1,9}[.)]\s|(-{3,}|\*{3,}|_{3,})\s*(?=$|[\n\r\x{2028}\x{2029}]))",
    )
});
static HAS_INLINE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        rx(r"`[^`\n]+`"),
        rx(r"\*\*[^\n]+\*\*|~~[^\n]+~~"),
        rx(r"(^|[^\w*])\*[^\s*][^\n*]*\*(?!\w)"),
        rx(r"(^|\s)_[^\s_][^\n_]*_(?=$|[\s.,!?;:)])"),
        rx(r"\[[^\]\n]*\]\([^\s)]+\)"),
    ]
});
static CODE: LazyLock<Regex> = LazyLock::new(|| rx(r"``([^\n]*?)``|`([^`\n]+)`"));
static LINK: LazyLock<Regex> = LazyLock::new(|| rx(r"\[([^\]\n]*)\]\(([^\s)]+)\)"));
static DEL: LazyLock<Regex> = LazyLock::new(|| rx(r"~~(?=\S)([^\n]*?\S)~~"));
static STRONG: LazyLock<Regex> = LazyLock::new(|| rx(r"\*\*(?=\S)([^\n]*?\S)\*\*"));
static STRONG_U: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(^|[\s(])__(?=\S)([^\n]*?\S)__(?=$|[\s.,!?;:)])"));
static EM: LazyLock<Regex> = LazyLock::new(|| rx(r"(^|[^\w*])\*(?=\S)([^\n*]*?\S)\*(?!\w)"));
static EM_U: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(^|[\s(])_(?=\S)([^\n_]*?\S)_(?=$|[\s.,!?;:)])"));
static SENTINEL_MENTION: LazyLock<Regex> = LazyLock::new(|| rx("\u{2}(\\d+)\u{2}"));
static SENTINEL_LINK: LazyLock<Regex> = LazyLock::new(|| rx("\u{1}(\\d+)\u{1}"));
static SENTINEL_CODE: LazyLock<Regex> = LazyLock::new(|| rx("\u{0}(\\d+)\u{0}"));
static FENCE: LazyLock<Regex> =
    LazyLock::new(|| rx(r"^\s{0,3}(`{3,}|~{3,})\s*([A-Za-z0-9_+#.-]{0,32})\s*$"));
static RULE: LazyLock<Regex> = LazyLock::new(|| rx(r"^\s{0,3}(-{3,}|\*{3,}|_{3,})\s*$"));
static HEADING: LazyLock<Regex> = LazyLock::new(|| rx(r"^\s{0,3}(#{1,6})\s+(.*)$"));
static QUOTE_STRIP: LazyLock<Regex> = LazyLock::new(|| rx(r"^\s{0,3}>\s?"));
static BULLET: LazyLock<Regex> = LazyLock::new(|| rx(r"^\s{0,3}[-*+]\s+(.*)$"));
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| rx(r"^\s{0,3}(\d{1,9})[.)]\s+(.*)$"));
static BLOCK_STARTS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        rx(r"^\s{0,3}(`{3,}|~{3,})"),
        rx(r"^\s{0,3}#{1,6}\s"),
        rx(r"^\s{0,3}>"),
        rx(r"^\s{0,3}[-*+]\s"),
        rx(r"^\s{0,3}\d{1,9}[.)]\s"),
        rx(r"^\s{0,3}(-{3,}|\*{3,}|_{3,})\s*$"),
    ]
});

/// A URL scheme a link may use (markdown.ts and richHtml.ts share the list).
pub(crate) const SAFE_SCHEMES: [&str; 8] = [
    "http", "https", "ftp", "mailto", "matrix", "magnet", "tel", "xmpp",
];

/// `safeUrl`: an absolute URL with an allowed scheme, serialised the way `URL.toString()` does.
pub(crate) fn safe_url(raw: &str) -> Option<String> {
    let url = url::Url::parse(crate::js::trim(raw)).ok()?;
    SAFE_SCHEMES
        .contains(&url.scheme())
        .then(|| url.as_str().to_owned())
}

/// `hasMarkup`: does the text use any construct the converter would translate?
pub fn has_markup(src: &str) -> bool {
    if src.contains("```") {
        return true;
    }
    if HAS_INLINE.iter().any(|r| test(r, src)) {
        return true;
    }
    if test(&HAS_BLOCK, src) {
        return true;
    }
    !linkify_with(src, url_char)
        .iter()
        .all(|s| matches!(s, LinkSeg::Text(_)))
}

/// `[^\s<>()[\]]`.
fn url_char(c: char) -> bool {
    !crate::js::is_space(c) && !matches!(c, '<' | '>' | '(' | ')' | '[' | ']')
}

fn linkify_escaped(text: &str) -> String {
    let mut out = String::new();
    for seg in linkify_with(text, url_char) {
        match seg {
            LinkSeg::Text(t) => out.push_str(&esc(&t)),
            LinkSeg::Link(u) => {
                let safe = esc(&u);
                out.push_str(&format!("<a href=\"{safe}\">{safe}</a>"));
            }
        }
    }
    out
}

/// The mentions a message makes, prepared once per conversion.
struct MentionLinks<'a> {
    matcher: TokenMatcher,
    list: &'a [Mention],
}

fn splice(re: &Regex, text: &str, items: &[String]) -> String {
    replace_all(re, text, |c| {
        c.get(1)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .and_then(|i| items.get(i))
            .cloned()
            .unwrap_or_default()
    })
}

fn emphasis(
    text: &str,
    re: &Regex,
    tpl: impl Fn(&fancy_regex::Captures<'_, str>) -> String,
) -> String {
    replace_all(re, text, tpl)
}

/// Inline markup for one line. Code spans, links and mentions are extracted first, replaced by
/// control-character sentinels, and spliced back last, so `**` inside a snippet stays literal.
fn inline(src: &str, ml: Option<&MentionLinks<'_>>) -> String {
    let mut spans: Vec<String> = Vec::new();
    let mut text = replace_all(&CODE, src, |c| {
        let code = c.get(1).or_else(|| c.get(2)).map_or("", |m| m.as_str());
        spans.push(format!("<code>{}</code>", esc(code)));
        format!("\u{0}{}\u{0}", spans.len() - 1)
    });

    let mut links: Vec<String> = Vec::new();
    text = replace_all(&LINK, &text, |c| {
        let all = c.get(0).map_or("", |m| m.as_str());
        let label = c.get(1).map_or("", |m| m.as_str());
        let href = c.get(2).map_or("", |m| m.as_str());
        let Some(safe) = safe_url(href) else {
            return all.to_owned();
        };
        let shown = if label.is_empty() {
            esc(&safe)
        } else {
            esc(label)
        };
        links.push(format!("<a href=\"{}\">{}</a>", esc(&safe), shown));
        format!("\u{1}{}\u{1}", links.len() - 1)
    });

    let mut pills: Vec<String> = Vec::new();
    if let Some(ml) = ml {
        let hits = ml.matcher.find_all(&text);
        if !hits.is_empty() {
            let mut out = String::new();
            let mut last = 0;
            for (at, token) in hits {
                out.push_str(&text[last..at]);
                // `byToken`: a later mention with the same token overwrites an earlier one.
                match ml.list.iter().rev().find(|m| m.token == token) {
                    Some(m) => {
                        pills.push(format!(
                            "<a href=\"{}\">{}</a>",
                            esc(&mention_href(&m.user_id)),
                            esc(&m.name)
                        ));
                        out.push_str(&format!("\u{2}{}\u{2}", pills.len() - 1));
                    }
                    None => out.push_str(token),
                }
                last = at + token.len();
            }
            out.push_str(&text[last..]);
            text = out;
        }
    }

    text = linkify_escaped(&text);
    text = emphasis(&text, &DEL, |c| format!("<del>{}</del>", &c[1]));
    text = emphasis(&text, &STRONG, |c| format!("<strong>{}</strong>", &c[1]));
    text = emphasis(&text, &STRONG_U, |c| {
        format!("{}<strong>{}</strong>", &c[1], &c[2])
    });
    text = emphasis(&text, &EM, |c| format!("{}<em>{}</em>", &c[1], &c[2]));
    text = emphasis(&text, &EM_U, |c| format!("{}<em>{}</em>", &c[1], &c[2]));

    text = splice(&SENTINEL_MENTION, &text, &pills);
    text = splice(&SENTINEL_LINK, &text, &links);
    splice(&SENTINEL_CODE, &text, &spans)
}

fn is_block_start(line: &str) -> bool {
    BLOCK_STARTS.iter().any(|r| test(r, line))
}

fn closes_fence(line: &str, marker: char, n: usize) -> bool {
    let Some(rest) = strip_indent(line) else {
        return false;
    };
    let run = rest.chars().take_while(|c| *c == marker).count();
    run >= n && rest.chars().skip(run).all(crate::js::is_space)
}

/// `toHtml`: composer text to `formatted_body` HTML, or `None` when it contains nothing to format.
/// `mentions` (from [`crate::mentions::find_mentions`]) are linked wherever their token appears
/// outside code; a message that mentions anyone always gets HTML.
pub fn to_html(src: &str, mentions: &[Mention]) -> Option<String> {
    if mentions.is_empty() && !has_markup(src) {
        return None;
    }
    let tokens: Vec<&str> = mentions.iter().map(|m| m.token.as_str()).collect();
    let ml = token_matcher(&tokens).map(|matcher| MentionLinks {
        matcher,
        list: mentions,
    });
    let clean: String = src
        .chars()
        .filter(|c| !matches!(c, '\u{0}'..='\u{2}'))
        .collect();
    let norm = clean.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = norm.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];

        if let Some(f) = FENCE.captures(line).ok().flatten() {
            let marker = f.get(1).map_or("", |m| m.as_str());
            let lang = f.get(2).map_or("", |m| m.as_str());
            let closer = marker.chars().next().unwrap_or('`');
            let mut body: Vec<&str> = Vec::new();
            i += 1;
            while i < lines.len() {
                let cur = lines[i];
                if closes_fence(cur, closer, marker.len()) {
                    i += 1;
                    break;
                }
                body.push(cur);
                i += 1;
            }
            let cls = if lang.is_empty() {
                String::new()
            } else {
                format!(" class=\"language-{}\"", esc(lang))
            };
            out.push(format!(
                "<pre><code{cls}>{}</code></pre>",
                esc(&body.join("\n"))
            ));
            continue;
        }

        if test(&RULE, line) {
            out.push("<hr />".to_owned());
            i += 1;
            continue;
        }

        if let Some(h) = HEADING.captures(line).ok().flatten() {
            let level = h.get(1).map_or(1, |m| m.as_str().len());
            let text = h.get(2).map_or("", |m| m.as_str());
            out.push(format!(
                "<h{level}>{}</h{level}>",
                inline(crate::js::trim(text), ml.as_ref())
            ));
            i += 1;
            continue;
        }

        if strip_indent(line).is_some_and(|r| r.starts_with('>')) {
            let mut quoted: Vec<String> = Vec::new();
            while i < lines.len() && strip_indent(lines[i]).is_some_and(|r| r.starts_with('>')) {
                let l = lines[i];
                let stripped = match QUOTE_STRIP.find(l).ok().flatten() {
                    Some(m) => &l[m.end()..],
                    None => l,
                };
                quoted.push(inline(stripped, ml.as_ref()));
                i += 1;
            }
            out.push(format!(
                "<blockquote>{}</blockquote>",
                quoted.join("<br />")
            ));
            continue;
        }

        let bullet = BULLET.captures(line).ok().flatten();
        let numbered = NUMBERED.captures(line).ok().flatten();
        if bullet.is_some() || numbered.is_some() {
            let ordered = bullet.is_none();
            let mut items: Vec<String> = Vec::new();
            let start: u64 = numbered
                .as_ref()
                .and_then(|n| n.get(1))
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(1);
            while i < lines.len() {
                let b = BULLET.captures(lines[i]).ok().flatten();
                let n = NUMBERED.captures(lines[i]).ok().flatten();
                if ordered && let Some(n) = n {
                    items.push(inline(n.get(2).map_or("", |m| m.as_str()), ml.as_ref()));
                } else if !ordered && let Some(b) = b {
                    items.push(inline(b.get(1).map_or("", |m| m.as_str()), ml.as_ref()));
                } else {
                    break;
                }
                i += 1;
            }
            let start_attr = if ordered && start != 1 && start > 0 {
                format!(" start=\"{start}\"")
            } else {
                String::new()
            };
            let tag = if ordered { "ol" } else { "ul" };
            let lis: String = items.iter().map(|it| format!("<li>{it}</li>")).collect();
            out.push(format!("<{tag}{start_attr}>{lis}</{tag}>"));
            continue;
        }

        // A run of ordinary lines becomes one paragraph with `<br />` between. The first line is
        // always taken (DEV-TL-01): a line that is a block start without matching any block rule
        // would otherwise stall here.
        let mut para: Vec<&str> = vec![line];
        i += 1;
        while i < lines.len() && !is_block_start(lines[i]) {
            para.push(lines[i]);
            i += 1;
        }
        while para.last().is_some_and(|p| crate::js::trim(p).is_empty()) {
            para.pop();
        }
        while para.first().is_some_and(|p| crate::js::trim(p).is_empty()) {
            para.remove(0);
        }
        if !para.is_empty() {
            let body: Vec<String> = para.iter().map(|p| inline(p, ml.as_ref())).collect();
            out.push(format!("<p>{}</p>", body.join("<br />")));
        }
    }

    let html = out.concat();
    (!html.is_empty()).then_some(html)
}

/// `to_formatted_body`: [`to_html`] for text with no mentions.
pub fn to_formatted_body(md: &str) -> Option<String> {
    to_html(md, &[])
}

/// The fence opener of a line, for the composer's own use (code-block detection): `(char, run)`.
pub fn fence_of(line: &str) -> Option<(char, usize)> {
    fence_marker(line)
}
