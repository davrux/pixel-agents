//! The media overview (MATRIX-85): every picture and file in the loaded room window and the loaded
//! thread windows, deduplicated, newest first.

use std::collections::HashSet;

use pa_matrix_model::attach::{FileContent, ImageContent, is_playable_video, media_key_of};
use pa_matrix_model::vm::{EventVm, RowKind};
use pa_matrix_timeline::fmt::{LocalClock, fmt_relative};

/// One tile or file row.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaKind {
    /// A picture.
    Picture(Box<ImageContent>),
    /// A file or video.
    File(Box<FileContent>),
}

/// An entry of the overview.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaItem {
    /// The event.
    pub event_id: String,
    /// The download key (`media_key_of`).
    pub key: String,
    /// Timestamp.
    pub ts: u64,
    /// Sender's display name.
    pub sender: String,
    /// What it is.
    pub kind: MediaKind,
}

impl MediaItem {
    /// The file name.
    pub fn name(&self) -> &str {
        match &self.kind {
            MediaKind::Picture(p) => &p.body,
            MediaKind::File(f) => &f.body,
        }
    }

    /// `<name> · <sender> · <relative time>`.
    pub fn tooltip(&self, now_ms: i64, clock: &dyn LocalClock) -> String {
        format!(
            "{} \u{b7} {} \u{b7} {}",
            self.name(),
            self.sender,
            fmt_relative(i64::try_from(self.ts).unwrap_or(0), now_ms, clock)
        )
    }

    /// A failed tile's tooltip.
    pub fn failed_tooltip(&self) -> String {
        format!("{} \u{2014} couldn't load (click to retry)", self.name())
    }

    /// `Open <name>` for a tile, `Save <name>` / `Play <name>` for a file.
    pub fn accessible_name(&self) -> String {
        match &self.kind {
            MediaKind::Picture(p) => format!("Open {}", p.body),
            MediaKind::File(f) => {
                if is_playable_video(f) {
                    format!("Play {}", f.body)
                } else {
                    format!("Save {}", f.body)
                }
            }
        }
    }
}

fn collect(rows: &[EventVm], seen: &mut HashSet<String>, out: &mut Vec<MediaItem>) {
    for r in rows {
        if r.redacted {
            continue;
        }
        let RowKind::Message { image, file, .. } = &r.kind else {
            continue;
        };
        let Some(id) = r.event_id.clone() else {
            continue;
        };
        let kind = match (image, file) {
            (Some(i), _) => MediaKind::Picture(i.clone()),
            (None, Some(f)) => MediaKind::File(f.clone()),
            _ => continue,
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let key = match &kind {
            MediaKind::Picture(p) => media_key_of(p.url.as_deref(), p.file.as_ref()),
            MediaKind::File(f) => media_key_of(f.url.as_deref(), f.file.as_ref()),
        };
        out.push(MediaItem {
            event_id: id,
            key,
            ts: r.ts,
            sender: if r.sender_name.is_empty() {
                r.sender.clone()
            } else {
                r.sender_name.clone()
            },
            kind,
        });
    }
}

/// The overview of the main window and of every loaded thread window, newest first.
pub fn overview<'a>(
    main: &[EventVm],
    threads: impl IntoIterator<Item = &'a [EventVm]>,
) -> (Vec<MediaItem>, Vec<MediaItem>) {
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    collect(main, &mut seen, &mut all);
    for t in threads {
        collect(t, &mut seen, &mut all);
    }
    all.sort_by_key(|i| std::cmp::Reverse(i.ts));
    let (pictures, files) = all
        .into_iter()
        .partition(|i| matches!(i.kind, MediaKind::Picture(_)));
    (pictures, files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_matrix_model::vm::SendState;
    use serde_json::json;

    fn ev(id: &str, ts: u64, content: serde_json::Value) -> EventVm {
        let image = pa_matrix_model::attach::image_content_of(&content).map(Box::new);
        let file = pa_matrix_model::attach::file_content_of(&content).map(Box::new);
        EventVm {
            event_id: Some(id.into()),
            txn_id: None,
            sender: "@a:x".into(),
            sender_name: "Ann".into(),
            ts,
            echo: SendState::Sent,
            redacted: false,
            edited: false,
            in_thread: false,
            kind: RowKind::Message {
                msgtype: content["msgtype"].as_str().unwrap_or("m.text").into(),
                body: content["body"].as_str().unwrap_or("").into(),
                formatted: None,
                content,
                image,
                file,
            },
            reactions: vec![],
            reply: None,
            thread: None,
            can_edit: false,
            can_redact: false,
        }
    }

    fn pic(name: &str) -> serde_json::Value {
        json!({"msgtype":"m.image","body":name,"url":format!("mxc://x/{name}"),"info":{"mimetype":"image/png","w":4,"h":4}})
    }
    fn file(name: &str) -> serde_json::Value {
        json!({"msgtype":"m.file","body":name,"url":format!("mxc://x/{name}"),"info":{"mimetype":"application/pdf","size":10}})
    }

    #[test]
    fn matrix_85_overview_dedupes_and_sorts_newest_first() {
        let main = vec![
            ev("$1", 100, pic("a.png")),
            ev("$2", 300, file("b.pdf")),
            ev("$3", 200, pic("c.png")),
        ];
        let thread = vec![ev("$3", 200, pic("c.png")), ev("$4", 400, pic("d.png"))];
        let (pics, files) = overview(&main, [thread.as_slice()]);
        let names: Vec<&str> = pics.iter().map(MediaItem::name).collect();
        assert_eq!(names, ["d.png", "c.png", "a.png"]);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].accessible_name(), "Save b.pdf");
        assert_eq!(pics[0].accessible_name(), "Open d.png");
    }

    #[test]
    fn matrix_85_tooltips() {
        let main = vec![ev("$1", 1_000, pic("a.png"))];
        let (pics, _) = overview(&main, std::iter::empty());
        let clock = pa_matrix_timeline::fmt::FixedOffset(0);
        assert_eq!(
            pics[0].tooltip(1_000 + 5 * 60_000, &clock),
            "a.png \u{b7} Ann \u{b7} 5m"
        );
        assert_eq!(
            pics[0].failed_tooltip(),
            "a.png \u{2014} couldn't load (click to retry)"
        );
    }

    #[test]
    fn matrix_85_redacted_and_text_rows_are_skipped() {
        let mut r = ev("$1", 1, pic("a.png"));
        r.redacted = true;
        let t = ev("$2", 2, json!({"msgtype":"m.text","body":"hi"}));
        let (p, f) = overview(&[r, t], std::iter::empty());
        assert!(p.is_empty() && f.is_empty());
    }
}
