//! The text rules of the TypeScript store that are not matrix-js-sdk's: preview text, reply
//! fallback stripping and the reaction aggregation (matrix.md MATRIX-42, MATRIX-61, MATRIX-63,
//! §3.4.6, §3.5.5). All of them are pure functions over event content.

use serde_json::Value;

/// JavaScript `String.prototype.trim` / `\s`: WhiteSpace and LineTerminator.
pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `s.trim()`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// The first `units` UTF-16 code units of `s`, never splitting a surrogate pair (DEV-MXM-02: the
/// TypeScript `slice` could leave half a pair, which renders as a replacement character).
pub fn take_utf16_units(s: &str, units: usize) -> &str {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        let w = c.len_utf16();
        if used + w > units {
            return &s[..i];
        }
        used += w;
    }
    s
}

/// The UTF-16 length of `s` (JavaScript `String.length`).
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// What a preview or a reply quote is made of.
#[derive(Debug, Clone, Copy)]
pub struct PreviewSource<'a> {
    /// Deleted: remotely or by a redaction of ours still in flight.
    pub redacted: bool,
    /// Still decrypting or failed to decrypt.
    pub undecryptable: bool,
    /// The event content (already stripped of a reply fallback where it is a reply).
    pub content: &'a Value,
}

/// `previewText` (store.ts:1019-1033, MATRIX-42): the line a room row, a reply quote and a thread
/// summary show for a message.
pub fn preview_text(src: PreviewSource<'_>) -> String {
    if src.redacted {
        return "(message deleted)".to_owned();
    }
    if src.undecryptable {
        return "🔒 Encrypted message".to_owned();
    }
    let body = src.content.get("body").and_then(Value::as_str);
    let msgtype = src.content.get("msgtype").and_then(Value::as_str);
    let body_nonempty = body.filter(|b| !b.is_empty());
    match msgtype {
        Some("m.image") => {
            return match body_nonempty {
                Some(b) => format!("🖼 {b}"),
                None => "🖼 Picture".to_owned(),
            };
        }
        Some("m.file" | "m.audio" | "m.video") => {
            return match body_nonempty {
                Some(b) => format!("📎 {b}"),
                None => "📎 File".to_owned(),
            };
        }
        _ => {}
    }
    let Some(body) = body_nonempty else {
        return String::new();
    };
    // `replace(/\s+/g, ' ').trim()`
    let mut one_line = String::with_capacity(body.len());
    let mut in_space = false;
    for c in body.chars() {
        if is_js_space(c) {
            if !in_space {
                one_line.push(' ');
            }
            in_space = true;
        } else {
            one_line.push(c);
            in_space = false;
        }
    }
    let one_line = js_trim(&one_line);
    if utf16_len(one_line) > 80 {
        format!("{}…", take_utf16_units(one_line, 80))
    } else {
        one_line.to_owned()
    }
}

/// `stripReplyFallback` (store.ts:259-267, §3.5.5).
pub fn strip_reply_fallback(body: &str) -> String {
    if !body.starts_with('>') {
        return body.to_owned();
    }
    let lines: Vec<&str> = body.split('\n').collect();
    let mut i = 0;
    while i < lines.len() && lines[i].starts_with('>') {
        i += 1;
    }
    while i < lines.len() && js_trim(lines[i]).is_empty() {
        i += 1;
    }
    let rest = lines[i..].join("\n");
    if rest.is_empty() {
        body.to_owned()
    } else {
        rest
    }
}

/// One `m.reaction` event of the loaded window that passed the filter (not cancelled, not redacted,
/// not locally redacted, `rel_type: m.annotation`, non-empty target, key and sender).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionEvent {
    /// The reaction's own event id, `""` while it is a local echo.
    pub id: String,
    /// Sender.
    pub sender: String,
    /// The event reacted to.
    pub target: String,
    /// The annotation key.
    pub key: String,
}

/// One chip under a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reaction {
    /// The key.
    pub key: String,
    /// Distinct senders.
    pub count: u32,
    /// I am one of them.
    pub mine: bool,
    /// My reaction's event id, `""` while it is a local echo or when it is not mine.
    pub my_event_id: String,
    /// Display names of the senders in insertion order.
    pub sender_names: Vec<String>,
}

impl Reaction {
    /// The `pending` style: mine and not confirmed yet.
    pub fn pending(&self) -> bool {
        self.mine && self.my_event_id.is_empty()
    }
}

/// `collectReactions` (store.ts:1488-1531, §3.4.6): folds the reactions of every walked window onto
/// their targets, keys in first-seen order, senders keyed so a local echo and its confirmed copy
/// count once and a confirmed entry beats a pending one. `reactions` is the concatenation of the
/// windows in walking order.
pub fn collect_reactions(
    reactions: &[ReactionEvent],
    me: &str,
    name_of: &dyn Fn(&str) -> String,
) -> Vec<(String, Vec<Reaction>)> {
    // target -> key -> sender -> id, every level in insertion order.
    type Senders = Vec<(String, String)>;
    type Keys = Vec<(String, Senders)>;
    let mut by_target: Vec<(String, Keys)> = Vec::new();
    for r in reactions {
        if r.target.is_empty() || r.key.is_empty() || r.sender.is_empty() {
            continue;
        }
        let ti = match by_target.iter().position(|(t, _)| *t == r.target) {
            Some(i) => i,
            None => {
                by_target.push((r.target.clone(), Vec::new()));
                by_target.len() - 1
            }
        };
        let keys = &mut by_target[ti].1;
        let ki = match keys.iter().position(|(k, _)| *k == r.key) {
            Some(i) => i,
            None => {
                keys.push((r.key.clone(), Vec::new()));
                keys.len() - 1
            }
        };
        let senders = &mut keys[ki].1;
        match senders.iter().position(|(s, _)| *s == r.sender) {
            Some(i) => {
                if !r.id.is_empty() {
                    senders[i].1 = r.id.clone();
                }
            }
            None => senders.push((r.sender.clone(), r.id.clone())),
        }
    }
    by_target
        .into_iter()
        .map(|(target, keys)| {
            let list = keys
                .into_iter()
                .map(|(key, senders)| {
                    let mine = senders.iter().find(|(s, _)| s == me);
                    Reaction {
                        key,
                        count: senders.len() as u32,
                        mine: mine.is_some(),
                        my_event_id: mine.map(|(_, id)| id.clone()).unwrap_or_default(),
                        sender_names: senders.iter().map(|(s, _)| name_of(s)).collect(),
                    }
                })
                .collect();
            (target, list)
        })
        .collect()
}
