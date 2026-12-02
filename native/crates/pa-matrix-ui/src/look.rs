//! Drawing primitives of the panel in the original's terms: text placed at a point with the CSS
//! line box of its size (FS Pixel Sans' line box is its type size), ellipsised to a width,
//! letter-spaced captions, and the bevelled boxes of `.pa-b`, `.mx-err` and `.mx-warn`. Rows are laid
//! out as rectangles measured off the original (`native/tools/ui-compare/shots/matrix.mts`), so
//! these put pixels at exact places rather than flowing widgets.

use egui::{Color32, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, vec2};
use pa_kit::tokens::*;
use pa_kit::{RichText, TextHost};
use pa_text::{Align as TAlign, Span, SpanStyle};

/// The text as one run, bold when asked (`font-weight:600`).
pub fn rich(text: &str, bold: bool) -> RichText {
    if bold {
        RichText {
            spans: vec![Span {
                text: text.to_owned(),
                style: SpanStyle {
                    bold: true,
                    ..SpanStyle::default()
                },
            }],
        }
    } else {
        RichText::plain(text)
    }
}

/// The width of `text` set in `size`.
pub fn text_w(ui: &Ui, text: &str, size: f32, bold: bool) -> f32 {
    TextHost::of(ui.ctx())
        .layout(
            ui.ctx(),
            &rich(text, bold),
            size,
            size,
            TEXT,
            None,
            TAlign::Start,
        )
        .size()
        .0
}

/// Paints `text` with its line box's top-left corner at `at`; returns its width.
pub fn paint_text(ui: &Ui, at: Pos2, text: &str, size: f32, color: Color32, bold: bool) -> f32 {
    let w = paint_text_on(ui.ctx(), ui.painter(), at, text, size, color, bold);
    announce(ui, Rect::from_min_size(at, vec2(w, size)), text);
    w
}

/// Announces `text` as a label over `rect`, so a screen reader (and a test) reads what the box says.
pub fn announce(ui: &Ui, rect: Rect, text: &str) {
    if text.is_empty() {
        return;
    }
    let id = ui.scope_id().with((
        "pa-matrix-ui/label",
        text,
        rect.min.x.to_bits(),
        rect.min.y.to_bits(),
    ));
    ui.interact(rect, id, egui::Sense::hover())
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

/// [`paint_text`] without the announcement (a letter of a spaced caption).
pub fn paint_glyph(ui: &Ui, at: Pos2, text: &str, size: f32, color: Color32) -> f32 {
    paint_text_on(ui.ctx(), ui.painter(), at, text, size, color, false)
}

/// Where the browser sets a glyph inside its line box: FS Pixel Sans lands one pixel lower than
/// pa-text does at 20 px and at 14.4 px (measured against the original, every other size
/// used here agrees).
fn nudge(size: f32) -> f32 {
    if size >= 20.0 || (14.0 < size && size < 15.0) {
        1.0
    } else {
        0.0
    }
}

/// [`paint_text`] on a painter of its own (a clipped one).
pub fn paint_text_on(
    ctx: &egui::Context,
    painter: &Painter,
    at: Pos2,
    text: &str,
    size: f32,
    color: Color32,
    bold: bool,
) -> f32 {
    let host = TextHost::of(ctx);
    let layout = host.layout(
        ctx,
        &rich(text, bold),
        size,
        size,
        color,
        None,
        TAlign::Start,
    );
    let w = layout.size().0;
    host.paint(painter, at + vec2(0.0, nudge(size)), &layout, None);
    w
}

/// `text-overflow:ellipsis` on one line: `text` cut to fit `max_w`, with `…` when it was cut.
pub fn ellipsize(ui: &Ui, text: &str, size: f32, bold: bool, max_w: f32) -> String {
    if text_w(ui, text, size, bold) <= max_w {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cut: String = chars[..mid].iter().collect::<String>() + "\u{2026}";
        if text_w(ui, &cut, size, bold) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "\u{2026}"
}

/// A line of text at `at`, ellipsised to `max_w` (a name or a preview in a row).
pub fn paint_line(
    ui: &Ui,
    at: Pos2,
    text: &str,
    size: f32,
    color: Color32,
    bold: bool,
    max_w: f32,
) -> f32 {
    let cut = ellipsize(ui, text, size, bold, max_w);
    let w = paint_text_on(ui.ctx(), ui.painter(), at, &cut, size, color, bold);
    announce(ui, Rect::from_min_size(at, vec2(w, size)), text);
    w
}

/// Letter-spaced upper-case caption (`.grouplbl`: `letter-spacing:1px; text-transform:uppercase`).
pub fn paint_caption(ui: &Ui, at: Pos2, text: &str, size: f32, color: Color32) -> f32 {
    let mut x = at.x;
    for c in text.to_uppercase().chars() {
        let s = c.to_string();
        x += paint_glyph(ui, Pos2::new(x, at.y), &s, size, color).round() + 1.0;
    }
    announce(ui, rect_at(at, x - at.x, size), text);
    x - at.x
}

/// The control box of `.mx-err`, `.mx-warn` and `.mx-notice`: 2 px border, radius 0.45 rem, the
/// bevel strips in `top` and `bottom`.
pub fn notice_box(painter: &Painter, r: Rect, fill: Color32, top: Color32, bottom: Color32) {
    let radius = 0.45 * REM;
    painter.rect(
        r,
        radius,
        fill,
        Stroke::new(BORDER_WIDTH, BORDER),
        StrokeKind::Inside,
    );
    let inner = r.shrink(BORDER_WIDTH);
    let inset = (radius - BORDER_WIDTH) * 0.55;
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.top()),
            Pos2::new(inner.right() - inset, inner.top() + 2.0),
        ),
        0.0,
        top,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
            Pos2::new(inner.right() - inset, inner.bottom()),
        ),
        0.0,
        bottom,
    );
}

/// The soft glow of a live dot (`box-shadow:0 0 4px 1px`).
pub fn glow(painter: &Painter, c: Pos2, r: f32, color: Color32) {
    for (grow, a) in [(5.0, 0.10), (3.5, 0.18), (2.0, 0.30), (1.0, 0.45)] {
        painter.circle_filled(c, r + grow, color.gamma_multiply(a));
    }
}

/// A rectangle `w` by `h` at `pos` of the ui's coordinate space.
pub fn rect_at(pos: Pos2, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos, vec2(w, h))
}
