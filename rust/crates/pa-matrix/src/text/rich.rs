//! Styled text runs: what the HTML sanitiser and the row builder produce, and what a host's text
//! renderer draws (bevy_egui `LayoutJob`, Bevy `TextSpan`s). Copied from the data half of
//! `native/crates/pa-text/src/layout.rs`; its parley layout is the host's business now.

/// Span styling.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpanStyle {
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Monospace code.
    pub code: bool,
    /// Strikethrough.
    pub strike: bool,
    /// Colour override RGBA.
    pub color: Option<[u8; 4]>,
    /// Link target.
    pub link: Option<String>,
    /// Mention target (user id).
    pub mention: Option<String>,
}

/// A run of text with one style.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    /// Text.
    pub text: String,
    /// Style.
    pub style: SpanStyle,
}

/// A paragraph of rich text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichText {
    /// Spans in logical order.
    pub spans: Vec<Span>,
}

impl RichText {
    /// One plain span.
    pub fn plain(s: impl Into<String>) -> Self {
        RichText {
            spans: vec![Span {
                text: s.into(),
                style: SpanStyle::default(),
            }],
        }
    }
    /// The logical text.
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
    /// Appends a span.
    pub fn push(&mut self, text: impl Into<String>, style: SpanStyle) -> &mut Self {
        self.spans.push(Span {
            text: text.into(),
            style,
        });
        self
    }
}
