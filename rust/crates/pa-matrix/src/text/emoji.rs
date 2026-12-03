//! The emoji picker's data and search (emojiPicker.ts, emojiData.ts; MATRIX-67): 422 curated
//! entries in nine categories, a `Recent` row, and the rules for what a query shows. The popover
//! itself was `pa-matrix-timeline`'s picker (not ported; the host draws it); everything here is
//! pure and pinned by `tests/fixtures/text/emoji.json`.
//!
//! Ported from `native/crates/pa-matrix-timeline/src/emoji.rs`.

use crate::text::emoji_data::CATEGORIES;
pub use crate::text::emoji_data::Category;
use crate::text::js::{len16, trim};

/// Columns of the grid (arrow keys move by a visual row).
pub const COLS: usize = 8;
/// Recents kept.
pub const RECENT_MAX: usize = 16;
/// Longest search text.
pub const SEARCH_MAX: usize = 64;

/// The nine categories, in order.
pub fn categories() -> &'static [Category] {
    CATEGORIES
}

/// Does this query look like a pasted emoji rather than an unfinished search word? Anything short
/// with no ASCII letters or digits qualifies.
pub fn looks_like_emoji(q: &str) -> bool {
    !q.is_empty() && q.chars().count() <= 8 && !q.chars().any(|c| c.is_ascii_alphanumeric())
}

/// One section of the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// Heading (`Recent`, a category, or `Results`).
    pub label: String,
    /// `(emoji, keywords)`; keywords are empty for a recent.
    pub entries: Vec<(String, String)>,
}

/// What the picker shows for a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// Sections of cells.
    Sections(Vec<Section>),
    /// No hit: the one line shown instead.
    Nothing(String),
}

impl Body {
    /// All cells in render order (the keyboard walk).
    pub fn cells(&self) -> Vec<&(String, String)> {
        match self {
            Body::Sections(s) => s.iter().flat_map(|s| s.entries.iter()).collect(),
            Body::Nothing(_) => Vec::new(),
        }
    }
}

/// `renderList`: with an empty query the `Recent` section (if any) and the nine categories; with a
/// query one `Results` section in category order. The keyword test uses the lower-cased trimmed
/// query, the emoji test the trimmed but not lower-cased one.
pub fn body(query: &str, recents: &[String]) -> Body {
    let trimmed = trim(query);
    let q = trimmed.to_lowercase();
    if q.is_empty() {
        let mut sections: Vec<Section> = Vec::new();
        if !recents.is_empty() {
            sections.push(Section {
                label: "Recent".into(),
                entries: recents.iter().map(|e| (e.clone(), String::new())).collect(),
            });
        }
        for c in CATEGORIES {
            sections.push(Section {
                label: c.label.into(),
                entries: c
                    .entries
                    .iter()
                    .map(|(e, k)| ((*e).to_owned(), (*k).to_owned()))
                    .collect(),
            });
        }
        return Body::Sections(sections);
    }
    let hits: Vec<(String, String)> = CATEGORIES
        .iter()
        .flat_map(|c| c.entries.iter())
        .filter(|(e, k)| k.contains(&q) || *e == trimmed)
        .map(|(e, k)| ((*e).to_owned(), (*k).to_owned()))
        .collect();
    if !hits.is_empty() {
        return Body::Sections(vec![Section {
            label: "Results".into(),
            entries: hits,
        }]);
    }
    Body::Nothing(if looks_like_emoji(trimmed) {
        format!("Press Enter to use \u{201c}{trimmed}\u{201d}")
    } else {
        "No matches \u{2014} paste any emoji instead".to_owned()
    })
}

/// What Enter does in the search field: the first hit (only with a query), else the pasted emoji
/// when the text looks like one, else nothing.
pub fn enter_pick(query: &str, recents: &[String]) -> Option<String> {
    let b = body(query, recents);
    if let Some(first) = b.cells().first() {
        // Without a query there is no "first" that means anything.
        return (!trim(query).is_empty()).then(|| first.0.clone());
    }
    let raw = trim(query);
    looks_like_emoji(raw).then(|| raw.to_owned())
}

/// The shared "Recent" list: most recent first, deduped, capped; kept by the host (a settings row).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recents(pub Vec<String>);

impl Recents {
    /// Reads the stored JSON array: non-strings and entries over 16 UTF-16 units are dropped, at
    /// most 16 are kept; anything that is not an array is empty.
    pub fn from_json(raw: &str) -> Recents {
        let Ok(serde_json::Value::Array(a)) = serde_json::from_str::<serde_json::Value>(raw) else {
            return Recents::default();
        };
        Recents(
            a.into_iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .filter(|e| !e.is_empty() && len16(e) <= 16)
                .take(RECENT_MAX)
                .collect(),
        )
    }

    /// The JSON array to store.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.0).unwrap_or_else(|_| "[]".into())
    }

    /// Saves a pick to the front (deduped, capped) before the pick is acted on.
    pub fn push(&mut self, emoji: &str) {
        self.0.retain(|e| e != emoji);
        self.0.insert(0, emoji.to_owned());
        self.0.truncate(RECENT_MAX);
    }
}

/// The arrow-key walk of the grid. `at` is the focused cell; the result is the next focus, or
/// `None` for "back to the search field" (above the first row).
pub fn walk(at: usize, len: usize, key: Walk) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let next = match key {
        Walk::Right => at as isize + 1,
        Walk::Left => at as isize - 1,
        Walk::Down => (at + COLS).min(len - 1) as isize,
        Walk::Up => at as isize - COLS as isize,
    };
    if next < 0 {
        None
    } else {
        Some((next as usize).min(len - 1))
    }
}

/// A grid arrow key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Walk {
    /// →.
    Right,
    /// ←.
    Left,
    /// ↓.
    Down,
    /// ↑.
    Up,
}
