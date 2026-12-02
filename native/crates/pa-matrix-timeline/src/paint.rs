//! Text and boxes placed at exact points, the way the original's boxes are measured: a line of
//! text with the CSS line box of its size (FS Pixel Sans' line box is its type size) and the
//! bevelled control box. The timeline lays its rows out as rectangles from these.

use egui::{Color32, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, vec2};
use pa_kit::tokens::*;
use pa_kit::{RichText, TextHost};
use pa_text::{Align, Span, SpanStyle};

fn rich(text: &str, bold: bool) -> RichText {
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

/// Where the browser sets a glyph inside its line box: FS Pixel Sans lands one pixel lower than
/// pa-text does at 20 px and at 14.4 px.
fn nudge(size: f32) -> f32 {
    if size >= 20.0 || (14.0 < size && size < 15.0) {
        1.0
    } else {
        0.0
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
            Align::Start,
        )
        .size()
        .0
}

/// Paints `text` with its line box's top-left corner at `at`; returns its width. The text is also
/// announced as a label, so a screen reader (and a test) reads what the box says.
pub fn text(ui: &Ui, at: Pos2, text: &str, size: f32, color: Color32, bold: bool) -> f32 {
    let w = text_on(ui.ctx(), ui.painter(), at, text, size, color, bold);
    announce(ui, Rect::from_min_size(at, vec2(w, size)), text);
    w
}

/// [`text`] without the announcement (a marker the row's own text already stands for).
pub fn text_nolabel(ui: &Ui, at: Pos2, text: &str, size: f32, color: Color32) -> f32 {
    text_on(ui.ctx(), ui.painter(), at, text, size, color, false)
}

/// Announces `text` as a label over `rect`.
pub fn announce(ui: &Ui, rect: Rect, text: &str) {
    if text.is_empty() {
        return;
    }
    let id = ui.scope_id().with((
        "pa-matrix-timeline/label",
        text,
        rect.min.x.to_bits(),
        rect.min.y.to_bits(),
    ));
    ui.interact(rect, id, egui::Sense::hover())
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

/// [`text`] without the announcement (a letter of a spaced caption).
pub fn glyph(ui: &Ui, at: Pos2, text: &str, size: f32, color: Color32) -> f32 {
    text_on(ui.ctx(), ui.painter(), at, text, size, color, false)
}

/// [`text`] on a painter of its own.
pub fn text_on(
    ctx: &egui::Context,
    painter: &Painter,
    at: Pos2,
    s: &str,
    size: f32,
    color: Color32,
    bold: bool,
) -> f32 {
    let host = TextHost::of(ctx);
    let layout = host.layout(ctx, &rich(s, bold), size, size, color, None, Align::Start);
    let w = layout.size().0;
    host.paint(painter, at + vec2(0.0, nudge(size)), &layout, None);
    w
}

/// `text-overflow:ellipsis`: `s` cut to fit `max_w`, with `…` when it was cut.
pub fn ellipsize(ui: &Ui, s: &str, size: f32, bold: bool, max_w: f32) -> String {
    if text_w(ui, s, size, bold) <= max_w {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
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

/// A control box: 2 px border, `radius`, the two bevel strips.
pub fn bevel_box(
    painter: &Painter,
    r: Rect,
    radius: f32,
    fill: Color32,
    top: Color32,
    bottom: Color32,
) {
    painter.rect(
        r,
        radius,
        fill,
        Stroke::new(BORDER_WIDTH, BORDER),
        StrokeKind::Inside,
    );
    let inner = r.shrink(BORDER_WIDTH);
    let inset = (radius - BORDER_WIDTH).max(0.0) * 0.55;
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

/// A line of text cut to `max_w` with an ellipsis, announced with its whole text.
#[allow(clippy::too_many_arguments)]
pub fn line(
    ui: &Ui,
    at: Pos2,
    full: &str,
    size: f32,
    color: Color32,
    bold: bool,
    max_w: f32,
) -> f32 {
    let cut = ellipsize(ui, full, size, bold, max_w);
    let w = text_on(ui.ctx(), ui.painter(), at, &cut, size, color, bold);
    announce(ui, Rect::from_min_size(at, vec2(w, size)), full);
    w
}
