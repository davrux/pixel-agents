//! Rich text, layout results and everything read off them: quads, hit tests, selection and caret
//! rectangles, link areas and decorations.
//!
//! Coordinates are **logical pixels** with the origin at the top-left of the layout. A layout is
//! built with a scale factor (physical pixels per logical pixel) so glyphs are shaped and rastered
//! at the size they are shown; everything this module returns is divided back by it.

use std::ops::Range;

use parley::layout::{Affinity, PositionedLayoutItem};
use parley::{Cursor as PCursor, Selection};

use crate::direction::Direction;
use crate::raster::FontInstance;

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

/// Horizontal alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    /// Start edge of the base direction.
    #[default]
    Start,
    /// Centre.
    Center,
    /// End edge.
    End,
}

/// Base text parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextParams {
    /// Font size px.
    pub size: f32,
    /// Line height px; zero or less means the font's own line height (CSS `normal`).
    pub line_height: f32,
    /// Default colour.
    pub color: [u8; 4],
}

/// A caret position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    /// Byte offset into the logical text, on a cluster boundary.
    pub byte: usize,
    /// Which side of a line or direction break the caret sits on: the upstream (trailing) side of
    /// the glyph before it. Only matters at a soft wrap and at a change of direction.
    pub trailing: bool,
}

/// One glyph quad referencing the glyph atlas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphQuad {
    /// Atlas page.
    pub page: u32,
    /// Rect in the page, px: `[x0, y0, x1, y1]`.
    pub uv: [f32; 4],
    /// Rect relative to the layout origin, logical px: `[x0, y0, x1, y1]`.
    pub pos: [f32; 4],
    /// Colour (white for colour glyphs, whatever the span asked for otherwise).
    pub color: [u8; 4],
    /// The glyph is a colour bitmap (emoji): paint it untinted.
    pub is_color: bool,
}

/// A link's hit areas.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkArea {
    /// Target.
    pub target: String,
    /// Rects `[x0, y0, x1, y1]`, one per line the link covers.
    pub rects: Vec<[f32; 4]>,
}

/// What a [`Decoration`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecorationKind {
    /// A line below the text (links).
    Underline,
    /// A line through the text.
    Strike,
    /// A filled box behind the text (code, mention).
    Background,
}

/// A filled rectangle painted with the text, behind it for `Background`, over it otherwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decoration {
    /// What it is.
    pub kind: DecorationKind,
    /// `[x0, y0, x1, y1]`, logical px.
    pub rect: [f32; 4],
    /// RGBA.
    pub color: [u8; 4],
}

/// The colour of link text when the span names none (CLAUDE.md, link `#4998c0`).
pub const LINK_COLOR: [u8; 4] = [0x49, 0x98, 0xc0, 255];
/// The box behind a `code` span (deep-inset `#141312`).
pub const CODE_BACKGROUND: [u8; 4] = [0x14, 0x13, 0x12, 255];
/// The box behind a mention (the link colour, translucent).
pub const MENTION_BACKGROUND: [u8; 4] = [0x49, 0x98, 0xc0, 64];

/// One glyph to draw, in physical pixels, before it has a place in the atlas.
#[derive(Clone, Copy)]
pub(crate) struct Placed {
    pub instance: u32,
    pub glyph: u32,
    pub x: f32,
    pub y: f32,
    pub color: [u8; 4],
}

/// A laid-out paragraph.
pub struct Layout {
    pub(crate) text: String,
    pub(crate) inner: parley::Layout<u32>,
    pub(crate) scale: f32,
    pub(crate) dir: Direction,
    pub(crate) spans: Vec<(Range<usize>, SpanStyle)>,
    pub(crate) instances: Vec<FontInstance>,
    pub(crate) placed: Vec<Placed>,
    pub(crate) quads: Vec<GlyphQuad>,
    pub(crate) decorations: Vec<Decoration>,
    pub(crate) links: Vec<LinkArea>,
    pub(crate) mentions: Vec<LinkArea>,
    pub(crate) size: (f32, f32),
    pub(crate) generation: u64,
}

fn rect_of(b: &parley::BoundingBox, scale: f32) -> [f32; 4] {
    [
        b.x0 as f32 / scale,
        b.y0 as f32 / scale,
        b.x1 as f32 / scale,
        b.y1 as f32 / scale,
    ]
}

impl Layout {
    /// Width × height px (of the content, not of the container it was wrapped in).
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// The paragraph direction that was used (first-strong of the text).
    pub fn direction(&self) -> Direction {
        self.dir
    }

    /// Number of lines after wrapping.
    pub fn line_count(&self) -> usize {
        self.inner.len()
    }

    /// Ascent and descent of the font the first glyph run was shaped with, as the font states them
    /// (not rounded to whole pixels like a line box), logical px. This is what a canvas's
    /// `textBaseline = 'middle'` is centred on.
    pub(crate) fn primary_font_ascent_descent(&self) -> Option<(f32, f32)> {
        let line = self.inner.get(0)?;
        for item in line.items() {
            if let PositionedLayoutItem::GlyphRun(gr) = item {
                let m = gr.run().font_metrics();
                return Some((m.ascent / self.scale, m.descent / self.scale));
            }
        }
        None
    }

    /// Baseline of the first line, logical px.
    pub(crate) fn first_baseline(&self) -> Option<f32> {
        self.inner.first_baseline().map(|b| b / self.scale)
    }

    /// The scale factor the layout was built with.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Hit test a point (layout coordinates, logical px): the caret position nearest to it.
    pub fn hit(&self, x: f32, y: f32) -> Cursor {
        let c = PCursor::from_point(&self.inner, x * self.scale, y * self.scale);
        Cursor {
            byte: c.index(),
            trailing: c.affinity() == Affinity::Upstream,
        }
    }

    fn pcursor(&self, c: Cursor) -> PCursor {
        PCursor::from_byte_index(
            &self.inner,
            c.byte.min(self.text.len()),
            if c.trailing {
                Affinity::Upstream
            } else {
                Affinity::Downstream
            },
        )
    }

    /// The caret rectangle of a cursor, `[x0, y0, x1, y1]`, `width` px wide.
    pub fn caret_rect(&self, c: Cursor, width: f32) -> [f32; 4] {
        let b = self.pcursor(c).geometry(&self.inner, width * self.scale);
        rect_of(&b, self.scale)
    }

    /// The caret that sits at a byte offset, in the paragraph's own reading order (downstream).
    pub fn cursor_at(&self, byte: usize) -> Cursor {
        let c =
            PCursor::from_byte_index(&self.inner, byte.min(self.text.len()), Affinity::Downstream);
        Cursor {
            byte: c.index(),
            trailing: c.affinity() == Affinity::Upstream,
        }
    }

    /// Every byte offset a caret can stand on (cluster boundaries, in logical order, ending with
    /// the text length).
    pub fn boundaries(&self) -> Vec<usize> {
        let mut b: Vec<usize> = Vec::new();
        for line in self.inner.lines() {
            for item in line.items() {
                if let PositionedLayoutItem::GlyphRun(gr) = item {
                    for cl in gr.run().clusters() {
                        let r = cl.text_range();
                        b.push(r.start);
                        b.push(r.end);
                    }
                }
            }
        }
        b.push(self.text.len());
        b.sort_unstable();
        b.dedup();
        b
    }

    /// Selection rectangles for a logical byte range (bidi-aware: a range that crosses a
    /// direction change gives one rectangle per visual piece, and one per line it spans).
    ///
    /// A cluster is selected whole when its first byte is in the range, so a range that cuts a
    /// ligature or a combining sequence highlights the unit the shaper made. When a hard line
    /// break is selected the rectangle grows a quarter of an em past the end of the line, as
    /// browsers do, so a multi-line selection shows where the newlines are.
    ///
    /// (This is not `parley::Selection::geometry`: that one finds the lines to visit from the two
    /// cursors and visits none for a range starting at byte 0 of a right-to-left line that ends in
    /// a hard break, which `tests/chromium.rs` caught.)
    pub fn selection_rects(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        let end = range.end.min(self.text.len());
        let start = range.start.min(end);
        let mut out = Vec::new();
        if start == end {
            return out;
        }
        let range = start..end;
        for line in self.inner.lines() {
            let lr = line.text_range();
            if lr.end <= range.start || lr.start >= range.end {
                continue;
            }
            let m = line.metrics();
            let top = f32::min(m.block_min_coord, m.content_block_min_coord);
            let bottom = f32::max(m.block_max_coord, m.content_block_max_coord);
            let origin = m.offset + m.inline_min_coord;
            let mut piece_start = origin;
            let mut x = origin;
            let mut newline_em = 0.0;
            for run in line.runs() {
                for cl in run.visual_clusters() {
                    let adv = cl.advance();
                    let cr = cl.text_range();
                    if range.contains(&cr.start) {
                        if cl.is_hard_line_break() {
                            let fm = run.font_metrics();
                            newline_em = (fm.ascent + fm.descent) * 0.25;
                        }
                        x += adv;
                    } else {
                        if x != piece_start {
                            out.push([piece_start, top, x, bottom]);
                        }
                        x += adv;
                        piece_start = x;
                    }
                }
            }
            let (mut x0, mut x1) = (piece_start, x);
            if newline_em > 0.0 {
                // The tail goes on the side where the line's text ends.
                if self.dir == Direction::Rtl {
                    x0 -= newline_em;
                } else {
                    x1 += newline_em;
                }
            }
            if x1 != x0 {
                out.push([x0, top, x1, bottom]);
            }
        }
        let s = self.scale;
        out.into_iter()
            .map(|r| [r[0] / s, r[1] / s, r[2] / s, r[3] / s])
            .collect()
    }

    /// The word under a point, as a byte range (double click).
    pub fn word_at(&self, x: f32, y: f32) -> Range<usize> {
        Selection::word_from_point(&self.inner, x * self.scale, y * self.scale).text_range()
    }

    /// Glyph quads to paint. Valid while [`Layout::is_stale`] is false.
    pub fn glyph_quads(&self) -> Vec<GlyphQuad> {
        self.quads.clone()
    }

    /// Glyph quads without the copy.
    pub fn quads(&self) -> &[GlyphQuad] {
        &self.quads
    }

    /// Underlines, strike lines and background boxes.
    pub fn decorations(&self) -> &[Decoration] {
        &self.decorations
    }

    /// Link areas.
    pub fn links(&self) -> Vec<LinkArea> {
        self.links.clone()
    }

    /// Mention areas (`target` is the user id).
    pub fn mentions(&self) -> Vec<LinkArea> {
        self.mentions.clone()
    }

    /// The link under a point, if any.
    pub fn link_at(&self, x: f32, y: f32) -> Option<&str> {
        self.links
            .iter()
            .find(|l| {
                l.rects
                    .iter()
                    .any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
            })
            .map(|l| l.target.as_str())
    }

    /// The logical text (for copy and AccessKit labels).
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text of a byte range, snapped inward to char boundaries.
    pub fn text_in(&self, range: Range<usize>) -> &str {
        let t = &self.text;
        let mut s = range.start.min(t.len());
        let mut e = range.end.min(t.len());
        while s < e && !t.is_char_boundary(s) {
            s += 1;
        }
        while e > s && !t.is_char_boundary(e) {
            e -= 1;
        }
        &t[s..e]
    }

    /// True when the atlas was cleared after this layout's quads were made. Call
    /// [`TextSystem::refresh`](crate::TextSystem::refresh) before painting it again.
    pub fn is_stale(&self, atlas_generation: u64) -> bool {
        self.generation != atlas_generation
    }
}
