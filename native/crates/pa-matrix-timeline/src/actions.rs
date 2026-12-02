//! What a row offers (timeline.ts:233-265, matrix.md §3.9, MATRIX-66): the availability of the
//! message menu's entries, and the menu's fixed texts.

use pa_matrix_model::{EventVm, RowKind, SendState};

/// The quick reactions at the top of the menu.
pub const QUICK_REACTIONS: [&str; 8] = [
    "\u{1f44d}",
    "\u{1f44e}",
    "\u{1f604}",
    "\u{1f389}",
    "\u{1f615}",
    "\u{2764}\u{fe0f}",
    "\u{1f680}",
    "\u{1f440}",
];

/// Which menu entries a row offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MsgActions {
    /// Reactions.
    pub react: bool,
    /// `⧉ Copy text`.
    pub copy: bool,
    /// `⧉ Copy image`.
    pub copy_image: bool,
    /// `↩ Reply`.
    pub reply: bool,
    /// `🧵 Reply in thread`.
    pub thread: bool,
    /// `✎ Edit`.
    pub edit: bool,
    /// `🗑 Delete`.
    pub remove: bool,
    /// Any of them (no entry, no `⋯` button).
    pub any: bool,
}

fn is_attachment_type(t: &str) -> bool {
    matches!(t, "m.image" | "m.file" | "m.audio" | "m.video")
}

/// `messageActionsFor`. `composer_usable` is false when crypto is `unavailable`: the panel then
/// removes reply, thread and edit.
pub fn message_actions_for(ev: &EventVm, composer_usable: bool) -> MsgActions {
    let mut a = message_actions(ev);
    if !composer_usable {
        a.reply = false;
        a.thread = false;
        a.edit = false;
        a.any = a.react || a.copy || a.copy_image || a.remove;
    }
    a
}

/// The availability before the panel's crypto rule.
pub fn message_actions(ev: &EventVm) -> MsgActions {
    let settled = ev.event_id.as_deref().is_some_and(|id| !id.is_empty())
        && ev.echo == SendState::Sent
        && !ev.redacted;
    let (readable, msgtype, body, image) = match &ev.kind {
        RowKind::Message {
            msgtype,
            body,
            image,
            ..
        } => (settled, msgtype.as_str(), body.as_str(), image.is_some()),
        RowKind::Encrypted { .. } => (false, "m.text", "", false),
    };
    let mut a = MsgActions {
        react: settled,
        copy: readable
            && !is_attachment_type(msgtype)
            && !pa_matrix_model::text::js_trim(body).is_empty(),
        copy_image: readable && image,
        reply: readable,
        thread: readable && !ev.in_thread,
        edit: ev.can_edit,
        remove: ev.can_redact,
        any: false,
    };
    a.any = a.react || a.copy || a.copy_image || a.reply || a.thread || a.edit || a.remove;
    a
}
