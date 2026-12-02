//! Raw events of a room as the receipt and preview logic needs them: which thread an event belongs
//! to, what it relates to, what is previewable. Pure functions over event JSON, so the room list and
//! the receipt targets work from the event cache without a timeline.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::compat::TimelineEvent;
use crate::text::{self, PreviewSource};

/// `m.relates_to` of an event: `(rel_type, event_id)`, the wire (cleartext) relation of the event
/// JSON first.
pub fn relation_of(event: &Value) -> Option<(String, String)> {
    let rel = event.pointer("/content/m.relates_to")?;
    let rel_type = rel.get("rel_type").and_then(Value::as_str)?;
    let target = rel.get("event_id").and_then(Value::as_str)?;
    Some((rel_type.to_owned(), target.to_owned()))
}

/// Files events into threads the way matrix-js-sdk does (`threadRootId`): a reply belongs to the
/// thread its relation names, a root to the thread it roots, a relation to a thread event to that
/// thread. `events` is in timeline order, oldest first.
pub fn classify(events: &[Value]) -> Vec<TimelineEvent> {
    let id_of = |e: &Value| {
        e.get("event_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let mut roots: HashSet<String> = HashSet::new();
    let mut thread_of: HashMap<String, String> = HashMap::new();
    for e in events {
        if let Some((rt, target)) = relation_of(e)
            && rt == "m.thread"
        {
            roots.insert(target.clone());
            thread_of.insert(id_of(e), target);
        }
    }
    events
        .iter()
        .map(|e| {
            let id = id_of(e);
            let rel = relation_of(e);
            let is_root = roots.contains(&id);
            let thread_root = if is_root {
                Some(id.clone())
            } else if let Some(r) = thread_of.get(&id) {
                Some(r.clone())
            } else if let Some((_, target)) = &rel {
                // A relation (reaction, edit, reply) to a thread reply is filed in that thread.
                thread_of.get(target).cloned()
            } else {
                None
            };
            TimelineEvent {
                id,
                sender: e
                    .get("sender")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                thread_root,
                is_thread_root: is_root,
                rel_type: rel.as_ref().map(|r| r.0.clone()),
                rel_event_id: rel.map(|r| r.1),
                ts: e
                    .get("origin_server_ts")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            }
        })
        .collect()
}

/// Whether an event is an edit (`m.replace`).
pub fn is_edit(event: &Value) -> bool {
    relation_of(event).is_some_and(|(t, _)| t == "m.replace")
}

/// What the preview logic makes of an event: `Some` for a message row, `None` for state events,
/// reactions and everything else.
pub struct Previewable<'a> {
    /// The text.
    pub text: String,
    /// `origin_server_ts`.
    pub ts: u64,
    /// The event.
    pub event: &'a Value,
}

/// `classify` + `previewText` for one raw event. `undecryptable` marks an `m.room.encrypted` the
/// SDK could not decrypt (or has not yet).
pub fn previewable(event: &Value, undecryptable: bool) -> Option<Previewable<'_>> {
    let ty = event.get("type").and_then(Value::as_str)?;
    let redacted = event.pointer("/unsigned/redacted_because").is_some();
    let empty = Value::Object(Default::default());
    let content = event.get("content").unwrap_or(&empty);
    let mut content_owned;
    let content = if content.is_object()
        && content.get("body").and_then(Value::as_str).is_some()
        && relation_has_reply(event)
    {
        content_owned = content.clone();
        let stripped = text::strip_reply_fallback(content["body"].as_str().unwrap_or(""));
        content_owned["body"] = Value::String(stripped);
        &content_owned
    } else {
        content
    };
    let enc = ty == "m.room.encrypted" || undecryptable;
    if ty != "m.room.message" && !enc {
        return None;
    }
    Some(Previewable {
        text: text::preview_text(PreviewSource {
            redacted,
            undecryptable: enc && ty == "m.room.encrypted",
            content,
        }),
        ts: event
            .get("origin_server_ts")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        event,
    })
}

fn relation_has_reply(event: &Value) -> bool {
    event
        .pointer("/content/m.relates_to/m.in_reply_to/event_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

/// The content an event shows after edits: the `m.new_content` of the newest later `m.replace` by the
/// same sender that targets it (matrix.md §3.8 "Edit application"), else the event's own content.
fn with_latest_edit(events: &[Value], index: usize) -> Value {
    let e = &events[index];
    let id = e.get("event_id").and_then(Value::as_str).unwrap_or("");
    let sender = e.get("sender").and_then(Value::as_str).unwrap_or("");
    let edit = events[index + 1..].iter().rev().find(|c| {
        c.get("sender").and_then(Value::as_str) == Some(sender)
            && c.pointer("/unsigned/redacted_because").is_none()
            && relation_of(c).is_some_and(|(t, target)| t == "m.replace" && target == id)
            && c.pointer("/content/m.new_content").is_some()
    });
    match edit {
        Some(c) => {
            let mut out = e.clone();
            out["content"] = c["content"]["m.new_content"].clone();
            out
        }
        None => e.clone(),
    }
}

/// The room list's preview (store.ts `toPublicRoom`): the newest main-timeline message row, then
/// the newest thread reply when it is strictly newer, prefixed `🧵 `. `events` is oldest first.
/// Returns `(last_ts, preview)`.
pub fn room_preview(events: &[Value], is_undecryptable: &dyn Fn(&Value) -> bool) -> (u64, String) {
    let classified = classify(events);
    let mut main: Option<(u64, String)> = None;
    let mut thread: Option<(u64, String)> = None;
    for (i, (e, c)) in events.iter().zip(&classified).enumerate().rev() {
        if main.is_some() && thread.is_some() {
            break;
        }
        if is_edit(e) {
            continue;
        }
        let in_thread = c.thread_root.is_some() && !c.is_thread_root;
        let shown = with_latest_edit(events, i);
        let Some(p) = previewable(&shown, is_undecryptable(e)) else {
            continue;
        };
        if in_thread {
            if thread.is_none() && c.rel_type.as_deref() == Some("m.thread") {
                thread = Some((p.ts, p.text));
            }
        } else if main.is_none() {
            main = Some((p.ts, p.text));
        }
    }
    let (mut last_ts, mut preview) = main.unwrap_or((0, String::new()));
    if let Some((ts, t)) = thread
        && ts > last_ts
    {
        last_ts = ts;
        preview = format!("🧵 {t}");
    }
    (last_ts, preview)
}
