//! Painting primitives of the house skin: the 2 px border and the inset bevel.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Stroke, StrokeKind};

use crate::tokens::*;

/// A bordered box with the control bevel: `border:2px solid #0a0908` plus
/// `box-shadow: inset 0 2px 0 <top>, inset 0 -3px 0 <bottom>`.
pub(crate) fn bevel_box(
    painter: &Painter,
    rect: Rect,
    radius: f32,
    fill: Color32,
    top: Color32,
    bottom: Color32,
) {
    painter.rect(
        rect,
        CornerRadius::from(radius),
        fill,
        Stroke::new(BORDER_WIDTH, BORDER),
        StrokeKind::Inside,
    );
    let inner = rect.shrink(BORDER_WIDTH);
    // The strips stop short of the rounded corners, as the CSS inset shadow's curve does.
    let inset = (radius - BORDER_WIDTH).max(0.0) * 0.55;
    let x0 = inner.left() + inset;
    let x1 = inner.right() - inset;
    if x1 > x0 {
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(x0, inner.top()), Pos2::new(x1, inner.top() + 2.0)),
            0.0,
            top,
        );
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(x0, inner.bottom() - 3.0),
                Pos2::new(x1, inner.bottom()),
            ),
            0.0,
            bottom,
        );
    }
}

/// A bordered flat box (no bevel).
pub(crate) fn flat_box(painter: &Painter, rect: Rect, radius: f32, fill: Color32) {
    painter.rect(
        rect,
        CornerRadius::from(radius),
        fill,
        Stroke::new(BORDER_WIDTH, BORDER),
        StrokeKind::Inside,
    );
}

/// The focus ring the browser draws on a control (`outline: auto`): a 1 px white line just outside
/// the border box. Its dark inner line lies over the control's own 2 px border, which is within a
/// shade of the same colour, so only the white one is drawn.
pub(crate) fn focus_ring(painter: &Painter, rect: Rect, radius: f32) {
    painter.rect_stroke(
        rect,
        CornerRadius::from(radius + 1.0),
        Stroke::new(1.0, Color32::WHITE),
        StrokeKind::Outside,
    );
}

/// Brightens a colour by mixing white, for hover states the CSS names only as a nearby hex.
pub(crate) fn lighten(c: Color32, t: f32) -> Color32 {
    c.lerp_to_gamma(Color32::WHITE, t)
}

/// `:focus-visible`: a focus ring is drawn only when the focus got there from the keyboard. The
/// flag follows the input events (Tab, arrows, Enter, Space turn it on; a pointer press turns it
/// off; before any input it is on, as in browsers, so a programmatic initial focus shows) and is kept in the context, so every widget that asks agrees within a frame.
pub(crate) fn focus_visible(ctx: &egui::Context) -> bool {
    let id = egui::Id::unique("pa-kit/focus-visible");
    let mut on = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(true);
    ctx.input(|i| {
        for e in &i.events {
            match e {
                egui::Event::PointerButton { pressed: true, .. } | egui::Event::Touch { .. } => {
                    on = false;
                }
                egui::Event::Key {
                    key:
                        egui::Key::Tab
                        | egui::Key::ArrowUp
                        | egui::Key::ArrowDown
                        | egui::Key::ArrowLeft
                        | egui::Key::ArrowRight
                        | egui::Key::Enter
                        | egui::Key::Space,
                    pressed: true,
                    ..
                } => on = true,
                _ => {}
            }
        }
    });
    ctx.data_mut(|d| d.insert_temp(id, on));
    on
}

#[cfg(test)]
mod tests {
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput};

    fn run(ctx: &egui::Context, events: Vec<Event>) -> bool {
        let mut ok = false;
        let mut out = ctx.run_ui(
            RawInput {
                events,
                ..RawInput::default()
            },
            |ui| ok = super::focus_visible(ui.ctx()),
        );
        out.textures_delta.clear();
        ok
    }

    #[test]
    fn keyboard_shows_the_ring_and_a_pointer_press_hides_it() {
        let ctx = egui::Context::default();
        assert!(
            run(&ctx, vec![]),
            "on by default: a programmatic focus shows the ring, as :focus-visible does"
        );
        let press0 = Event::PointerButton {
            pos: Pos2::ZERO,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        assert!(!run(&ctx, vec![press0]));
        let tab = Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert!(run(&ctx, vec![tab]));
        assert!(run(&ctx, vec![]), "stays on until a pointer press");
        let press = Event::PointerButton {
            pos: Pos2::ZERO,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        assert!(!run(&ctx, vec![press]));
    }
}
