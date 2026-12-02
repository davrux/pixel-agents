//! The notification pipeline (MATRIX-90, MATRIX-91, MATRIX-92; notify.ts, store.ts:810-928).
//!
//! [`Notifier`] is the port of `MatrixNotifier`: it knows nothing about the SDK. The driver
//! (`engine`) extracts a [`Candidate`] from a live event, asks the push rules, and hands it here;
//! this decides whether it interrupts the user and words it. The coalescing timer is the driver's:
//! after [`Notifier::consider`] it asks [`Notifier::wants_timer`] and calls [`Notifier::flush`]
//! 1.2 s later, which is what makes every rule testable without a clock. Scenarios recorded from
//! the TypeScript class (`tests/fixtures/notify.json`) replay against this one operation by
//! operation.
//!
//! [`NotificationPipeline`] is the public face the scaffold declared (`on_event`), a thin owner of
//! a [`Notifier`] with the 1.2 s window on a monotonic clock.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use pa_shared::js;

/// Caps of the OS notification (pa-platform clamps to the same numbers, SHELL-23).
pub const TITLE_MAX: usize = 120;
/// Caps of the OS notification (pa-platform clamps to the same numbers, SHELL-23).
pub const BODY_MAX: usize = 500;
/// How long a burst is gathered (notify.ts:101).
pub const COALESCE: Duration = Duration::from_millis(1200);
/// Body length before the OS (notify.ts:106).
pub const MAX_BODY_CHARS: usize = 140;
/// Title length before the OS (notify.ts:107).
pub const MAX_TITLE_CHARS: usize = 64;
/// Dedupe set size, FIFO (notify.ts:111).
pub const SEEN_CAP: usize = 500;

/// `message`, `picture` or `file` (`notifyKindOf`: `m.image` is a picture, `m.file|m.audio|m.video`
/// a file, everything else a message).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text and anything else.
    Message,
    /// `m.image`.
    Picture,
    /// `m.file`, `m.audio`, `m.video`.
    File,
}

impl Kind {
    /// `notifyKindOf(msgtype)`.
    pub fn of_msgtype(msgtype: &str) -> Kind {
        match msgtype {
            "m.image" => Kind::Picture,
            "m.file" | "m.audio" | "m.video" => Kind::File,
            _ => Kind::Message,
        }
    }
}

/// The preferences (MATRIX-93), read at the moment they matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    /// Master switch.
    pub enabled: bool,
    /// Put the message text in the body.
    pub show_body: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            enabled: true,
            show_body: false,
        }
    }
}

/// What the reader is attending to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Attention {
    /// The docked window is open.
    pub panel_open: bool,
    /// The app window is focused and visible.
    pub app_focused: bool,
    /// The room on screen.
    pub open_room_id: Option<String>,
}

/// One message worth considering. Every string is remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Dedupe key.
    pub event_id: String,
    /// Room id.
    pub room_id: String,
    /// Room name.
    pub room_name: String,
    /// Direct chat (MATRIX-37).
    pub is_dm: bool,
    /// Sender display name.
    pub sender_name: String,
    /// The homeserver's push rules said notify.
    pub push_notify: bool,
    /// The push rules set the highlight tweak.
    pub is_highlight: bool,
    /// The raw `body` of the event.
    pub preview: String,
    /// What it is.
    pub kind: Kind,
}

/// One invitation worth announcing. Every string is remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteCandidate {
    /// Room name.
    pub room_name: String,
    /// Display name of the inviter, empty when unknown.
    pub inviter_name: String,
    /// Our own invite member event said `is_direct: true` (not the MATRIX-37 rule).
    pub is_dm: bool,
}

/// A notification to hand to the OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    /// Title.
    pub title: String,
    /// Body.
    pub body: String,
}

struct Pending {
    room_name: String,
    is_dm: bool,
    count: usize,
    senders: HashSet<String>,
    last_sender: String,
    last_preview: String,
    last_kind: Kind,
    any_highlight: bool,
}

/// `MatrixNotifier`.
#[derive(Default)]
pub struct Notifier {
    seen: HashSet<String>,
    seen_order: VecDeque<String>,
    /// Insertion order of rooms, as a JS `Map` iterates.
    pending: Vec<(String, Pending)>,
    armed: bool,
}

/// `clean` (notify.ts:130-137): remove `<` and `>`; replace C0/C1 controls and the bidi and
/// zero-width format characters with a space; collapse JS whitespace runs; trim; cut to `max`
/// UTF-16 units with an ellipsis. A cut inside a surrogate pair leaves U+FFFD, as it does when
/// Electron's main process receives the lone surrogate.
pub fn clean(s: &str, max: usize) -> String {
    let mut flat = String::with_capacity(s.len());
    let mut last_space = false;
    for c in s.chars() {
        if c == '<' || c == '>' {
            continue;
        }
        let c = if matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            ' '
        } else {
            c
        };
        if js::is_js_whitespace(c) {
            if !last_space {
                flat.push(' ');
                last_space = true;
            }
        } else {
            flat.push(c);
            last_space = false;
        }
    }
    let flat = js::trim(&flat);
    if js::utf16_len(flat) > max {
        let mut out = pa_platform::notify::slice_utf16(flat, max.saturating_sub(1));
        out.push('…');
        out
    } else {
        flat.to_owned()
    }
}

impl Notifier {
    /// A notifier with nothing seen and nothing pending.
    pub fn new() -> Notifier {
        Notifier::default()
    }

    /// Offer one message (`consider`). Returns nothing: the notification leaves at [`flush`](Self::flush).
    pub fn consider(&mut self, c: &Candidate, prefs: Prefs, at: &Attention) {
        // Dedupe before anything else, so an event that reaches us twice can never be notified
        // twice, whichever gate it passes; and before the enabled check, so an event dropped
        // while notifications were off never notifies later (§3.11).
        if self.seen.contains(&c.event_id) {
            return;
        }
        self.remember(&c.event_id);
        if !prefs.enabled || !c.push_notify {
            return;
        }
        let engaged = at.panel_open && at.app_focused;
        if engaged && at.open_room_id.as_deref() == Some(c.room_id.as_str()) {
            return;
        }
        if engaged && !c.is_highlight && !c.is_dm {
            return;
        }
        if let Some((_, p)) = self.pending.iter_mut().find(|(r, _)| *r == c.room_id) {
            p.count += 1;
            p.room_name = c.room_name.clone();
            p.senders.insert(c.sender_name.clone());
            p.last_sender = c.sender_name.clone();
            p.last_preview = c.preview.clone();
            p.last_kind = c.kind;
            p.any_highlight = p.any_highlight || c.is_highlight;
        } else {
            self.pending.push((
                c.room_id.clone(),
                Pending {
                    room_name: c.room_name.clone(),
                    is_dm: c.is_dm,
                    count: 1,
                    senders: HashSet::from([c.sender_name.clone()]),
                    last_sender: c.sender_name.clone(),
                    last_preview: c.preview.clone(),
                    last_kind: c.kind,
                    any_highlight: c.is_highlight,
                },
            ));
        }
        self.armed = true;
    }

    /// Announce one invitation now (`invite`). Push rules are not consulted; sent whenever
    /// notifications are on unless the reader has the panel open in a focused app.
    pub fn invite(
        &mut self,
        c: &InviteCandidate,
        prefs: Prefs,
        at: &Attention,
    ) -> Option<Outgoing> {
        if !prefs.enabled {
            return None;
        }
        if at.panel_open && at.app_focused {
            return None;
        }
        let who = clean(&c.inviter_name, MAX_TITLE_CHARS);
        let room = clean(&c.room_name, MAX_TITLE_CHARS);
        let body = if c.is_dm {
            if !who.is_empty() && who != room {
                format!("{who} wants to chat with you")
            } else {
                "Wants to chat with you".to_owned()
            }
        } else if !who.is_empty() {
            format!("{who} invited you")
        } else {
            "You were invited".to_owned()
        };
        let title = if !room.is_empty() {
            room
        } else if !who.is_empty() {
            who
        } else {
            "Matrix".to_owned()
        };
        Some(Outgoing { title, body })
    }

    /// Whether a burst is being gathered, i.e. the driver should call [`flush`](Self::flush)
    /// after [`COALESCE`] (the first message of a burst starts the clock; later ones join it).
    pub fn wants_timer(&self) -> bool {
        self.armed
    }

    /// Fires everything gathered, one notification per room in insertion order, with `show_body`
    /// as read now.
    pub fn flush(&mut self, prefs: Prefs) -> Vec<Outgoing> {
        self.armed = false;
        let rooms = std::mem::take(&mut self.pending);
        rooms
            .into_iter()
            .map(|(_, p)| {
                let title = clean(&p.room_name, MAX_TITLE_CHARS);
                Outgoing {
                    title: if title.is_empty() {
                        "Matrix".to_owned()
                    } else {
                        title
                    },
                    body: body_for(&p, prefs.show_body),
                }
            })
            .collect()
    }

    /// Drops what was gathered without firing it (a sign-out must not pop a notification for a
    /// session that is gone).
    pub fn reset(&mut self) {
        self.armed = false;
        self.pending.clear();
    }

    /// `destroy`: reset and forget what was seen.
    pub fn destroy(&mut self) {
        self.reset();
        self.seen.clear();
        self.seen_order.clear();
    }

    fn remember(&mut self, id: &str) {
        self.seen.insert(id.to_owned());
        self.seen_order.push_back(id.to_owned());
        while self.seen.len() > SEEN_CAP {
            match self.seen_order.pop_front() {
                Some(old) => {
                    self.seen.remove(&old);
                }
                None => break,
            }
        }
    }
}

fn body_for(p: &Pending, show_body: bool) -> String {
    let who = clean(&p.last_sender, MAX_TITLE_CHARS);
    let one_sender = p.senders.len() == 1;
    if p.count == 1 {
        if show_body && !js::trim(&p.last_preview).is_empty() {
            let text = clean(&p.last_preview, MAX_BODY_CHARS);
            return if p.is_dm {
                text
            } else {
                clean(&format!("{who}: {text}"), MAX_BODY_CHARS)
            };
        }
        if p.any_highlight {
            return if p.is_dm {
                "Mentioned you".to_owned()
            } else {
                format!("{who} mentioned you")
            };
        }
        return match (p.last_kind, p.is_dm) {
            (Kind::Picture, true) => "Sent a picture".to_owned(),
            (Kind::Picture, false) => format!("{who} sent a picture"),
            (Kind::File, true) => "Sent a file".to_owned(),
            (Kind::File, false) => format!("{who} sent a file"),
            (Kind::Message, true) => "New message".to_owned(),
            (Kind::Message, false) => format!("{who} sent a message"),
        };
    }
    let base = if one_sender && !p.is_dm {
        format!("{} new messages from {who}", p.count)
    } else {
        format!("{} new messages", p.count)
    };
    if p.any_highlight {
        format!("{base}, including a mention")
    } else {
        base
    }
}

/// What the live-event driver extracts before asking the pipeline (store.ts:840-894).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// Not yet through the first complete sync: drop.
    NotPrepared,
    /// Ciphertext that may still decrypt: park its id and stop.
    Park,
    /// A permanent decryption failure: drop.
    Failed,
    /// Pass on to push rules.
    Go,
}

/// The decision order of §4.6 before the push rules: not prepared, then still-encrypted, then
/// decryption failure. (The remaining drops, own / not a message / redacted / not joined, depend on
/// the event and are the driver's.)
pub fn gate(everprepared: bool, still_encrypted: bool, decryption_failed: bool) -> Gate {
    if !everprepared {
        Gate::NotPrepared
    } else if still_encrypted {
        Gate::Park
    } else if decryption_failed {
        Gate::Failed
    } else {
        Gate::Go
    }
}

/// The ids of ciphertext events waiting for their key (store.ts:856): a plain set with a hard cap
/// and no eviction, so a flood of undecryptable events can never push a real one out, and such an
/// event is simply never parked (and so never notifies).
#[derive(Debug, Default)]
pub struct ParkedSet {
    ids: HashSet<String>,
}

/// store.ts:856.
pub const PARK_CAP: usize = 500;

impl ParkedSet {
    /// Parks `id`; false when the set is full and the id was not taken.
    pub fn park(&mut self, id: &str) -> bool {
        if self.ids.contains(id) {
            return true;
        }
        if self.ids.len() >= PARK_CAP {
            return false;
        }
        self.ids.insert(id.to_owned());
        true
    }

    /// Removes and reports whether `id` was parked.
    pub fn take(&mut self, id: &str) -> bool {
        self.ids.remove(id)
    }

    /// Number parked.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether nothing is parked.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Forget everything (stop / sign-out).
    pub fn clear(&mut self) {
        self.ids.clear();
    }
}

/// The scaffold's face of the pipeline: a [`Notifier`] with its own 1.2 s window on a monotonic
/// clock. `on_event` is the live-message entry; the title and body leave through [`poll`](Self::poll).
#[derive(Default)]
pub struct NotificationPipeline {
    notifier: Notifier,
    prefs: Prefs,
    attention: Attention,
    deadline: Option<Instant>,
}

impl NotificationPipeline {
    /// A pipeline with the default preferences (on, no text).
    pub fn new() -> NotificationPipeline {
        NotificationPipeline::default()
    }

    /// The preferences (MATRIX-93), read at flush time for `show_body`.
    pub fn set_prefs(&mut self, prefs: Prefs) {
        self.prefs = prefs;
    }

    /// What the reader is looking at.
    pub fn set_attention(&mut self, attention: Attention) {
        self.attention = attention;
    }

    /// A live message from someone else, after the push rules said notify.
    pub fn on_event(&mut self, c: &Candidate, now: Instant) {
        self.notifier.consider(c, self.prefs, &self.attention);
        if self.notifier.wants_timer() && self.deadline.is_none() {
            self.deadline = Some(now + COALESCE);
        }
    }

    /// An invitation received after the first complete sync (MATRIX-92). Immediate.
    pub fn on_invite(&mut self, c: &InviteCandidate) -> Option<Outgoing> {
        self.notifier.invite(c, self.prefs, &self.attention)
    }

    /// When [`poll`](Self::poll) next has something.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// The notifications due at `now`.
    pub fn poll(&mut self, now: Instant) -> Vec<Outgoing> {
        match self.deadline {
            Some(d) if now >= d => {
                self.deadline = None;
                self.notifier.flush(self.prefs)
            }
            _ => Vec::new(),
        }
    }

    /// Drop what was gathered (sign-out, disconnect).
    pub fn reset(&mut self) {
        self.deadline = None;
        self.notifier.reset();
    }
}
