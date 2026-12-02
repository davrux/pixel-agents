//! Small drawing helpers shared by the bar and the Space panel. Strings the CODE wrote go through
//! [`pa_kit::house_label`] or the `form` module's fixed-line-height text; strings a user or the
//! server wrote (display names, zone labels, provider labels, server errors) go through pa-text
//! (bidi and emoji), never through egui's own layout.

use egui::{Color32, Pos2, Rect, Sense, Ui, vec2};
use pa_kit::RichText;

/// The red of an error line (`#f0a6a2`).
pub const ERR: Color32 = Color32::from_rgb(0xf0, 0xa6, 0xa2);

/// A one-pixel horizontal rule.
pub fn rule(ui: &mut Ui) {
    // `border-bottom:1px solid #2c2a28`: every separator between rows is one pixel.
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, pa_kit::SEPARATOR);
}

/// Paints `text` centred in `rect` through pa-text (a badge, a glyph on a tile).
pub fn paint_centered(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    let host = pa_kit::TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(text),
        size,
        0.0,
        color,
        None,
        pa_text::Align::Start,
    );
    let (w, h) = layout.size();
    host.paint(
        ui.painter(),
        Pos2::new(rect.center().x - w / 2.0, rect.center().y - h / 2.0),
        &layout,
        None,
    );
}
