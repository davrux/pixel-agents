//! Small pieces every view of the panel draws: avatars, badges, links, muted lines, section
//! headings. Colours are the house tokens (`pa_client_core::kit::tok`).

use bevy_egui::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, Vec2};
use pa_client_core::kit::{self, tok};
use pa_matrix::MatrixCommand;
use pa_matrix::model::compat::avatar::{avatar_tint, initials_of};

use crate::media::{MediaStore, PicState};

/// `#rrggbb` → colour.
pub fn hex(s: &str) -> Color32 {
    let s = s.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(s.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    Color32::from_rgb(p(0), p(2), p(4))
}

/// An avatar square (MATRIX-44): initials on the surface, a ring tinted from the seed, the picture
/// on top once it has loaded. Asks for the picture the first time it is drawn.
#[allow(clippy::too_many_arguments)]
pub fn avatar(
    ui: &mut Ui,
    media: &mut MediaStore,
    out: &mut Vec<MatrixCommand>,
    seed: &str,
    label: &str,
    mxc: Option<&str>,
    size: f32,
    sense: Sense,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
    paint_avatar(ui, rect, media, out, seed, label, mxc);
    resp
}

/// Paints an avatar into a rect.
pub fn paint_avatar(
    ui: &Ui,
    rect: Rect,
    media: &mut MediaStore,
    out: &mut Vec<MatrixCommand>,
    seed: &str,
    label: &str,
    mxc: Option<&str>,
) {
    let p = ui.painter();
    let r = CornerRadius::same(4);
    p.rect_filled(rect, r, tok::SEGMENT_ON);
    let tint = hex(avatar_tint(seed));
    p.rect_stroke(rect.shrink(1.0), r, Stroke::new(2.0, tint), egui::StrokeKind::Inside);
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        initials_of(label),
        FontId::proportional((rect.height() * 0.42).max(9.0)),
        tok::TEXT_BRIGHT,
    );
    if let Some(m) = mxc {
        media.want_avatar(m, out);
        if let Some(PicState::Ready(pic)) = media.pic(m) {
            p.image(
                pic.tex.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }
}

/// An unread badge (`hl` when highlighted); nothing at 0.
pub fn badge(ui: &mut Ui, n: u32, highlight: bool) {
    let Some(t) = crate::state::badge_text(n) else { return };
    let fill = if highlight { tok::PRIMARY } else { tok::SEGMENT_ON };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(t).size(12.0).color(tok::TEXT_BRIGHT));
        });
}

/// A dot (rail unread marker, the strip's state).
pub fn dot(ui: &mut Ui, color: Color32, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().circle_filled(rect.center(), size / 2.0, color);
    resp
}

/// A muted line.
pub fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(tok::MUTED).size(13.0));
}

/// A dim small line.
pub fn dim(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(tok::DIM).size(12.0));
}

/// An error line.
pub fn error_line(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(kit::tok::DANGER_TOP).size(13.0));
}

/// An uppercase group label (`MEMBERS (3)`, `KEY BACKUP`).
pub fn group_label(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).color(tok::DIM).size(12.0).strong());
}

/// A text link (house link colour).
pub fn link(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).color(tok::LINK).underline()).sense(Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A flat icon button (`◀`, `🧵`, `🖼`, `ℹ️`…) with its tooltip.
pub fn icon_button(ui: &mut Ui, glyph: &str, tip: &str, on: bool) -> Response {
    let mut b = egui::Button::new(RichText::new(glyph).size(15.0).color(tok::TEXT_BRIGHT))
        .min_size(Vec2::new(26.0, 24.0))
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS));
    b = if on {
        b.fill(tok::PRIMARY).stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
    } else {
        b.fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
    };
    ui.add(b).on_hover_text(tip)
}

/// The `◀` back button.
pub fn back_button(ui: &mut Ui, tip: &str) -> bool {
    icon_button(ui, "\u{25c0}", tip, false).clicked()
}

/// A sub-view's head: `◀` + title.
pub fn sub_head(ui: &mut Ui, title: &str, back_tip: &str) -> bool {
    let mut back = false;
    ui.horizontal(|ui| {
        back = back_button(ui, back_tip);
        ui.label(RichText::new(title).size(16.0).color(tok::TEXT_BRIGHT));
    });
    separator(ui);
    back
}

/// A 2 px border-coloured rule.
pub fn separator(ui: &mut Ui) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 2.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, tok::BORDER);
}

/// A label that never grows the layout past the width: one line, ellipsised.
pub fn one_line(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
    ui.add(egui::Label::new(text).truncate())
}

/// A notice box (room notices, warnings).
pub fn notice(ui: &mut Ui, text: &str, warn: bool) -> Response {
    let fill = if warn { tok::WARN } else { tok::INSET };
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(tok::TEXT_BRIGHT).size(13.0));
        })
        .response
}

/// The house primary/plain/danger button that can be disabled.
pub fn button(ui: &mut Ui, label: &str, tone: kit::Tone, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| kit::button(ui, label, tone)).inner
}

/// A pulsing placeholder (a picture still downloading, MATRIX-99: 1.4 s, 0.55 ↔ 0.85).
pub fn pulse_alpha(now: f64) -> f32 {
    let t = (now % 1.4) / 1.4;
    let s = 0.5 - 0.5 * (t * std::f64::consts::TAU).cos();
    (0.55 + 0.30 * s) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parses_tokens() {
        assert_eq!(hex("#c51a1b"), Color32::from_rgb(0xc5, 0x1a, 0x1b));
        assert_eq!(hex("zz"), Color32::from_rgb(0, 0, 0));
    }

    #[test]
    fn pulse_stays_in_range() {
        for i in 0..100 {
            let a = pulse_alpha(f64::from(i) * 0.037);
            assert!((0.549..=0.851).contains(&a), "{a}");
        }
    }
}
