//! The editor's own controls: `#pa-chars` and `#pa-c-import` style their buttons, fields and tick
//! boxes themselves (`CharacterEditor.ts`'s `<style>`), at sizes the shared `.pa-b` does not have.
//!
//! Every height here is one number per kind of control, never a function of the glyphs on it: in
//! the original an emoji or a symbol from a fallback font makes a button a few pixels taller than
//! its neighbours, and that jitter is not reproduced.

use egui::{
    Color32, CursorIcon, Pos2, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    vec2,
};
use pa_kit::tokens::*;
use pa_kit::{FieldLook, HOVER_FILL, TextHost, bevel, bevel_colored};
use pa_text::{Align, RichText};

/// Radius of every editor control: `border-radius:0.35rem`.
const RADIUS: f32 = 0.35 * REM;

/// What one editor button looks like.
#[derive(Debug, Clone, Copy)]
pub struct BtnSpec {
    /// Type size.
    pub font: f32,
    /// Horizontal padding inside the border.
    pub pad_x: f32,
    /// Outer height, border included.
    pub height: f32,
}

impl BtnSpec {
    /// `#pa-chars button`: 1 rem, padding 0.4 by 0.6 rem.
    pub const BIG: BtnSpec = BtnSpec {
        font: 20.0,
        pad_x: 12.0,
        height: 40.0,
    };
    /// A direction tab: the same with 0.8 rem of side padding.
    pub const TAB: BtnSpec = BtnSpec {
        font: 20.0,
        pad_x: 16.0,
        height: 40.0,
    };
    /// A tool button (`✏ Paint`): the same, 44 px tall (the symbol's line).
    pub const TOOL: BtnSpec = BtnSpec {
        font: 20.0,
        pad_x: 12.0,
        height: 44.0,
    };
    /// `#pa-c-tracks button`: 0.9 rem, padding 0.25 by 0.5 rem.
    pub const TRACK: BtnSpec = BtnSpec {
        font: 18.0,
        pad_x: 10.0,
        height: 32.0,
    };
    /// `.foot button`: 0.6 rem of padding all round.
    pub const FOOT: BtnSpec = BtnSpec {
        font: 20.0,
        pad_x: 12.0,
        height: 48.0,
    };
    /// `#pa-c-import button`: 0.95 rem, padding 0.35 by 0.6 rem.
    pub const IMPORT: BtnSpec = BtnSpec {
        font: 19.0,
        pad_x: 12.0,
        height: 37.0,
    };
}

/// A bevelled editor button. `on` is `button.on` (the primary red); `width` forces the outer width
/// (`flex:1`). Disabled buttons are drawn at 0.4 opacity, as `button:disabled` is.
pub fn button(ui: &mut Ui, label: &str, spec: BtnSpec, on: bool, width: Option<f32>) -> Response {
    let enabled = ui.is_enabled();
    let host = TextHost::of(ui.ctx());
    let alpha = if enabled { 1.0 } else { 0.4 };
    let text = if on { Color32::WHITE } else { TEXT };
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        spec.font,
        spec.font.round(),
        text.gamma_multiply(alpha),
        None,
        Align::Start,
    );
    let (tw, th) = layout.size();
    let natural = tw.ceil() + 2.0 * spec.pad_x + 2.0 * BORDER_WIDTH;
    let size = vec2(width.unwrap_or(natural).max(natural), spec.height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::Button, enabled, label);
        i.selected = Some(on);
        i
    });
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered() && enabled;
        let p = ui.painter();
        if on {
            let fill = if hovered {
                pa_kit::PRIMARY_HOVER
            } else {
                PRIMARY
            };
            bevel_colored(
                p,
                rect,
                RADIUS,
                fill.gamma_multiply(alpha),
                PRIMARY_TOP,
                PRIMARY_BOTTOM,
            );
        } else {
            let fill = if hovered { HOVER_FILL } else { INSET };
            bevel(p, rect, RADIUS, fill.gamma_multiply(alpha));
        }
        host.paint(
            p,
            Pos2::new(rect.center().x - tw / 2.0, rect.center().y - th / 2.0),
            &layout,
            None,
        );
        if resp.has_focus() {
            ui.ctx().request_repaint();
        }
    }
    resp
}

/// `#pa-chars input[type=text]`: 1 rem, padding 0.4 by 0.6 rem (40 px tall).
pub const NAME_FIELD: FieldLook = FieldLook {
    font: 20.0,
    pad: vec2(12.0, 8.0),
};
/// `#pa-chars input[type=number]`: 0.95 rem, padding 0.3 by 0.4 rem (35 px tall).
pub const NUMBER_FIELD: FieldLook = FieldLook {
    font: 19.0,
    pad: vec2(8.0, 6.0),
};
/// `#pa-c-import input[type=number]`: 0.9 rem, padding 0.25 by 0.3 rem (32 px tall).
pub const IMPORT_FIELD: FieldLook = FieldLook {
    font: 18.0,
    pad: vec2(6.0, 5.0),
};

/// What precedes a tick box's text: its 4 px left margin, the 13 px box, 3 px of right margin and
/// the space the markup has between `<input>` and the words (0.13 em in FS Pixel Sans).
pub fn tick_lead(font: f32) -> f32 {
    4.0 + 13.0 + 3.0 + 0.13 * font
}

/// Chromium's own tick box, which `#pa-chars` does not restyle: 13 px, 2 px radius, the browser's
/// blue (`#0075ff`) with a white tick when on and a white box with a grey border when off.
/// `margin: 3px 3px 3px 4px` is part of it. Returns the whole `<label>`, text included.
pub fn tick_box(ui: &mut Ui, on: &mut bool, label: &str, font: f32, color: Color32) -> Response {
    const BOX: f32 = 13.0;
    const BROWSER_BLUE: Color32 = Color32::from_rgb(0x00, 0x75, 0xff);
    const BROWSER_GREY: Color32 = Color32::from_rgb(0x76, 0x76, 0x76);
    let enabled = ui.is_enabled();
    let host = TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        font,
        font.round(),
        color,
        None,
        Align::Start,
    );
    let (tw, th) = layout.size();
    let lead = tick_lead(font);
    let (row, mut resp) = ui.allocate_exact_size(
        vec2(lead + tw.ceil(), font.round().max(th).max(19.0)),
        Sense::click(),
    );
    if enabled && resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let checked = *on;
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, checked, label));
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(row) {
        let b = Rect::from_min_size(
            Pos2::new(row.left() + 4.0, row.center().y - BOX / 2.0),
            vec2(BOX, BOX),
        );
        let p = ui.painter();
        if checked {
            p.rect_filled(b, 2.0, BROWSER_BLUE);
            let s = BOX;
            let tick = Stroke::new(2.0, Color32::WHITE);
            p.line_segment(
                [
                    Pos2::new(b.left() + 0.2 * s, b.top() + 0.52 * s),
                    Pos2::new(b.left() + 0.42 * s, b.top() + 0.74 * s),
                ],
                tick,
            );
            p.line_segment(
                [
                    Pos2::new(b.left() + 0.42 * s, b.top() + 0.74 * s),
                    Pos2::new(b.left() + 0.82 * s, b.top() + 0.28 * s),
                ],
                tick,
            );
        } else {
            p.rect(
                b,
                2.0,
                Color32::WHITE,
                Stroke::new(1.0, BROWSER_GREY),
                StrokeKind::Inside,
            );
        }
        host.paint(
            p,
            Pos2::new(row.left() + lead, row.center().y - th / 2.0),
            &layout,
            None,
        );
    }
    resp
}
