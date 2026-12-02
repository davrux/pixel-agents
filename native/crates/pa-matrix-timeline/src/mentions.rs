//! @-mentions (mentions.ts): the `@query` under the caret, ranking, the tokens a finished message
//! names, and permalinks. Pure functions pinned by `tests/fixtures/mentions.json`.
//!
//! Positions are UTF-16 code units inside the algorithms (the TypeScript's `String` indices, which
//! decide the 64-unit window), and the public entry points take and return `char` indices, which is
//! what an egui text cursor is.

use std::collections::HashMap;

use pa_matrix_model::compat::collate::locale_compare;
use unicode_normalization::UnicodeNormalization;

use crate::js::is_space;

/// Longest query worth matching.
const MAX_QUERY: usize = 64;

/// Who a mention can name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Their user id.
    pub user_id: String,
    /// The room's (disambiguated) display name.
    pub name: String,
    /// Their picture, when they have one.
    pub avatar_mxc: Option<String>,
}

/// One person a message names, and the exact text that names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    /// Their user id.
    pub user_id: String,
    /// What the HTML link shows: the display name without the `@`.
    pub name: String,
    /// What `body` contains: `@` + name, or the bare MXID.
    pub token: String,
}

fn before_at(c: char) -> bool {
    is_space(c) || matches!(c, '(' | '[' | '{' | '"' | '\'' | '\u{201c}' | '\u{2018}')
}

/// A caret-relative `@query`: where its `@` is (a `char` index) and what follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// `char` index of the `@`.
    pub start: usize,
    /// What has been typed after it (up to the caret).
    pub query: String,
}

/// `mentionQueryAt`: the mention being typed at `caret` (a `char` index), if any.
pub fn query_at(text: &str, caret: usize) -> Option<Query> {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    // The window is counted in UTF-16 units, so walk back from the caret by units.
    let mut units = 0;
    let mut from = caret;
    while from > 0 {
        let w = chars[from - 1].len_utf16();
        if units + w > MAX_QUERY + 1 {
            // `slice(max(0, caret-65), caret)` may cut a surrogate pair in half; the half is
            // never an `@`, so dropping the whole character is the same answer.
            break;
        }
        units += w;
        from -= 1;
    }
    let at = chars[from..caret].iter().rposition(|c| *c == '@')? + from;
    if at > 0 && !before_at(chars[at - 1]) {
        return None;
    }
    let query: String = chars[at + 1..caret].iter().collect();
    // `/\n|\s\s|^\s/`
    let q: Vec<char> = query.chars().collect();
    if q.contains(&'\n')
        || q.first().is_some_and(|c| is_space(*c))
        || q.windows(2).any(|w| is_space(w[0]) && is_space(w[1]))
    {
        return None;
    }
    Some(Query { start: at, query })
}

/// Lower-cased, accent-folded, for matching only.
fn fold(s: &str) -> String {
    s.nfkd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect::<String>()
        .to_lowercase()
}

fn is_name_sep(c: char) -> bool {
    is_space(c) || matches!(c, '.' | '_' | '-')
}

/// `rankCandidates`: up to `limit` candidates for `query`, best first (a match at the start of the
/// name or user id, then at the start of a word, then anywhere; within a rank the most recent
/// speaker, then alphabetical).
pub fn rank_candidates<'a>(
    members: &'a [Candidate],
    query: &str,
    recent: &[String],
    limit: usize,
) -> Vec<&'a Candidate> {
    let q = fold(crate::js::trim(query));
    let mut recency: HashMap<&str, usize> = HashMap::new();
    for (i, id) in recent.iter().enumerate() {
        recency.entry(id.as_str()).or_insert(i);
    }
    let mut scored: Vec<(&Candidate, u8, usize)> = Vec::new();
    for m in members {
        let name = fold(&m.name);
        let local = fold(m.user_id.get(1..).unwrap_or(""));
        let rank = if q.is_empty() || name.starts_with(&q) || local.starts_with(&q) {
            0
        } else if name.split(is_name_sep).any(|w| w.starts_with(&q)) {
            1
        } else if name.contains(&q) || local.contains(&q) {
            2
        } else {
            continue;
        };
        scored.push((
            m,
            rank,
            recency
                .get(m.user_id.as_str())
                .copied()
                .unwrap_or(usize::MAX),
        ));
    }
    // JavaScript's sort is stable, and so is this one.
    scored.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then(a.2.cmp(&b.2))
            .then_with(|| locale_compare(&a.0.name, &b.0.name))
    });
    scored.into_iter().take(limit).map(|s| s.0).collect()
}

/// The text a pick inserts: `@Name` plus a space to keep typing after.
pub fn mention_text(c: &Candidate) -> String {
    format!("@{} ", c.name)
}

/// The suggestions for the autocomplete list: [`rank_candidates`] with the list's limit of 8.
pub fn suggestions<'a>(
    members: &'a [Candidate],
    query: &str,
    recent: &[String],
) -> Vec<&'a Candidate> {
    rank_candidates(members, query, recent, 8)
}

/// Where a mention token may end.
fn after_token(c: char) -> bool {
    is_space(c)
        || matches!(
            c,
            '.' | ','
                | '!'
                | '?'
                | ';'
                | ':'
                | ')'
                | ']'
                | '}'
                | '"'
                | '\''
                | '\u{201d}'
                | '\u{2019}'
        )
}

/// A matcher for any of a set of mention tokens as a whole mention, longest first (so `@Ann Lee`
/// wins over `@Ann`). The TypeScript builds one regex from them; this is the same automaton by hand.
#[derive(Debug, Clone)]
pub struct TokenMatcher {
    tokens: Vec<String>,
}

/// `mentionTokenRe`: `None` when there is nothing to match.
pub fn token_matcher<S: AsRef<str>>(tokens: &[S]) -> Option<TokenMatcher> {
    if tokens.is_empty() {
        return None;
    }
    let mut seen: Vec<&str> = Vec::new();
    for t in tokens {
        if !seen.contains(&t.as_ref()) {
            seen.push(t.as_ref());
        }
    }
    // Longest first by UTF-16 length; stable, like `Array.prototype.sort`.
    seen.sort_by_key(|t| std::cmp::Reverse(crate::js::len16(t)));
    Some(TokenMatcher {
        tokens: seen.into_iter().map(str::to_owned).collect(),
    })
}

impl TokenMatcher {
    /// Every match in `text`: `(byte offset, token)`, left to right, non-overlapping.
    pub fn find_all<'t>(&'t self, text: &'t str) -> Vec<(usize, &'t str)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let prev = text[..i].chars().next_back();
            let mut hit: Option<&str> = None;
            if prev.is_none_or(before_at) {
                for t in &self.tokens {
                    if !t.is_empty()
                        && text[i..].starts_with(t.as_str())
                        && text[i + t.len()..].chars().next().is_none_or(after_token)
                    {
                        hit = Some(t.as_str());
                        break;
                    }
                }
            }
            match hit {
                Some(t) => {
                    out.push((i, t));
                    i += t.len();
                }
                None => i += text[i..].chars().next().map_or(1, char::len_utf8),
            }
        }
        out
    }
}

/// `(fence char, run length)` of a line that opens or closes a fence: up to three leading spaces,
/// then three or more backticks or tildes.
pub(crate) fn fence_marker(line: &str) -> Option<(char, usize)> {
    let rest = strip_indent(line)?;
    let c = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = rest.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

/// The line without its `\s{0,3}` indent, or `None` when it has more than three leading whitespace
/// characters (no block rule matches such a line).
pub(crate) fn strip_indent(line: &str) -> Option<&str> {
    let mut n = 0;
    for (i, c) in line.char_indices() {
        if is_space(c) {
            n += 1;
            if n > 3 {
                return None;
            }
        } else {
            return Some(&line[i..]);
        }
    }
    Some("")
}

fn strip_inline_code(line: &str) -> String {
    use std::sync::LazyLock;
    static RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| crate::js::rx("`[^`\\n]+`"));
    crate::js::replace_all(&RE, line, |_| " ".to_owned())
}

/// Code is quoted text, not address: a name inside a snippet mentions nobody.
fn without_code(body: &str) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for line in body.split('\n') {
        let f = fence_marker(line);
        if let Some(open) = fence {
            if let Some((c, n)) = f
                && c == open.0
                && n >= open.1
            {
                fence = None;
            }
            kept.push(String::new());
        } else if f.is_some() {
            fence = f;
            kept.push(String::new());
        } else {
            kept.push(strip_inline_code(line));
        }
    }
    kept.join("\n")
}

/// `findMentions`: everyone `body` mentions, resolved against `members`; one entry per distinct
/// token in match order.
pub fn find_mentions(body: &str, members: &[Candidate]) -> Vec<Mention> {
    if !body.contains('@') {
        return Vec::new();
    }
    // Later members overwrite earlier ones with the same token; insertion order is first-seen.
    let mut order: Vec<String> = Vec::new();
    let mut by_token: HashMap<String, &Candidate> = HashMap::new();
    for m in members {
        if !m.name.is_empty() {
            let t = format!("@{}", m.name);
            if by_token.insert(t.clone(), m).is_none() {
                order.push(t);
            }
        }
        if by_token.insert(m.user_id.clone(), m).is_none() {
            order.push(m.user_id.clone());
        }
    }
    let Some(matcher) = token_matcher(&order) else {
        return Vec::new();
    };
    let text = without_code(body);
    let mut out = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for (_, token) in matcher.find_all(&text) {
        let Some(m) = by_token.get(token) else {
            continue;
        };
        if seen.contains(&token) {
            continue;
        }
        seen.push(token);
        out.push(Mention {
            user_id: m.user_id.clone(),
            name: if m.name.is_empty() {
                m.user_id.clone()
            } else {
                m.name.clone()
            },
            token: token.to_owned(),
        });
    }
    out
}

/// The permalink a mention links to.
pub fn mention_href(user_id: &str) -> String {
    format!("https://matrix.to/#/{user_id}")
}

/// `decodeURIComponent`: strict, `None` where the JavaScript throws.
pub(crate) fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `userIdFromPermalink`: the user a matrix.to permalink names, or `None` for a room, an event, or
/// anything that is not one.
pub fn user_id_from_permalink(href: &str) -> Option<String> {
    let url = url::Url::parse(href).ok()?;
    if url.host_str()? != "matrix.to" {
        return None;
    }
    let frag = url.fragment()?;
    let rest = frag.strip_prefix('/')?;
    let first = rest.split('?').next().unwrap_or("");
    let id = decode_uri_component(first)?;
    valid_user_id(&id).then_some(id)
}

/// `^@[^:\s/]+:[^\s/]+$`.
fn valid_user_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('@') else {
        return false;
    };
    let Some((local, server)) = rest.split_once(':') else {
        return false;
    };
    let ok = |p: &str| !p.is_empty() && !p.chars().any(|c| is_space(c) || c == '/');
    ok(local) && !local.contains(':') && ok(server)
}

/// Candidates for a `@` prefix from `(user id, display name)` pairs, ranked, at most eight.
pub fn complete(prefix: &str, members: &[(String, String)]) -> Vec<(String, String)> {
    let cands: Vec<Candidate> = members
        .iter()
        .map(|(id, name)| Candidate {
            user_id: id.clone(),
            name: name.clone(),
            avatar_mxc: None,
        })
        .collect();
    suggestions(&cands, prefix, &[])
        .into_iter()
        .map(|c| (c.user_id.clone(), c.name.clone()))
        .collect()
}
