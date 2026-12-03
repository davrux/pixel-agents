//! Shared test scaffolding: rows (the egui harness of the native crate is not ported).

#![allow(dead_code)]

use pa_matrix::model::{EventVm, RowKind, SendState};

/// 2026-11-30 12:00:00 UTC.
pub const NOW: i64 = 1_796_040_000_000;

/// A confirmed text row.
pub fn text_row(n: usize, sender: &str, ts: i64, body: &str) -> EventVm {
    EventVm {
        event_id: Some(format!("$e{n}")),
        txn_id: None,
        sender: sender.into(),
        sender_name: sender.trim_start_matches('@').split(':').next().unwrap_or("").into(),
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
