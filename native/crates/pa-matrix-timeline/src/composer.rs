//! The composer (MatrixUI.ts:1716-1868,2172-2272, MATRIX-56/58/59/100/70): an auto-growing text
//! box (1-5 rows), Enter sends, Shift+Enter breaks the line, Escape cancels a reply or edit and
//! then blurs; drafts per room or thread; the reply/edit context bar and its stash; markdown and
//! mentions on send; the mention list and the emoji picker; attachment intake.
//!
//! The state machine ([`Composer`]'s methods) is separate from the drawing ([`Composer::show`]),
//! and both are tested. One deliberate departure, DEV-TL-03: the Enter-to-send path checks IME
//! composition (the TypeScript sends the uncommitted text on platforms where the key that commits
//! a composition arrives as Enter).

use std::collections::HashMap;

use egui::{
    Align2, Area, Context, Event, Frame, Id, ImeEvent, Key, Margin, Modifiers, Order, Rect,
    ScrollArea, Stroke, Ui, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{ERROR_TEXT, UserTextOpts, house_label, user_text_ext};
use pa_text::RichText;

use crate::attach::{self, AttachPrompt, PickedFile};
use crate::emoji::Recents;
use crate::intent::Intent;
use crate::js::trim;
use crate::markdown;
use crate::mentions::{self, Candidate, Mention};
use crate::picker::{EmojiPicker, PickerEvent};
use crate::texts;
use crate::ui_util::avatar;

/// `typing: true` is refreshed at most this often, ms.
pub const TYPING_REFRESH_MS: i64 = 6_000;
/// The textarea grows to this many rows.
pub const MAX_ROWS: usize = 5;

/// Takes a key press that has NO modifiers (egui's `consume_key` also matches the key with an extra
/// Shift or Alt, and Shift+Enter must stay a line break).
fn take_plain_key(ctx: &Context, key: Key) -> bool {
    ctx.input_mut(|i| {
        let mut found = false;
        i.events.retain(|e| match e {
            Event::Key {
                key: k,
                pressed: true,
                modifiers,
                ..
            } if *k == key
                && !modifiers.shift
                && !modifiers.alt
                && !modifiers.ctrl
                && !modifiers.command =>
            {
                found = true;
                false
            }
            _ => true,
        });
        found
    })
}

/// The message a reply points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyTarget {
    /// Its event id.
    pub event_id: String,
    /// Its sender's name.
    pub name: String,
    /// Its displayed (fallback-stripped) body.
    pub body: String,
}

#[derive(Debug, Clone)]
struct EditState {
    event_id: String,
    /// The draft that was being written when the edit began; put back on save and on cancel.
    stash: String,
}

/// The open mention list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionList {
    /// The candidates, best first.
    pub items: Vec<Candidate>,
    /// The highlighted one.
    pub active: usize,
    /// `char` index of the `@` being completed.
    pub start: usize,
}

/// The composer.
pub struct Composer {
    /// What the box shows.
    pub draft: String,
    reply: Option<ReplyTarget>,
    edit: Option<EditState>,
    drafts: HashMap<String, String>,
    key: String,
    members: Vec<Candidate>,
    recent_senders: Vec<String>,
    mention: Option<MentionList>,
    caret: usize,
    selection: Option<(usize, usize)>,
    typing_standing: bool,
    last_typing_ms: Option<i64>,
    status: Option<(String, bool)>,
    uploading: bool,
    pending: HashMap<u64, PickedFile>,
    next_id: u64,
    emoji: EmojiPicker,
    /// The recent emoji (shared across rooms); the host persists [`Recents::to_json`].
    pub recents: Recents,
    ime_composing: bool,
    /// Crypto is not `unavailable`: the composer is usable (MATRIX-56).
    pub usable: bool,
    focus_next: bool,
    had_focus: bool,
    /// The egui id of the message box, once it has been drawn.
    text_id: Option<egui::Id>,
    set_caret: Option<usize>,
    /// The room's name and whether it is encrypted, for the attachment dialog.
    pub room: (String, bool),
}

impl Default for Composer {
    fn default() -> Self {
        Composer::new()
    }
}

impl Composer {
    /// An empty composer.
    pub fn new() -> Composer {
        Composer {
            draft: String::new(),
            reply: None,
            edit: None,
            drafts: HashMap::new(),
            key: String::new(),
            members: Vec::new(),
            recent_senders: Vec::new(),
            mention: None,
            caret: 0,
            selection: None,
            typing_standing: false,
            last_typing_ms: None,
            status: None,
            uploading: false,
            pending: HashMap::new(),
            next_id: 1,
            emoji: EmojiPicker::default(),
            recents: Recents::default(),
            ime_composing: false,
            usable: true,
            focus_next: false,
            had_focus: false,
            text_id: None,
            set_caret: None,
            room: (String::new(), false),
        }
    }

    // ---- context: drafts, reply, edit ----------------------------------------------------

    /// A room or thread is opened here: the current draft is saved under the old key and the new
    /// key's draft restored (a reply or edit in progress is dropped, an edit's stash goes back).
    pub fn open(&mut self, key: impl Into<String>) {
        if let Some(e) = self.edit.take() {
            self.draft = e.stash;
        }
        self.reply = None;
        self.save_draft();
        self.key = key.into();
        self.draft = self.drafts.get(&self.key).cloned().unwrap_or_default();
        self.mention = None;
        self.status = None;
        self.caret = self.draft.chars().count();
        self.set_caret = Some(self.caret);
        self.emoji.close();
    }

    fn save_draft(&mut self) {
        // While editing the draft is the edit text, which never reaches storage.
        if self.edit.is_some() {
            return;
        }
        if self.draft.is_empty() {
            self.drafts.remove(&self.key);
        } else {
            self.drafts.insert(self.key.clone(), self.draft.clone());
        }
    }

    /// The saved draft of a key (tests, and the host's unsent-draft indicators).
    pub fn saved_draft(&self, key: &str) -> Option<&str> {
        self.drafts.get(key).map(String::as_str)
    }

    /// `↩ Replying to`: cancels an edit first.
    pub fn start_reply(&mut self, target: ReplyTarget) {
        if self.edit.is_some() {
            self.cancel_edit();
        }
        self.reply = Some(target);
        self.focus_next = true;
    }

    /// `✎ Edit`: the box takes the current body (caret at the end); the current draft is stashed
    /// (an existing stash is kept); a reply is dropped.
    pub fn start_edit(&mut self, event_id: &str, body: &str) {
        self.reply = None;
        match &mut self.edit {
            Some(e) => e.event_id = event_id.to_owned(),
            None => {
                self.edit = Some(EditState {
                    event_id: event_id.to_owned(),
                    stash: self.draft.clone(),
                });
            }
        }
        self.draft = body.to_owned();
        self.caret = self.draft.chars().count();
        self.set_caret = Some(self.caret);
        self.mention = None;
        self.focus_next = true;
    }

    fn cancel_edit(&mut self) {
        if let Some(e) = self.edit.take() {
            self.draft = e.stash;
            self.save_draft();
            self.caret = self.draft.chars().count();
            self.set_caret = Some(self.caret);
        }
    }

    /// `✕` / Escape: cancels the reply or edit. `true` when there was one.
    pub fn cancel_context(&mut self) -> bool {
        let had = self.reply.is_some() || self.edit.is_some();
        self.reply = None;
        self.cancel_edit();
        had
    }

    /// A message was deleted: a reply or edit pointing at it is cancelled (MATRIX-64).
    pub fn message_deleted(&mut self, event_id: &str) {
        if self.reply.as_ref().is_some_and(|r| r.event_id == event_id) {
            self.reply = None;
        }
        if self.edit.as_ref().is_some_and(|e| e.event_id == event_id) {
            self.cancel_edit();
        }
    }

    /// The reply in progress.
    pub fn reply_target(&self) -> Option<&ReplyTarget> {
        self.reply.as_ref()
    }

    /// The event being edited.
    pub fn editing(&self) -> Option<&str> {
        self.edit.as_ref().map(|e| e.event_id.as_str())
    }

    /// Escape: cancel the reply/edit if there is one, otherwise the box should blur.
    /// Returns `true` when it blurs.
    pub fn escape(&mut self) -> bool {
        !self.cancel_context()
    }

    // ---- members, mentions -------------------------------------------------------------

    /// The joined members (self excluded) and the recent senders (newest first) mentions work from.
    pub fn set_members(&mut self, members: Vec<Candidate>, recent_senders: Vec<String>) {
        self.members = members;
        self.recent_senders = recent_senders;
    }

    /// The open mention list.
    pub fn mention_list(&self) -> Option<&MentionList> {
        self.mention.as_ref()
    }

    /// Re-asks which list to show for the caret (`refreshMentions`): a list refresh keeps the
    /// highlighted entry by user id.
    pub fn refresh_mentions(&mut self) {
        if !self.usable || self.selection.is_some() {
            self.mention = None;
            return;
        }
        let Some(q) = mentions::query_at(&self.draft, self.caret) else {
            self.mention = None;
            return;
        };
        let items: Vec<Candidate> =
            mentions::suggestions(&self.members, &q.query, &self.recent_senders)
                .into_iter()
                .cloned()
                .collect();
        if items.is_empty() {
            self.mention = None;
            return;
        }
        let keep = self
            .mention
            .as_ref()
            .and_then(|m| m.items.get(m.active))
            .map(|c| c.user_id.clone());
        let active = keep
            .and_then(|id| items.iter().position(|c| c.user_id == id))
            .unwrap_or(0);
        self.mention = Some(MentionList {
            items,
            active,
            start: q.start,
        });
    }

    /// ↑/↓ move through the list, wrapping.
    pub fn mention_move(&mut self, delta: isize) {
        if let Some(m) = &mut self.mention
            && !m.items.is_empty()
        {
            let n = m.items.len() as isize;
            m.active = ((m.active as isize + delta).rem_euclid(n)) as usize;
        }
    }

    /// Picks the highlighted person; `false` when there was nobody to pick.
    pub fn mention_pick_active(&mut self) -> bool {
        let Some(m) = &self.mention else {
            return false;
        };
        let Some(c) = m.items.get(m.active).cloned() else {
            return false;
        };
        self.pick_mention(&c);
        true
    }

    /// Replaces `@query` with `@<name> `.
    pub fn pick_mention(&mut self, c: &Candidate) {
        let start = self
            .mention
            .as_ref()
            .map(|m| m.start)
            .or_else(|| mentions::query_at(&self.draft, self.caret).map(|q| q.start));
        let Some(start) = start else {
            return;
        };
        let text = mentions::mention_text(c);
        self.replace_chars(start, self.caret.max(start), &text);
        self.mention = None;
        self.save_draft();
    }

    fn char_to_byte(&self, ci: usize) -> usize {
        self.draft
            .char_indices()
            .nth(ci)
            .map_or(self.draft.len(), |(b, _)| b)
    }

    /// Replaces the characters `[from, to)` and puts the caret after the new text.
    fn replace_chars(&mut self, from: usize, to: usize, with: &str) {
        let (a, b) = (self.char_to_byte(from), self.char_to_byte(to));
        self.draft.replace_range(a..b, with);
        self.caret = from + with.chars().count();
        self.selection = None;
        self.set_caret = Some(self.caret);
        self.focus_next = true;
    }

    /// Inserts at the caret, replacing a selection (the emoji picker, the user card's `@ Mention`:
    /// preceded by a space if the text before the caret does not already end in one).
    pub fn insert_at_caret(&mut self, text: &str) {
        let (from, to) = match self.selection {
            Some((a, b)) => (a.min(b), a.max(b)),
            None => (self.caret, self.caret),
        };
        self.replace_chars(from, to, text);
        self.save_draft();
    }

    /// `@ Mention` of the user card: inserts `@<name> ` (or the MXID when the name equals it),
    /// preceded by a space when the text before the caret does not end in whitespace.
    pub fn insert_mention_of(&mut self, user_id: &str, name: &str) {
        let token = if name == user_id || name.is_empty() {
            format!("{user_id} ")
        } else {
            format!("@{name} ")
        };
        let before: Vec<char> = self.draft.chars().take(self.caret).collect();
        let needs_space = before.last().is_some_and(|c| !crate::js::is_space(*c));
        self.insert_at_caret(&if needs_space {
            format!(" {token}")
        } else {
            token
        });
    }

    // ---- sending ---------------------------------------------------------------------------

    /// What a change of the text does to the typing advertisement (MATRIX-54): non-empty
    /// (untrimmed) text advertises, at most once per 6 s; emptied text withdraws.
    pub fn on_input(&mut self, now_ms: i64) -> Vec<Intent> {
        self.save_draft();
        let mut out = Vec::new();
        if !self.draft.is_empty() {
            let due = self
                .last_typing_ms
                .is_none_or(|t| now_ms - t >= TYPING_REFRESH_MS);
            if !self.typing_standing || due {
                self.typing_standing = true;
                self.last_typing_ms = Some(now_ms);
                out.push(Intent::Typing(true));
            }
        } else if self.typing_standing {
            self.typing_standing = false;
            out.push(Intent::Typing(false));
        }
        out
    }

    /// Leaving the room (or sending): withdraw a standing advertisement.
    pub fn leave(&mut self) -> Vec<Intent> {
        if self.typing_standing {
            self.typing_standing = false;
            return vec![Intent::Typing(false)];
        }
        Vec::new()
    }

    /// Enter: sends, or saves the edit. An empty body does nothing (an empty edit says why).
    pub fn submit(&mut self) -> Vec<Intent> {
        let text = trim(&self.draft).to_owned();
        if text.is_empty() {
            return if self.edit.is_some() {
                vec![Intent::Toast(texts::EDIT_EMPTY.to_owned())]
            } else {
                Vec::new()
            };
        }
        let found: Vec<Mention> = mentions::find_mentions(&text, &self.members);
        let formatted = markdown::to_html(&text, &found);
        let mut ids: Vec<String> = Vec::new();
        for m in &found {
            if !ids.contains(&m.user_id) {
                ids.push(m.user_id.clone());
            }
        }
        let mut out = self.leave();
        if let Some(e) = self.edit.take() {
            // The box goes back to the stashed draft BEFORE the edit is sent: a failed edit loses
            // the edited text and only shows the toast.
            self.draft = e.stash;
            self.save_draft();
            self.caret = self.draft.chars().count();
            self.set_caret = Some(self.caret);
            self.mention = None;
            out.push(Intent::Edit {
                id: e.event_id,
                body: text,
                formatted,
                mentions: ids,
            });
        } else {
            let reply = self.reply.take();
            self.draft.clear();
            self.drafts.remove(&self.key);
            self.caret = 0;
            self.set_caret = Some(0);
            self.mention = None;
            out.push(match reply {
                Some(r) => Intent::Reply {
                    to: r.event_id,
                    body: text,
                    formatted,
                    mentions: ids,
                },
                None => Intent::Send {
                    body: text,
                    formatted,
                    mentions: ids,
                },
            });
        }
        out
    }

    // ---- attachments -------------------------------------------------------------------------

    /// The status line under the composer, and whether it is an error.
    pub fn status(&self) -> Option<(&str, bool)> {
        self.status.as_ref().map(|(s, e)| (s.as_str(), *e))
    }

    /// The message box has the keyboard focus right now (a paste belongs to it). Asked of egui
    /// and not of what the last draw saw: a box that is no longer drawn has no focus, whatever
    /// it remembered.
    pub fn has_focus(&self, ctx: &egui::Context) -> bool {
        self.text_id
            .is_some_and(|id| ctx.memory(|m| m.has_focus(id)))
    }

    /// An upload is running (`📎` is disabled).
    pub fn is_uploading(&self) -> bool {
        self.uploading
    }

    /// Files were picked, pasted or dropped. Only the first is used. The refusals go to the status
    /// line; otherwise the host is asked to show the dialog.
    pub fn offer_files(&mut self, files: Vec<PickedFile>) -> Vec<Intent> {
        let Some(first) = files.first() else {
            return Vec::new();
        };
        if let Err(why) = attach::intake(first, !self.usable, self.uploading) {
            self.status = Some((why.to_owned(), true));
            return Vec::new();
        }
        let id = self.next_id;
        self.next_id += 1;
        let prompt: AttachPrompt =
            attach::prompt(id, first, &self.room.0, self.room.1, files.len());
        self.pending.insert(id, first.clone());
        vec![Intent::ConfirmAttachment(Box::new(prompt))]
    }

    /// The dialog said Send: the upload starts, to the room or thread that is open now.
    pub fn attachment_confirmed(&mut self, id: u64) -> Vec<Intent> {
        let Some(f) = self.pending.remove(&id) else {
            return Vec::new();
        };
        self.focus_next = true;
        // Re-check: another upload may have started while the dialog was open.
        if self.uploading {
            self.status = Some((texts::STILL_SENDING.to_owned(), true));
            return Vec::new();
        }
        let name = attach::name_of(&f);
        self.uploading = true;
        self.status = Some((attach::starting_line(&name), false));
        vec![Intent::SendAttachment {
            name,
            mimetype: f.mimetype,
            bytes: f.bytes,
        }]
    }

    /// The dialog was cancelled (or closed any other way).
    pub fn attachment_cancelled(&mut self, id: u64) {
        if self.pending.remove(&id).is_some() {
            self.focus_next = true;
        }
    }

    /// Upload progress, `loaded` of `total` bytes (0 when unknown). Painted only while the same
    /// room or thread is open: the host checks.
    pub fn upload_progress(&mut self, name: &str, loaded: u64, total: u64) {
        if self.uploading {
            self.status = Some((attach::progress_line(name, loaded, total), false));
        }
    }

    /// The upload ended: the status hides on success and shows the error otherwise (`err` empty
    /// falls back to `Couldn't send that file.`).
    pub fn upload_finished(&mut self, err: Option<&str>) {
        self.uploading = false;
        self.status = err.map(|e| {
            (
                if e.is_empty() {
                    texts::SEND_FILE_FAILED
                } else {
                    e
                }
                .to_owned(),
                true,
            )
        });
    }

    // ---- drawing -----------------------------------------------------------------------------

    /// Replaces the text (a restored draft, a test): the caret goes to the end.
    pub fn set_draft(&mut self, text: &str) {
        self.draft = text.to_owned();
        self.caret = self.draft.chars().count();
        self.selection = None;
        self.set_caret = Some(self.caret);
        self.save_draft();
    }

    /// Asks for the keyboard focus on the next frame.
    pub fn focus(&mut self) {
        self.focus_next = true;
    }

    fn track_ime(&mut self, ui: &Ui) -> bool {
        let mut saw = false;
        ui.input(|i| {
            for e in &i.events {
                if let Event::Ime(ime) = e {
                    saw = true;
                    self.ime_composing =
                        matches!(ime, ImeEvent::Preedit { text, .. } if !text.is_empty());
                }
            }
        });
        saw
    }

    /// Draws the composer and returns what it asks for. `panel` bounds the popovers.
    pub fn show(&mut self, ui: &mut Ui, now_ms: i64, panel: Rect) -> Vec<Intent> {
        let mut out: Vec<Intent> = Vec::new();
        let ctx = ui.ctx().clone();
        if !self.usable {
            return out;
        }
        let ime_event = self.track_ime(ui);
        // The line of status under the timeline, above the box.
        if let Some((line, error)) = self.status.clone() {
            ui.horizontal(|ui| {
                let mut sink = Vec::new();
                user_text_ext(
                    ui,
                    &RichText::plain(line),
                    &UserTextOpts {
                        size: 16.0,
                        color: if error { ERROR_TEXT } else { MUTED },
                        selectable: false,
                        ..UserTextOpts::default()
                    },
                    &mut sink,
                );
            });
        }
        // The reply/edit bar (`.mx-ctx`): a bevelled box 48 px tall, `padding:0.3rem 0.45rem`, the
        // blue icon, two lines (15.2 px who, 16 px what) and the `✕` button, 0.45 rem apart.
        if self.reply.is_some() || self.edit.is_some() {
            let (icon, who, what) = match &self.reply {
                Some(r) => (
                    "\u{21a9}",
                    format!("Replying to {}", r.name),
                    r.body.split_whitespace().collect::<Vec<_>>().join(" "),
                ),
                None => (
                    "\u{270e}",
                    texts::EDITING_TITLE
                        .trim_start_matches('\u{270e}')
                        .trim_start()
                        .to_owned(),
                    texts::EDITING_HINT.to_owned(),
                ),
            };
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 48.0), egui::Sense::hover());
            pa_kit::bevel(ui.painter(), rect, 0.45 * REM, INSET);
            let x0 = rect.left() + BORDER_WIDTH + 9.0;
            let top = rect.top() + BORDER_WIDTH + 6.0;
            let iw = crate::paint::text_w(ui, icon, 20.0, false);
            crate::paint::text_nolabel(ui, egui::Pos2::new(x0, top + 6.0), icon, 20.0, LINK);
            let btn = Rect::from_min_size(
                egui::Pos2::new(rect.right() - BORDER_WIDTH - 9.0 - 36.3, top),
                vec2(36.3, 32.0),
            );
            let mx = x0 + iw.max(12.5) + 9.0;
            let w = (btn.left() - 9.0 - mx).max(8.0);
            crate::paint::line(ui, egui::Pos2::new(mx, top), &who, 15.2, MUTED, false, w);
            crate::paint::line(
                ui,
                egui::Pos2::new(mx, top + 16.0),
                &what,
                16.0,
                DIM,
                false,
                w,
            );
            let resp = ui.interact(
                btn,
                ui.scope_id().with("mx-ctx-cancel"),
                egui::Sense::click(),
            );
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Cancel"));
            pa_kit::bevel(
                ui.painter(),
                btn,
                0.35 * REM,
                if resp.hovered() {
                    pa_kit::HOVER_FILL
                } else {
                    INSET
                },
            );
            let c = btn.center() + vec2(0.0, 0.5);
            let k = Stroke::new(1.8, TEXT);
            ui.painter()
                .line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], k);
            ui.painter()
                .line_segment([c + vec2(-4.5, 4.5), c + vec2(4.5, -4.5)], k);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.on_hover_text("Cancel").clicked() {
                self.cancel_context();
                self.focus_next = true;
            }
        }

        let id = ui.scope_id().with("mx-composer-text");
        self.text_id = Some(id);
        // egui drops the focus of a widget on Escape before this frame's code runs, so the focus of
        // the previous frame is what says the key was meant for the box.
        // While `Send this picture?` is open the keyboard belongs to the dialog: the box gives
        // its focus up (the dialog's Send button takes it) and owns no key, so the Enter that
        // answers the dialog cannot also send what is typed here. It gets the focus back when the
        // dialog is answered.
        let dialog_open = !self.pending.is_empty();
        if dialog_open {
            ctx.memory_mut(|m| m.surrender_focus(id));
            self.had_focus = false;
        }
        let focused_before =
            !dialog_open && (self.had_focus || ctx.memory(|m| m.has_focus(id)));
        let mut send_now = false;
        let mut escape_blur = false;
        // `.mx-composer`: the box grows to `lines + 1` rows (the original's `autoGrow` reads a
        // `scrollHeight` that includes the padding), at most five, 28.5 px each; the three buttons
        // (53.2 x 40, 0.3 rem apart) stack beside it, and both sit on the bottom edge.
        let rows = (self.draft.split('\n').count() + 1).clamp(2, 5);
        let box_h = 2.0 * (BORDER_WIDTH + 8.0) + 28.5 * rows as f32;
        let btn_w = 53.2;
        let col_h: f32 = 3.0 * 40.0 + 2.0 * 6.0;
        let avail = ui.available_rect_before_wrap();
        let strip = Rect::from_min_size(avail.min, vec2(avail.width(), col_h.max(box_h)));
        ui.allocate_rect(strip, egui::Sense::hover());
        let gap = ui.spacing().item_spacing.x;
        let box_rect = Rect::from_min_max(
            egui::Pos2::new(strip.left(), strip.bottom() - box_h),
            egui::Pos2::new(strip.right() - btn_w - gap, strip.bottom()),
        );
        let (resp, changed) = ui
            .scope_builder(egui::UiBuilder::new().max_rect(box_rect), |ui| {
                pa_kit::input_box(ui.painter(), box_rect, ctx.memory(|m| m.has_focus(id)));
                let inner = box_rect.shrink2(vec2(BORDER_WIDTH + 11.0, BORDER_WIDTH + 8.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                    // Keys an open mention list or the box itself owns, taken before the TextEdit
                    // sees them.
                    if focused_before {
                        if self.mention.is_some() && !self.ime_composing && !ime_event {
                            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                                self.mention_move(1);
                            } else if ctx
                                .input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp))
                            {
                                self.mention_move(-1);
                            } else if take_plain_key(&ctx, Key::Enter)
                                || take_plain_key(&ctx, Key::Tab)
                            {
                                self.mention_pick_active();
                            } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
                            {
                                self.mention = None;
                            }
                        }
                        if take_plain_key(&ctx, Key::Enter) {
                            // Never send the uncommitted text of an IME composition (DEV-TL-03).
                            if !self.ime_composing && !ime_event {
                                send_now = true;
                            }
                        }
                        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                            if self.cancel_context() {
                                self.focus_next = true;
                            } else {
                                escape_blur = true;
                            }
                        }
                    }
                    let row_h = 28.0;
                    let before = self.draft.clone();
                    let edit = ScrollArea::vertical()
                        .id_salt(id.with("scroll"))
                        .max_height(row_h * MAX_ROWS as f32)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let te = egui::TextEdit::multiline(&mut self.draft)
                                .id(id)
                                .desired_rows(1)
                                .desired_width(f32::INFINITY)
                                .frame(egui::Frame::NONE)
                                .font(egui::FontId::new(19.0, egui::FontFamily::Proportional))
                                .text_color(TEXT);
                            te.show(ui)
                        });
                    let out = edit.inner;
                    if let Some(range) = out.cursor_range {
                        let (a, b) = (range.primary.index, range.secondary.index);
                        self.caret = a.0;
                        self.selection = (a != b).then_some((a.0.min(b.0), a.0.max(b.0)));
                    }
                    (out.response, self.draft != before)
                })
                .inner
            })
            .inner;
        let text_rect = box_rect;
        let emoji_anchor = Rect::from_min_size(
            egui::Pos2::new(strip.right() - btn_w, strip.bottom() - col_h),
            vec2(btn_w, 40.0),
        );
        {
            ctx.accesskit_node_builder(id, |n| n.set_label("Message"));
            if self.focus_next {
                self.focus_next = false;
                resp.request_focus();
            }
            if let Some(c) = self.set_caret.take() {
                let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(c),
                    )));
                state.store(&ctx, id);
            }
            if changed {
                out.extend(self.on_input(now_ms));
            }
            if changed || resp.clicked() || self.caret_key_released(ui) {
                self.refresh_mentions();
            }
            self.had_focus = resp.has_focus();
            if !resp.has_focus() && !self.mention_hover(&ctx) {
                self.mention = None;
            }
            let bx = strip.right() - btn_w;
            let top = strip.bottom() - col_h;
            let button = |ui: &mut Ui,
                          i: usize,
                          glyph: &str,
                          name: &str,
                          tip: &str,
                          primary: bool,
                          on: bool| {
                let r = Rect::from_min_size(
                    egui::Pos2::new(bx, top + i as f32 * 46.0),
                    vec2(btn_w, 40.0),
                );
                composer_button(ui, r, glyph, name, tip, primary, on)
            };
            let e = button(
                ui,
                0,
                "\u{1f60a}",
                "Insert an emoji",
                "Insert an emoji",
                false,
                self.emoji.is_open(),
            );
            if e.clicked() {
                self.emoji.toggle();
            }
            ui.add_enabled_ui(!self.uploading, |ui| {
                if button(
                    ui,
                    1,
                    "\u{1f4ce}",
                    "Send a file",
                    "Send a file \u{2014} or paste/drop one into the message box",
                    false,
                    false,
                )
                .clicked()
                {
                    out.push(Intent::ChooseFile);
                }
            });
            let (glyph, tip) = if self.edit.is_some() {
                ("\u{2713}", "Save the edit")
            } else {
                ("\u{27a4}", "Send")
            };
            if button(ui, 2, glyph, tip, tip, true, false).clicked() {
                send_now = true;
            }
        }
        if escape_blur {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        if send_now {
            out.extend(self.submit());
            self.focus_next = true;
        }

        // The mention list floats above the box.
        if let Some(list) = self.mention.clone() {
            let mut picked: Option<Candidate> = None;
            Area::new(id.with("mention-list"))
                .order(Order::Foreground)
                .pivot(Align2::LEFT_BOTTOM)
                .fixed_pos(text_rect.left_top() - vec2(0.0, 4.0))
                .show(&ctx, |ui| {
                    Frame::new()
                        .fill(SURFACE)
                        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                        .corner_radius(0.35 * REM)
                        .inner_margin(Margin::same(4))
                        .show(ui, |ui| {
                            ui.set_width((text_rect.width() - 8.0).max(120.0));
                            for (i, c) in list.items.iter().enumerate() {
                                let r = ui.horizontal(|ui| {
                                    ui.set_min_height(30.0);
                                    avatar(ui, 24.0, &c.user_id, &c.name, None);
                                    let mut sink = Vec::new();
                                    user_text_ext(
                                        ui,
                                        &RichText::plain(c.name.clone()),
                                        &UserTextOpts {
                                            size: 17.0,
                                            wrap: false,
                                            selectable: false,
                                            ..UserTextOpts::default()
                                        },
                                        &mut sink,
                                    );
                                    user_text_ext(
                                        ui,
                                        &RichText::plain(c.user_id.clone()),
                                        &UserTextOpts {
                                            size: 14.0,
                                            color: DIM,
                                            wrap: false,
                                            selectable: false,
                                            ..UserTextOpts::default()
                                        },
                                        &mut sink,
                                    );
                                });
                                let rect = r.response.rect.expand2(vec2(2.0, 0.0));
                                let hit = ui.interact(
                                    rect,
                                    id.with(("mention", i)),
                                    egui::Sense::click(),
                                );
                                if i == list.active {
                                    ui.painter().rect_stroke(
                                        rect,
                                        3.0,
                                        Stroke::new(2.0, LINK),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if hit.hovered()
                                    && let Some(m) = &mut self.mention
                                {
                                    m.active = i;
                                }
                                if hit.clicked() || hit.is_pointer_button_down_on() {
                                    picked = Some(c.clone());
                                }
                            }
                        });
                });
            if let Some(c) = picked {
                self.pick_mention(&c);
                out.extend(self.on_input(now_ms));
            }
        }

        // The emoji picker.
        match self.emoji.show(
            &ctx,
            id.with("emoji"),
            emoji_anchor,
            panel,
            &mut self.recents,
        ) {
            PickerEvent::Picked(e) => {
                self.insert_at_caret(&e);
                out.extend(self.on_input(now_ms));
            }
            PickerEvent::Closed | PickerEvent::None => {}
        }
        out
    }

    fn caret_key_released(&self, ui: &Ui) -> bool {
        ui.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    Event::Key {
                        key: Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End,
                        pressed: false,
                        ..
                    }
                )
            })
        })
    }

    fn mention_hover(&self, ctx: &Context) -> bool {
        // A press on a list row lands before the box loses focus: the list closes only once
        // nothing of it is under the pointer.
        self.mention.is_some() && ctx.input(|i| i.pointer.any_down()) && ctx.is_pointer_over_egui()
    }

    /// The id of the text box (tests focus it).
    pub fn text_id(ui_id: Id) -> Id {
        ui_id.with("mx-composer-text")
    }
}

/// One `.pa-b` of the composer's column (17 px glyph, 53.2 x 40): the bevel, the glyph centred.
/// `primary` is the red send button, `on` the pressed look of an open picker. The accessible name
/// is `name`; the tooltip is `tip`.
fn composer_button(
    ui: &mut Ui,
    rect: Rect,
    glyph: &str,
    name: &str,
    tip: &str,
    primary: bool,
    on: bool,
) -> egui::Response {
    let enabled = ui.is_enabled();
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("mx-composer-btn", name)),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    resp.widget_info(|| {
        let mut i = egui::WidgetInfo::labeled(egui::Role::Button, enabled, name);
        i.selected = Some(on);
        i
    });
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let hovered = resp.hovered() && enabled;
    let (fill, top, bottom, text) = if primary || on {
        (
            if hovered {
                pa_kit::PRIMARY_HOVER
            } else {
                PRIMARY
            },
            PRIMARY_TOP,
            PRIMARY_BOTTOM,
            egui::Color32::WHITE,
        )
    } else {
        (
            if hovered { pa_kit::HOVER_FILL } else { INSET },
            BEVEL_TOP,
            BEVEL_BOTTOM,
            TEXT,
        )
    };
    let fade = if enabled { 1.0 } else { 0.5 };
    crate::paint::bevel_box(
        ui.painter(),
        rect,
        0.35 * REM,
        fill.gamma_multiply(fade),
        top.gamma_multiply(fade),
        bottom.gamma_multiply(fade),
    );
    let w = crate::paint::text_w(ui, glyph, 17.0, false);
    crate::paint::text(
        ui,
        egui::Pos2::new(rect.center().x - w / 2.0, rect.center().y - 8.5),
        glyph,
        17.0,
        text.gamma_multiply(fade),
        false,
    );
    resp.on_hover_ui(|ui| {
        house_label(ui, tip, 17.0, TEXT);
    })
}
