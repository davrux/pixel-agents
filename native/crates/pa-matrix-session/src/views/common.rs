//! Small widgets the session views share: the text link, the ok/warn chip, a read-only field, a
//! group label. Strings the code wrote go through `house_label`; what a server or a user wrote
//! goes through `user_text` (pa-kit's rule).

use egui::{
    Color32, CursorIcon, Frame, Margin, Pos2, Response, Role, Sense, Stroke, Ui, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{ERROR_TEXT, KitIntent, RichText, TextHost, UserTextOpts, house_label, user_text_ext};
use pa_text::Align as TAlign;

/// `.mx-label` in a group heading: small, dim, upper case.
pub(crate) fn group_label(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    house_label(ui, text, 15.6, DIM);
    ui.add_space(6.0);
}

/// A field label (`labelEl`).
pub(crate) fn label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    house_label(ui, text, 16.0, MUTED);
    ui.add_space(4.0);
}

/// `mutedLine`: a wrapped muted paragraph.
pub(crate) fn muted(ui: &mut Ui, text: &str) {
    pa_kit::house_paragraph(ui, text, 18.0, MUTED);
    ui.add_space(6.0);
}

/// `warnLine`.
pub(crate) fn warn(ui: &mut Ui, text: &str) {
    pa_kit::house_paragraph(ui, text, 18.0, Color32::from_rgb(0xe0, 0xa8, 0x6a));
    ui.add_space(6.0);
}

/// `errText` / `errSlot`: an alert line; the AccessKit role is `Alert` so a screen reader says it.
pub(crate) fn error(ui: &mut Ui, text: &str) {
    let mut sink = Vec::new();
    let r = user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size: 18.0,
            color: ERROR_TEXT,
            selectable: true,
            ..UserTextOpts::default()
        },
        &mut sink,
    );
    r.widget_info(|| WidgetInfo::labeled(Role::Alert, true, text));
    ui.add_space(6.0);
}

/// A text-only link (underlined `#4998c0`).
pub(crate) fn link(ui: &mut Ui, text: &str) -> Response {
    let host = TextHost::of(ui.ctx());
    let enabled = ui.is_enabled();
    let color = if enabled {
        LINK
    } else {
        LINK.gamma_multiply(0.5)
    };
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(text),
        17.0,
        0.0,
        color,
        None,
        TAlign::Start,
    );
    let (w, h) = layout.size();
    let (rect, resp) =
        ui.allocate_exact_size(vec2(w.ceil() + 8.0, h.ceil() + 12.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let tint = (resp.hovered() && enabled).then_some(TEXT);
    let at = Pos2::new(rect.left() + 4.0, rect.center().y - h / 2.0);
    host.paint(ui.painter(), at, &layout, tint);
    ui.painter().hline(
        at.x..=at.x + w,
        at.y + h.ceil() - 1.0,
        Stroke::new(1.0, tint.unwrap_or(color)),
    );
    resp
}

/// `.mx-chip.ok` / `.mx-chip.warn`: a status chip, green or amber.
pub(crate) fn status_chip(ui: &mut Ui, text: &str, ok: bool) {
    let (fill, fg) = if ok {
        (Color32::from_rgb(0x24, 0x33, 0x20), LIVE)
    } else {
        (
            Color32::from_rgb(0x38, 0x2b, 0x1b),
            Color32::from_rgb(0xe0, 0xa8, 0x6a),
        )
    };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(0.4 * REM)
        .inner_margin(Margin::symmetric(12, 5))
        .show(ui, |ui| {
            house_label(ui, text, 17.0, fg);
        });
}

/// A read-only value in an inset box. `user_text` is true when a user or a server wrote it.
pub(crate) fn readonly_field(
    ui: &mut Ui,
    name: &str,
    value: &str,
    placeholder: &str,
    out: &mut Vec<KitIntent>,
) {
    let shown = if value.is_empty() { placeholder } else { value };
    let color = if value.is_empty() { DIM } else { TEXT };
    let w = ui.available_width();
    let r = Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(0.35 * REM)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(w - 2.0 * BORDER_WIDTH - 24.0);
            user_text_ext(
                ui,
                &RichText::plain(shown),
                &UserTextOpts {
                    size: 19.0,
                    color,
                    wrap: true,
                    selectable: true,
                    ..UserTextOpts::default()
                },
                out,
            );
        });
    r.response.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::TextInput, true, name);
        i.current_text_value = Some(value.to_owned());
        i
    });
    ui.add_space(4.0);
}
