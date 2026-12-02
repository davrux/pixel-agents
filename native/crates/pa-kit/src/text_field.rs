//! A text field in the house look over egui's `TextEdit` (IME, undo, selection, password masking,
//! AccessKit text-edit semantics all come from egui). Editing text is shown in logical order,
//! without bidi: DEV-09. Everything DISPLAYED goes through pa-text instead.

use egui::{FontFamily, FontId, Id, Margin, Pos2, Rect, Response, Stroke, TextEdit, Ui};

use crate::tokens::*;

/// Text field over egui `TextEdit` (IME, undo, AccessKit). Bidi while editing: DEV-09.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextField {
    /// Placeholder.
    pub placeholder: String,
    /// Max length in UTF-16 units (`maxLength`).
    pub max_utf16: Option<usize>,
    /// Mask as a password.
    pub password: bool,
    /// The accessible name (what a screen reader calls the field). Falls back to the placeholder.
    /// A field a visible label names calls `Response::labelled_by` instead.
    pub label: String,
}

/// Number of UTF-16 code units of `s` (what `maxLength` counts).
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Cuts `s` to at most `max` UTF-16 units, on a character boundary.
pub fn truncate_utf16(s: &mut String, max: usize) {
    if utf16_len(s) <= max {
        return;
    }
    let mut n = 0;
    let mut cut = s.len();
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > max {
            cut = i;
            break;
        }
    }
    s.truncate(cut);
}

/// Where a field draws and what it is called.
#[derive(Debug, Clone, Copy, Default)]
pub struct FieldLayout {
    /// Fixed `TextEdit` id (so a dialog can focus it); `None` = automatic.
    pub id: Option<Id>,
    /// Outer width; `None` = the available width.
    pub width: Option<f32>,
}

/// The two sizes an input has in the original.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldLook {
    /// Type size, px.
    pub font: f32,
    /// Padding inside the border, px.
    pub pad: egui::Vec2,
}

impl FieldLook {
    /// A dialog's input: 1 rem, padding 0.5 by 0.6 rem (44 px tall).
    pub const DIALOG: FieldLook = FieldLook {
        font: 20.0,
        pad: egui::vec2(12.0, 10.0),
    };
    /// `.pa-input`, a panel's form field: 0.95 rem, padding 0.4 by 0.55 rem (39 px tall).
    pub const SKIN: FieldLook = FieldLook {
        font: 19.0,
        pad: egui::vec2(11.0, 8.0),
    };
}

/// The box of an input (`.pa-input`): inset fill, the 2 px border, radius 0.35 rem, the control
/// bevel, and the link-blue ring while it has the focus. For a field that is drawn rather than
/// edited (a read-only path, a hotkey recorder) as well as for [`TextField`].
pub fn input_box(painter: &egui::Painter, r: Rect, focused: bool) {
    painter.rect(
        r,
        0.35 * REM,
        INSET,
        Stroke::new(BORDER_WIDTH, BORDER),
        egui::StrokeKind::Inside,
    );
    let inner = r.shrink(BORDER_WIDTH);
    let inset = (0.35 * REM - BORDER_WIDTH) * 0.55;
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.top()),
            Pos2::new(inner.right() - inset, inner.top() + 2.0),
        ),
        0.0,
        BEVEL_TOP,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
            Pos2::new(inner.right() - inset, inner.bottom()),
        ),
        0.0,
        BEVEL_BOTTOM,
    );
    if focused {
        crate::draw::focus_ring(painter, r, 0.35 * REM);
    }
}

impl TextField {
    /// Shows the field editing `value`.
    pub fn show(&self, ui: &mut Ui, value: &mut String) -> Response {
        self.show_with(ui, value, FieldLayout::default()).0
    }

    /// Shows the field; returns the response and the `TextEdit` output (for cursor control).
    pub fn show_with(
        &self,
        ui: &mut Ui,
        value: &mut String,
        layout: FieldLayout,
    ) -> (Response, egui::text_edit::TextEditOutput) {
        self.show_look(ui, value, layout, FieldLook::DIALOG)
    }

    /// [`show_with`](Self::show_with) at another size.
    pub fn show_look(
        &self,
        ui: &mut Ui,
        value: &mut String,
        layout: FieldLayout,
        look: FieldLook,
    ) -> (Response, egui::text_edit::TextEditOutput) {
        let id = layout.id.unwrap_or_else(|| ui.next_auto_id());
        let width = layout.width.unwrap_or_else(|| ui.available_width());
        let focused = ui.memory(|m| m.has_focus(id));
        let frame = egui::Frame::new()
            .fill(INSET)
            .stroke(Stroke::new(BORDER_WIDTH, BORDER))
            .corner_radius(0.35 * REM)
            .inner_margin(Margin::symmetric(look.pad.x as i8, 0));
        let font = FontId::new(look.font, FontFamily::Proportional);
        // The CSS line box of this font is its size; egui's row is taller, and the field must
        // not grow by the difference. So the content box is allocated at exactly the CSS height
        // and the editor is placed inside it: two `add_space` calls around the editor were each
        // rounded to the pixel grid, which made a 39 px field 40 px tall.
        let row_h = ui.fonts_mut(|f| f.row_height(&font));
        let content_h = look.font + 2.0 * look.pad.y;
        let inner_w = (width - 2.0 * BORDER_WIDTH - 2.0 * look.pad.x).max(8.0);
        let mut prepared = frame.begin(ui);
        let out = {
            let ui = &mut prepared.content_ui;
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            let (slot, _) =
                ui.allocate_exact_size(egui::vec2(inner_w, content_h), egui::Sense::hover());
            let top = ((content_h - row_h) / 2.0).floor().max(0.0);
            let edit_rect = egui::Rect::from_min_size(
                Pos2::new(slot.left(), slot.top() + top),
                egui::vec2(inner_w, row_h),
            );
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(edit_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let ui = &mut ui;
            // `::placeholder` is Chromium's own grey (`#757575`), not a skin token. egui paints a
            // hint in its weak text colour whatever colour the hint itself names, so that is the
            // colour to set (it came out as 160 grey against the original's 117).
            ui.visuals_mut().weak_text_color = Some(egui::Color32::from_rgb(0x75, 0x75, 0x75));
            let mut edit = TextEdit::singleline(value)
                .id(id)
                .password(self.password)
                .frame(egui::Frame::NONE)
                .desired_width(inner_w)
                .font(font)
                .text_color(TEXT);
            if !self.placeholder.is_empty() {
                edit = edit.hint_text(
                    egui::RichText::new(&self.placeholder)
                        .color(egui::Color32::from_rgb(0x75, 0x75, 0x75)),
                );
            }
            if let Some(m) = self.max_utf16 {
                edit = edit.char_limit(m);
            }
            edit.show(ui)
        };
        let outer = prepared.end(ui);
        let name = if self.label.is_empty() {
            &self.placeholder
        } else {
            &self.label
        };
        if !name.is_empty() {
            ui.ctx()
                .accesskit_node_builder(id, |n| n.set_label(name.as_str()));
        }
        if let Some(m) = self.max_utf16 {
            truncate_utf16(value, m);
        }
        let r = outer.rect;
        let p = ui.painter();
        let inner = r.shrink(BORDER_WIDTH);
        let inset = (0.35 * REM - BORDER_WIDTH) * 0.55;
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(inner.left() + inset, inner.top()),
                Pos2::new(inner.right() - inset, inner.top() + 2.0),
            ),
            0.0,
            BEVEL_TOP,
        );
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
                Pos2::new(inner.right() - inset, inner.bottom()),
            ),
            0.0,
            BEVEL_BOTTOM,
        );
        if focused || out.response.response.has_focus() {
            crate::draw::focus_ring(p, r, 0.35 * REM);
        }
        (out.response.response.clone(), out)
    }
}
