//! Timeline items to rows (matrix.md §3.5.1): the classification order of the TypeScript store
//! made over matrix-sdk-ui's items, with the content read from the events' JSON so the validators
//! of `attach` see exactly what the TypeScript saw.

use std::collections::HashMap;

use matrix_sdk::ruma::events::AnySyncTimelineEvent;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk_ui::timeline::{
    EmbeddedEvent, EncryptedMessage, EventSendState, EventTimelineItem, MsgLikeKind,
    ReactionsByKeyBySender, ThreadSummary, TimelineDetails, TimelineItem, TimelineItemContent,
    TimelineItemKind,
};
use pa_matrix_session::utd;
use serde_json::{Value, json};

use crate::attach;
use crate::compat::MemberNames;
use crate::text::{self, PreviewSource};
use crate::vm::{DecryptError, EventVm, ReactionVm, ReplyVm, RowKind, SendState, ThreadInfoVm};

/// What the quote of a reply needs to know about its target.
#[derive(Debug, Clone)]
pub struct QuoteSource {
    /// Sender.
    pub sender: String,
    /// The target's current content.
    pub content: Value,
    /// Deleted.
    pub redacted: bool,
    /// Undecryptable.
    pub undecryptable: bool,
}

/// The loaded window as the quote lookup sees it (`room.findEventById`).
#[derive(Debug, Default)]
pub struct QuoteIndex(pub HashMap<String, QuoteSource>);

/// What mapping a row needs besides the item.
pub struct RowCtx<'a> {
    /// Our own user id.
    pub own_user: &'a str,
    /// Member names of the room.
    pub names: &'a MemberNames,
    /// We are joined (a redaction needs it).
    pub joined: bool,
    /// Power to redact our own events.
    pub can_redact_own: bool,
    /// Power to redact other people's events.
    pub can_redact_other: bool,
    /// The row is drawn in a thread view.
    pub in_thread: bool,
    /// The loaded window.
    pub quotes: &'a QuoteIndex,
    /// Reactions to the root of the open thread: the SDK files them in the room's timeline, not in
    /// the thread's, so a thread view takes them from the event cache.
    pub root_reactions: &'a [ReactionVm],
    /// The root of the open thread.
    pub thread_root: Option<&'a str>,
}

fn raw_json(raw: &Raw<AnySyncTimelineEvent>) -> Option<Value> {
    serde_json::from_str(raw.json().get()).ok()
}

/// The content of an item as JSON, plus whether it is redacted or undecryptable.
struct Resolved {
    /// Content to draw (the newest edit's `m.new_content` when edited).
    content: Value,
    /// Content of the original event, where the relation lives.
    original: Value,
    redacted: bool,
    undecryptable: Option<EncryptedMessage>,
    edited: bool,
    is_message: bool,
}

fn resolve(item: &EventTimelineItem) -> Option<Resolved> {
    let m = match item.content() {
        TimelineItemContent::MsgLike(m) => m,
        // A message the SDK could not type (an `m.image` with no address, say) is still a row: the
        // validators of `attach` decide what it shows (`(this attachment has no address)`).
        TimelineItemContent::FailedToParseMessageLike { event_type, .. }
            if event_type.to_string() == "m.room.message" =>
        {
            let original = item
                .original_json()
                .and_then(raw_json)
                .and_then(|e| e.get("content").cloned())?;
            return Some(Resolved {
                content: original.clone(),
                original,
                redacted: false,
                undecryptable: None,
                edited: false,
                is_message: true,
            });
        }
        _ => return None,
    };
    match &m.kind {
        MsgLikeKind::Redacted => Some(Resolved {
            content: json!({}),
            original: json!({}),
            redacted: true,
            undecryptable: None,
            edited: false,
            is_message: true,
        }),
        MsgLikeKind::UnableToDecrypt(e) => Some(Resolved {
            content: json!({}),
            original: json!({}),
            redacted: false,
            undecryptable: Some(e.clone()),
            edited: false,
            is_message: false,
        }),
        MsgLikeKind::Message(msg) => {
            let original = item
                .original_json()
                .and_then(raw_json)
                .and_then(|e| e.get("content").cloned())
                .or_else(|| serde_json::to_value(msg.msgtype()).ok())
                .unwrap_or_else(|| json!({}));
            let edit = item.latest_edit_json().and_then(raw_json).and_then(|e| {
                e.get("content")
                    .and_then(|c| c.get("m.new_content"))
                    .cloned()
            });
            let mut content = edit.clone().unwrap_or_else(|| original.clone());
            // A pending local echo has no JSON: its typed content is the content.
            if item.original_json().is_none()
                && let Ok(v) = serde_json::to_value(msg.msgtype())
            {
                content = v;
            }
            Some(Resolved {
                content,
                original,
                redacted: false,
                undecryptable: None,
                edited: edit.is_some(),
                is_message: true,
            })
        }
        _ => None,
    }
}

fn utd_code(e: &EncryptedMessage) -> &'static str {
    use matrix_sdk_ui::timeline::EncryptedMessage as E;
    match e {
        E::MegolmV1AesSha2 { cause, .. } => match format!("{cause:?}").as_str() {
            "SentBeforeWeJoined" => "HISTORICAL_MESSAGE_USER_NOT_JOINED",
            "VerificationViolation" => "SENDER_IDENTITY_PREVIOUSLY_VERIFIED",
            "UnsignedDevice" => "UNSIGNED_SENDER_DEVICE",
            "UnknownDevice" => "UNKNOWN_SENDER_DEVICE",
            "HistoricalMessageAndBackupIsDisabled" => "HISTORICAL_MESSAGE_BACKUP_UNCONFIGURED",
            "HistoricalMessageAndDeviceIsUnverified" => "HISTORICAL_MESSAGE_NO_KEY_BACKUP",
            "WithheldForUnverifiedOrInsecureDevice" => "MEGOLM_KEY_WITHHELD_FOR_UNVERIFIED_DEVICE",
            "WithheldBySender" => "MEGOLM_KEY_WITHHELD",
            _ => "MEGOLM_UNKNOWN_INBOUND_SESSION_ID",
        },
        _ => utd::UNKNOWN_ERROR,
    }
}

fn decrypt_error(e: &EncryptedMessage) -> DecryptError {
    let u = utd::describe_code(Some(utd_code(e)));
    DecryptError {
        code: u.code,
        text: u.text.to_owned(),
        action: u.action,
    }
}

fn reply_target_of(item: &EventTimelineItem, original: &Value) -> Option<String> {
    if let TimelineItemContent::MsgLike(m) = item.content()
        && let Some(r) = &m.in_reply_to
    {
        return Some(r.event_id.to_string());
    }
    original
        .pointer("/m.relates_to/m.in_reply_to/event_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn reactions_of(reactions: &ReactionsByKeyBySender, ctx: &RowCtx<'_>) -> Vec<ReactionVm> {
    reactions
        .iter()
        .filter(|(_, senders)| !senders.is_empty())
        .map(|(key, senders)| {
            let mine = senders
                .iter()
                .find(|(u, _)| u.as_str() == ctx.own_user)
                .map(|(_, i)| i);
            ReactionVm {
                key: key.clone(),
                count: senders.len() as u32,
                mine: mine.is_some(),
                pending: mine.is_some_and(|i| i.send_state.is_some()),
                sender_names: senders
                    .keys()
                    .map(|u| ctx.names.name_or_id(u.as_str()))
                    .collect(),
            }
        })
        .collect()
}

fn embedded_preview(e: &EmbeddedEvent) -> (String, String, u64) {
    let (content, redacted, undecryptable) = match &e.content {
        TimelineItemContent::MsgLike(m) => match &m.kind {
            MsgLikeKind::Message(msg) => (
                serde_json::to_value(msg.msgtype()).unwrap_or_else(|_| json!({})),
                false,
                false,
            ),
            MsgLikeKind::Redacted => (json!({}), true, false),
            MsgLikeKind::UnableToDecrypt(_) => (json!({}), false, true),
            _ => (json!({}), false, false),
        },
        _ => (json!({}), false, false),
    };
    let preview = text::preview_text(PreviewSource {
        redacted,
        undecryptable,
        content: &content,
    });
    (e.sender.to_string(), preview, u64::from(e.timestamp.0))
}

fn thread_info(
    item: &EventTimelineItem,
    summary: &ThreadSummary,
    res: &Resolved,
    ctx: &RowCtx<'_>,
) -> ThreadInfoVm {
    let root_id = item.event_id().map(ToString::to_string).unwrap_or_default();
    let root_preview = text::preview_text(PreviewSource {
        redacted: res.redacted,
        undecryptable: res.undecryptable.is_some(),
        content: &res.content,
    });
    let mut info = ThreadInfoVm {
        root_id,
        count: summary.num_replies,
        root_preview,
        root_sender_name: ctx.names.name_or_id(item.sender().as_str()),
        ..Default::default()
    };
    if let TimelineDetails::Ready(latest) = &summary.latest_event {
        let (sender, preview, ts) = embedded_preview(latest);
        info.last_sender_name = ctx.names.name_or_id(&sender);
        info.last_preview = preview;
        info.last_ts = ts;
    }
    info
}

/// Maps one timeline item to a row; `None` for everything the panel does not draw (state events,
/// stickers, polls, virtual items, ...).
pub fn event_vm(item: &TimelineItem, ctx: &RowCtx<'_>) -> Option<EventVm> {
    let TimelineItemKind::Event(ev) = item.kind() else {
        return None;
    };
    let res = resolve(ev)?;
    let echo = match ev.send_state() {
        None => SendState::Sent,
        Some(EventSendState::SendingFailed { error, .. }) => SendState::Failed(error.to_string()),
        Some(_) => SendState::Sending,
    };
    let redacted = res.redacted || ev.redaction_send_state().is_some();
    let sender = ev.sender().to_string();
    let event_id = ev.event_id().map(ToString::to_string);
    let readable = res.undecryptable.is_none() && res.is_message;

    // The body of a reply has its fallback stripped, on a copy.
    let reply_id = if readable && !redacted {
        reply_target_of(ev, &res.original)
    } else {
        None
    };
    let mut content = if readable && !redacted {
        res.content.clone()
    } else {
        json!({})
    };
    if reply_id.is_some()
        && let Some(body) = content.get("body").and_then(Value::as_str)
    {
        let stripped = text::strip_reply_fallback(body);
        if stripped != body {
            content["body"] = Value::String(stripped);
        }
    }

    let kind = if let Some(e) = &res.undecryptable {
        RowKind::Encrypted {
            decrypting: false,
            error: Some(decrypt_error(e)),
        }
    } else {
        let msgtype = content
            .get("msgtype")
            .and_then(Value::as_str)
            .unwrap_or("m.text")
            .to_owned();
        let body = content
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let formatted = (content.get("format").and_then(Value::as_str)
            == Some("org.matrix.custom.html"))
        .then(|| {
            content
                .get("formatted_body")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .flatten();
        RowKind::Message {
            msgtype,
            body,
            formatted,
            image: attach::image_content_of(&content).map(Box::new),
            file: attach::file_content_of(&content).map(Box::new),
            content: content.clone(),
        }
    };

    let mut vm = EventVm {
        event_id: event_id.clone(),
        txn_id: ev.transaction_id().map(ToString::to_string),
        sender: sender.clone(),
        sender_name: ctx.names.name_or_id(&sender),
        ts: u64::from(ev.timestamp().0),
        echo: echo.clone(),
        redacted,
        edited: false,
        in_thread: ctx.in_thread,
        kind,
        reactions: Vec::new(),
        reply: None,
        thread: None,
        can_edit: false,
        can_redact: false,
    };
    if redacted {
        return Some(vm);
    }
    vm.reactions = reactions_of(ev.reactions(), ctx);
    if vm.reactions.is_empty()
        && ctx.thread_root.is_some()
        && ctx.thread_root == event_id.as_deref()
    {
        vm.reactions = ctx.root_reactions.to_vec();
    }
    if let TimelineItemContent::MsgLike(m) = ev.content()
        && !ctx.in_thread
        && let Some(summary) = &m.thread_summary
        && event_id.is_some()
    {
        vm.thread = Some(thread_info(ev, summary, &res, ctx));
    }
    if let Some(id) = reply_id {
        vm.reply = Some(match ctx.quotes.0.get(&id) {
            None => ReplyVm {
                event_id: id,
                sender: String::new(),
                sender_name: String::new(),
                text: String::new(),
                missing: true,
            },
            Some(q) => ReplyVm {
                sender_name: ctx.names.name_or_id(&q.sender),
                sender: q.sender.clone(),
                text: text::preview_text(PreviewSource {
                    redacted: q.redacted,
                    undecryptable: q.undecryptable,
                    content: &q.content,
                }),
                missing: false,
                event_id: id,
            },
        });
    }
    vm.edited = res.edited;
    if event_id.is_some() && ctx.joined && echo == SendState::Sent {
        let own = sender == ctx.own_user;
        vm.can_redact = if own {
            ctx.can_redact_own
        } else {
            ctx.can_redact_other
        };
    }
    let msgtype = content
        .get("msgtype")
        .and_then(Value::as_str)
        .unwrap_or("m.text");
    vm.can_edit = event_id.is_some()
        && echo == SendState::Sent
        && sender == ctx.own_user
        && res.undecryptable.is_none()
        && matches!(msgtype, "m.text" | "m.emote" | "m.notice");
    Some(vm)
}

/// Indexes the loaded items for the quote lookup.
pub fn quote_index<'a>(
    items: impl IntoIterator<Item = &'a std::sync::Arc<TimelineItem>>,
) -> QuoteIndex {
    let mut idx = QuoteIndex::default();
    for item in items {
        let TimelineItemKind::Event(ev) = item.kind() else {
            continue;
        };
        let Some(id) = ev.event_id() else { continue };
        let Some(res) = resolve(ev) else { continue };
        idx.0.insert(
            id.to_string(),
            QuoteSource {
                sender: ev.sender().to_string(),
                content: res.content,
                redacted: res.redacted || ev.redaction_send_state().is_some(),
                undecryptable: res.undecryptable.is_some(),
            },
        );
    }
    idx
}
