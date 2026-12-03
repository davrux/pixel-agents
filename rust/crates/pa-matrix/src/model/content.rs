//! Event content this client produces (matrix.md §3.4): text messages, replies, edits, reactions
//! and the thread relation. Pure JSON builders; the sending itself is [`crate::model::RoomVm`].
//!
//! Ported from `native/crates/pa-matrix-model/src/content.rs`.

use serde_json::{Map, Value, json};

/// The message a reply points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyTo {
    /// Its event id.
    pub event_id: String,
    /// Its sender, when known locally.
    pub sender: Option<String>,
}

/// A text message to send (§3.4.1).
#[derive(Debug, Clone, Default)]
pub struct TextMessage {
    /// The composer text, trimmed by the caller; `body` is always this literal text.
    pub body: String,
    /// `formatted_body` when the markdown conversion produced markup or a mention.
    pub formatted: Option<String>,
    /// User ids of the mentions found, first-occurrence order, distinct.
    pub mentions: Vec<String>,
    /// The message replied to.
    pub reply_to: Option<ReplyTo>,
    /// Our own user id.
    pub own_user: String,
}

/// `m.text` content: `body` literal, `formatted_body` only with markup, `m.in_reply_to` only for a
/// reply (no fallback text), `m.mentions` only when a mention was found, with the replied-to sender
/// appended when known and not ourselves.
pub fn text_content(m: &TextMessage) -> Value {
    let mut c = Map::new();
    c.insert("msgtype".into(), json!("m.text"));
    c.insert("body".into(), json!(m.body));
    if let Some(f) = &m.formatted {
        c.insert("format".into(), json!("org.matrix.custom.html"));
        c.insert("formatted_body".into(), json!(f));
    }
    if let Some(r) = &m.reply_to {
        c.insert(
            "m.relates_to".into(),
            json!({"m.in_reply_to": {"event_id": r.event_id}}),
        );
    }
    if !m.mentions.is_empty() {
        let mut ids: Vec<String> = Vec::new();
        for u in &m.mentions {
            if !ids.contains(u) {
                ids.push(u.clone());
            }
        }
        if let Some(sender) = m.reply_to.as_ref().and_then(|r| r.sender.as_ref())
            && *sender != m.own_user
            && !ids.contains(sender)
        {
            ids.push(sender.clone());
        }
        c.insert("m.mentions".into(), json!({"user_ids": ids}));
    }
    Value::Object(c)
}

/// An edit of one of our messages (§3.4.3).
#[derive(Debug, Clone, Default)]
pub struct Edit {
    /// The ORIGINAL event's id (never a previous edit).
    pub original_id: String,
    /// The original's current `msgtype`.
    pub original_msgtype: Option<String>,
    /// `m.mentions.user_ids` of the original's current content.
    pub original_mentions: Vec<String>,
    /// The new text.
    pub body: String,
    /// The new `formatted_body`.
    pub formatted: Option<String>,
    /// Mentions of the new text, first-occurrence order.
    pub mentions: Vec<String>,
}

/// The `m.replace` content: `* body` fallback at the top level, `m.new_content` the real message,
/// the top-level `m.mentions` listing only the ids the edit ADDED.
pub fn edit_content(e: &Edit) -> Value {
    let msgtype = e
        .original_msgtype
        .as_deref()
        .filter(|t| matches!(*t, "m.text" | "m.emote" | "m.notice"))
        .unwrap_or("m.text");
    let mut distinct: Vec<&String> = Vec::new();
    for u in &e.mentions {
        if !distinct.contains(&u) {
            distinct.push(u);
        }
    }
    let mut new_content = Map::new();
    new_content.insert("msgtype".into(), json!(msgtype));
    new_content.insert("body".into(), json!(e.body));
    if let Some(f) = &e.formatted {
        new_content.insert("format".into(), json!("org.matrix.custom.html"));
        new_content.insert("formatted_body".into(), json!(f));
    }
    if !distinct.is_empty() {
        new_content.insert("m.mentions".into(), json!({"user_ids": distinct}));
    }
    let mut c = new_content.clone();
    c.insert("body".into(), json!(format!("* {}", e.body)));
    c.insert("m.new_content".into(), Value::Object(new_content));
    c.insert(
        "m.relates_to".into(),
        json!({"rel_type": "m.replace", "event_id": e.original_id}),
    );
    if let Some(f) = &e.formatted {
        c.insert("formatted_body".into(), json!(format!("* {f}")));
    }
    if !distinct.is_empty() {
        let added: Vec<&&String> = distinct.iter().filter(|u| !e.original_mentions.contains(**u)).collect();
        c.insert("m.mentions".into(), json!({"user_ids": added}));
    }
    Value::Object(c)
}

/// `m.reaction` content.
pub fn reaction_content(target: &str, key: &str) -> Value {
    json!({"m.relates_to": {"rel_type": "m.annotation", "event_id": target, "key": key}})
}

/// `addThreadRelationIfNeeded` (§3.4.2): a message sent from a thread view with root `root` whose
/// content has no `rel_type` becomes a thread message; unless it is a deliberate reply, it falls
/// back to the newest confirmed thread reply (else the root).
pub fn add_thread_relation(content: &mut Value, root: &str, newest_confirmed_reply: Option<&str>) {
    let Some(obj) = content.as_object_mut() else {
        return;
    };
    let existing = obj.get("m.relates_to").and_then(Value::as_object).cloned();
    if existing
        .as_ref()
        .and_then(|r| r.get("rel_type"))
        .is_some_and(|v| !v.is_null())
    {
        return;
    }
    let is_reply = existing
        .as_ref()
        .is_some_and(|r| r.get("m.in_reply_to").is_some_and(|v| !v.is_null()));
    let mut rel = existing.unwrap_or_default();
    rel.insert("rel_type".into(), json!("m.thread"));
    rel.insert("event_id".into(), json!(root));
    rel.insert("is_falling_back".into(), json!(!is_reply));
    if !is_reply {
        rel.insert(
            "m.in_reply_to".into(),
            json!({"event_id": newest_confirmed_reply.unwrap_or(root)}),
        );
    }
    obj.insert("m.relates_to".into(), Value::Object(rel));
}

/// `typing` request body.
pub fn typing_body(typing: bool) -> Value {
    if typing {
        json!({"typing": true, "timeout": 10_000})
    } else {
        json!({"typing": false})
    }
}

/// The text of `X is typing…` for the strip (MATRIX-54): one name, two names, or a count.
pub fn typing_line(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [a] => Some(format!("{a} is typing…")),
        [a, b] => Some(format!("{a} and {b} are typing…")),
        many => Some(format!("{} people are typing…", many.len())),
    }
}
