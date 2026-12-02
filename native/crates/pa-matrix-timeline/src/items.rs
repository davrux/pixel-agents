//! From rows to what is drawn (timeline.ts:1339-1484, MATRIX-48/49/50/51/52): the 400-row window,
//! day separators, sender groups, the sent check, and what each row's body is. Pure functions, so
//! the layout rules are testable without a window.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use pa_matrix_model::attach::{FileContent, ImageContent};
use pa_matrix_model::{EventVm, RowKind, SendState};
use pa_matrix_session::utd::UtdAction;
use pa_text::{RichText, SpanStyle};

use crate::fmt::{LinkSeg, LocalClock, day_label, linkify};
use crate::richhtml::{self, Rendered};

/// Never more rows than this are alive at once.
pub const MAX_ROWS: usize = 400;
/// How much of the window sits above the row the reader is looking at.
pub const TRIM_KEEP_ABOVE: usize = MAX_ROWS / 2;
/// Sender grouping window, ms.
pub const GROUP_WINDOW_MS: i64 = 5 * 60_000;
/// Readers shown as avatars before `+n`.
pub const MAX_RECEIPT_AVATARS: usize = 3;

/// `(message deleted)`.
pub const DELETED_TEXT: &str = "(message deleted)";
/// A row still decrypting.
pub const DECRYPTING_TEXT: &str = "\u{1f512} Decrypting\u{2026}";
/// `No messages yet — say hello.`
pub const EMPTY_ROOM: &str = "No messages yet \u{2014} say hello.";
/// `Loading this thread…`
pub const EMPTY_THREAD: &str = "Loading this thread\u{2026}";

/// The first row to keep of `len` renderable rows (matrix.md MATRIX-50): the newest 400 when the
/// reader is pinned, else 200 above the anchor row, clamped to the loaded rows.
pub fn window_start(len: usize, keep_bottom: bool, anchor_index: Option<usize>) -> usize {
    if len <= MAX_ROWS {
        return 0;
    }
    let max_start = len - MAX_ROWS;
    if keep_bottom {
        return max_start;
    }
    match anchor_index {
        Some(at) => at.saturating_sub(TRIM_KEEP_ABOVE).min(max_start),
        None => max_start,
    }
}

/// What the top of the timeline says (MATRIX-51).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopState {
    /// `Load earlier messages`.
    More,
    /// `Loading…`.
    Loading,
    /// `Beginning of the room.` / `Start of this thread.`
    Start(&'static str),
    /// `Could not load messages. <error> Retry`.
    Error(String),
}

/// The top element for the pagination state.
pub fn top_state(loading: bool, at_start: bool, error: &str, in_thread: bool) -> TopState {
    if !error.is_empty() {
        TopState::Error(error.to_owned())
    } else if loading {
        TopState::Loading
    } else if at_start {
        TopState::Start(if in_thread {
            "Start of this thread."
        } else {
            "Beginning of the room."
        })
    } else {
        TopState::More
    }
}

/// One drawn item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// The top element (pagination state).
    Top,
    /// The crypto notice slot.
    Notice,
    /// A day separator.
    Day(String),
    /// A sender header; the index is into the window's rows.
    Header(usize),
    /// A message row; the index is into the window's rows.
    Row(usize),
    /// The empty-timeline line.
    Empty,
}

/// The layout of one render.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// Items in order.
    pub items: Vec<Item>,
    /// A stable key per item (heights and anchors are remembered by it).
    pub keys: Vec<u64>,
    /// Index into the full row list of the window's first row.
    pub first_row: usize,
    /// Rows in the window.
    pub rows: usize,
    /// The event id that carries the `✓` (our newest confirmed row).
    pub sent_check: Option<String>,
}

/// What a layout needs besides the rows.
pub struct LayoutOpts<'a> {
    /// Our own user id.
    pub own_user: &'a str,
    /// Current time, ms.
    pub now_ms: i64,
    /// Local calendar.
    pub clock: &'a dyn LocalClock,
    /// The reader sits at the bottom or a pin is pending.
    pub keep_bottom: bool,
    /// The row key the reader is looking at (to slide the window around).
    pub anchor_key: Option<&'a str>,
    /// A notice is shown at the top.
    pub notice: bool,
    /// The top element says something besides `Load earlier messages` AND the list is empty:
    /// whether `Loading…`/an error suppresses the empty line.
    pub loading_or_error: bool,
}

fn hash_of(tag: &str, s: &str, n: usize) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tag.hash(&mut h);
    s.hash(&mut h);
    n.hash(&mut h);
    h.finish()
}

/// Lays `rows` out: window, day separators, groups, sent check.
pub fn layout(rows: &[EventVm], o: &LayoutOpts<'_>) -> Layout {
    let anchor_at = o
        .anchor_key
        .and_then(|k| rows.iter().position(|r| r.key() == k));
    let start = window_start(rows.len(), o.keep_bottom, anchor_at);
    let end = (start + MAX_ROWS).min(rows.len());
    let win = &rows[start..end];

    let mut sent_check = None;
    for r in win.iter().rev() {
        if r.sender != o.own_user || r.echo != SendState::Sent || r.redacted {
            continue;
        }
        sent_check = r.event_id.clone();
        break;
    }

    let mut items = vec![Item::Top];
    let mut keys = vec![hash_of("top", "", 0)];
    if o.notice {
        items.push(Item::Notice);
        keys.push(hash_of("notice", "", 0));
    }
    let mut last_day: Option<String> = None;
    let mut group: Option<(String, i64)> = None;
    let mut day_seen: HashMap<String, usize> = HashMap::new();
    for (i, ev) in win.iter().enumerate() {
        let day = day_label(ev.ts as i64, o.now_ms, o.clock);
        if last_day.as_deref() != Some(day.as_str()) {
            let n = day_seen.entry(day.clone()).or_insert(0);
            keys.push(hash_of("day", &day, *n));
            *n += 1;
            items.push(Item::Day(day.clone()));
            last_day = Some(day);
            group = None;
        }
        let within = group.as_ref().is_some_and(|(s, last)| {
            *s == ev.sender && (ev.ts as i64 - *last).abs() <= GROUP_WINDOW_MS
        });
        if !within {
            items.push(Item::Header(i));
            keys.push(hash_of("hdr", &ev.key(), 0));
            group = Some((ev.sender.clone(), ev.ts as i64));
        } else if let Some(g) = &mut group {
            g.1 = ev.ts as i64;
        }
        items.push(Item::Row(i));
        keys.push(hash_of("row", &ev.key(), 0));
    }
    if items.len() == if o.notice { 2 } else { 1 } && !o.loading_or_error {
        items.push(Item::Empty);
        keys.push(hash_of("empty", "", 0));
    }
    Layout {
        items,
        keys,
        first_row: start,
        rows: win.len(),
        sent_check,
    }
}

/// The key a row is remembered by (the anchor).
pub fn row_key(ev: &EventVm) -> String {
    ev.key()
}

/// What one row's body is, in the order of MATRIX-49.
#[derive(Debug, Clone, PartialEq)]
pub enum RowBody {
    /// `(message deleted)`.
    Deleted,
    /// `🔒 Decrypting…`.
    Decrypting,
    /// Undecryptable: the line, the tooltip code, the action link.
    Failure {
        /// The line shown.
        text: String,
        /// Tooltip.
        code: String,
        /// `Unlock` / `Verify`.
        action: Option<UtdAction>,
    },
    /// A picture with an address.
    Picture(Box<ImageContent>),
    /// A file chip.
    File(Box<FileContent>),
    /// `📎 <body> (this attachment has no address)`.
    NoAddress(String),
    /// A formatted body.
    Rich(Rendered),
    /// A linkified plain body.
    Plain(RichText),
}

/// The classified body and the row's style flags.
#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    /// What is drawn.
    pub body: RowBody,
    /// `m.notice`: muted.
    pub notice: bool,
    /// `m.emote`: `* ` in front.
    pub emote: bool,
}

/// `[…text with link spans…]` for a plain body: `https?://[^\s<]+` links.
pub fn plain_rich(body: &str) -> RichText {
    let mut out = RichText::default();
    for seg in linkify(body) {
        match seg {
            LinkSeg::Text(t) => {
                out.push(t, SpanStyle::default());
            }
            LinkSeg::Link(u) => {
                out.push(
                    u.clone(),
                    SpanStyle {
                        link: Some(u),
                        ..SpanStyle::default()
                    },
                );
            }
        }
    }
    out
}

/// Classifies a row.
pub fn classify(ev: &EventVm) -> RowView {
    let plain = |body: RowBody| RowView {
        body,
        notice: false,
        emote: false,
    };
    if ev.redacted {
        return plain(RowBody::Deleted);
    }
    match &ev.kind {
        RowKind::Encrypted { decrypting, error } => {
            if *decrypting {
                return plain(RowBody::Decrypting);
            }
            if let Some(e) = error {
                return plain(RowBody::Failure {
                    text: e.text.clone(),
                    code: e.code.clone(),
                    action: e.action,
                });
            }
            plain(RowBody::Decrypting)
        }
        RowKind::Message {
            msgtype,
            body,
            formatted,
            image,
            file,
            ..
        } => {
            let notice = msgtype == "m.notice";
            let emote = msgtype == "m.emote";
            let with = |b: RowBody| RowView {
                body: b,
                notice,
                emote,
            };
            if let Some(i) = image {
                return with(RowBody::Picture(i.clone()));
            }
            if let Some(f) = file {
                return with(RowBody::File(f.clone()));
            }
            if matches!(
                msgtype.as_str(),
                "m.image" | "m.file" | "m.audio" | "m.video"
            ) {
                return with(RowBody::NoAddress(format!(
                    "\u{1f4ce} {body} (this attachment has no address)"
                )));
            }
            if let Some(f) = formatted
                && !f.is_empty()
                && let Some(r) = richhtml::render(f)
            {
                return with(RowBody::Rich(r));
            }
            with(RowBody::Plain(plain_rich(body)))
        }
    }
}

/// How an edited row ends: `(edited)`, except on a picture.
pub fn shows_edited(ev: &EventVm, v: &RowView) -> bool {
    ev.edited && !matches!(v.body, RowBody::Picture(_))
}
