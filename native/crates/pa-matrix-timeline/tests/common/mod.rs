//! Shared test scaffolding: rows, a context, a harness that draws a timeline.

#![allow(dead_code)]

use std::collections::HashMap;

use pa_matrix_model::{EventVm, RowKind, SendState};
use pa_matrix_timeline::fmt::FixedOffset;
use pa_matrix_timeline::{Intent, NoMedia, Reader, TimelineCtx, TimelineState, TimelineView};

/// 2026-11-30 12:00:00 UTC.
pub const NOW: i64 = 1_796_040_000_000;

/// A confirmed text row.
pub fn text_row(n: usize, sender: &str, ts: i64, body: &str) -> EventVm {
    EventVm {
        event_id: Some(format!("$e{n}")),
        txn_id: None,
        sender: sender.into(),
        sender_name: sender
            .trim_start_matches('@')
            .split(':')
            .next()
            .unwrap_or("")
            .into(),
        ts: ts as u64,
        echo: SendState::Sent,
        redacted: false,
        edited: false,
        in_thread: false,
        kind: RowKind::Message {
            msgtype: "m.text".into(),
            body: body.into(),
            formatted: None,
            image: None,
            file: None,
            content: serde_json::json!({"msgtype": "m.text", "body": body}),
        },
        reactions: vec![],
        reply: None,
        thread: None,
        can_edit: false,
        can_redact: false,
    }
}

/// `n` rows numbered `from..from+n`, one per minute, alternating senders every row so each gets a
/// header (a tall, realistic list).
pub fn rows(from: usize, n: usize) -> Vec<EventVm> {
    (from..from + n)
        .map(|i| {
            text_row(
                i,
                if i % 2 == 0 { "@a:x.org" } else { "@b:x.org" },
                NOW - 3_000_000 + (i as i64) * 60_000,
                &format!("message number {i}"),
            )
        })
        .collect()
}

/// What a harness frame needs.
pub struct App {
    pub state: TimelineState,
    pub receipts: HashMap<String, Vec<Reader>>,
    pub loading: bool,
    pub at_start: bool,
    pub error: String,
    pub in_thread: bool,
    pub out: Vec<Intent>,
    pub typing: Option<String>,
    pub now: i64,
    /// Height taken away from the view (a composer that grew).
    pub reserve: f32,
}

impl App {
    pub fn new(rows: Vec<EventVm>) -> App {
        let mut state = TimelineState::new();
        state.set_rows(rows);
        App {
            state,
            receipts: HashMap::new(),
            loading: false,
            at_start: false,
            error: String::new(),
            in_thread: false,
            out: Vec::new(),
            typing: None,
            now: NOW,
            reserve: 0.0,
        }
    }

    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let clock = FixedOffset(0);
        let host = NoMedia;
        let ctx = TimelineCtx {
            own_user: "@me:x.org",
            in_thread: self.in_thread,
            now_ms: self.now,
            clock: &clock,
            loading: self.loading,
            at_start: self.at_start,
            error: &self.error,
            warning: None,
            receipts: &self.receipts,
            typing: self.typing.as_deref(),
            composer_usable: true,
            window_visible: true,
            host: &host,
        };
        let h = ui.available_height() - self.reserve;
        let o = ui
            .scope(|ui| {
                ui.set_max_height(h);
                TimelineView::show(ui, &mut self.state, &ctx)
            })
            .inner;
        self.out.extend(o);
    }
}
