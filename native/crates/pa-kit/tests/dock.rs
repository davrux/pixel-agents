//! The dock grip: dragging the left window's grip right grows it, the right window's grip right
//! shrinks it, `dragging` is true while held and false on release, and the width is clamped.

use egui::{Event, Modifiers, PointerButton, Pos2};
use pa_kit::testing::harness_state;
use pa_kit::tokens::REM as REM_PX;
use pa_kit::{Dock, GRIP_WIDTH, MATRIX_DOCK};

const W: f32 = 2400.0;

fn harness(dock: Dock) -> egui_kittest::Harness<'static, Dock> {
    let mut h = harness_state((W, 600.0), dock, |ui, d: &mut Dock| {
        d.show(ui.ctx(), |_| {}, |_| {});
    });
    h.run();
    h
}

fn button(h: &egui_kittest::Harness<'_, Dock>, p: Pos2, pressed: bool) {
    h.event(Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

#[test]
fn left_grip_grows_with_dx_and_right_grip_shrinks_with_dx() {
    let l0 = 26.0 * REM_PX;
    let r0 = 24.0 * REM_PX;
    let mut h = harness(Dock {
        left: Some(l0),
        right: Some(r0),
        dragging: false,
    });
    // Left grip: on the window's inner (right) edge.
    let grip = Pos2::new(l0 - GRIP_WIDTH / 2.0 - 2.0, 300.0);
    h.hover_at(grip);
    h.run();
    button(&h, grip, true);
    h.run();
    h.hover_at(grip + egui::vec2(40.0, 0.0));
    h.run();
    h.hover_at(grip + egui::vec2(60.0, 0.0));
    h.run();
    assert!(h.state().dragging, "dragging while held");
    button(&h, grip + egui::vec2(60.0, 0.0), false);
    h.run();
    h.run();
    let l1 = h.state().left.unwrap();
    assert!(l1 > l0 + 40.0 && l1 <= l0 + 61.0, "{l0} -> {l1}");
    assert!(!h.state().dragging, "released");
    assert_eq!(h.state().right, Some(r0), "the other dock is untouched");

    // Right grip: on the window's inner (left) edge; dx to the right shrinks.
    let rx = W - r0 + GRIP_WIDTH / 2.0 + 2.0;
    let grip = Pos2::new(rx, 300.0);
    h.hover_at(grip);
    h.run();
    button(&h, grip, true);
    h.run();
    h.hover_at(grip + egui::vec2(20.0, 0.0));
    h.run();
    h.hover_at(grip + egui::vec2(30.0, 0.0));
    h.run();
    button(&h, grip + egui::vec2(30.0, 0.0), false);
    h.run();
    let r1 = h.state().right.unwrap();
    assert!(r1 < r0 - 15.0 && r1 >= r0 - 31.0, "{r0} -> {r1}");
}

#[test]
fn a_drag_cannot_cross_the_clamp() {
    let min = MATRIX_DOCK.min_rem * REM_PX;
    let mut h = harness(Dock {
        left: Some(min + 10.0),
        right: None,
        dragging: false,
    });
    let grip = Pos2::new(min + 10.0 - GRIP_WIDTH / 2.0 - 2.0, 300.0);
    h.hover_at(grip);
    h.run();
    button(&h, grip, true);
    h.run();
    h.hover_at(grip - egui::vec2(120.0, 0.0));
    h.run();
    h.hover_at(grip - egui::vec2(200.0, 0.0));
    h.run();
    button(&h, grip - egui::vec2(200.0, 0.0), false);
    h.run();
    assert_eq!(h.state().left, Some(min));
}

/// A window is never empty: its panel paints its own ground over the whole body and its lists
/// scroll by dragging. The grip is above both, over the window's full height. It used to be drawn
/// and asked first, so the panel painted over its red everywhere but in the head, which paints no
/// ground of its own.
#[test]
fn the_grip_is_above_the_windows_contents_over_its_full_height() {
    let l0 = 26.0 * REM_PX;
    let mut h = harness_state(
        (W, 600.0),
        Dock {
            left: Some(l0),
            right: None,
            dragging: false,
        },
        |ui, d: &mut Dock| {
            d.show(
                ui.ctx(),
                |ui| {
                    let r = ui.max_rect();
                    ui.painter()
                        .rect_filled(r, 0.0, egui::Color32::from_rgb(0x14, 0x13, 0x12));
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .scroll_source(egui::scroll_area::ScrollSource::ALL)
                        .show(ui, |ui| {
                            for i in 0..80 {
                                ui.label(format!("row {i}"));
                            }
                        });
                },
                |_| {},
            );
        },
    );
    h.run();
    // Low in the body, far from the head.
    let grip = Pos2::new(l0 - GRIP_WIDTH / 2.0 - 2.0, 500.0);
    h.hover_at(grip);
    h.run();
    h.run();
    let img = h.render().expect("a picture");
    // A hundred pixels above the pointer, which the harness draws into the picture.
    let px = img
        .get_pixel(grip.x.round() as u32 + 2, grip.y as u32 - 100)
        .0;
    assert!(
        px[0] > 120 && px[1] < 60 && px[2] < 60,
        "the hovered grip is red in the body too, got {px:?}"
    );

    button(&h, grip, true);
    h.run();
    h.hover_at(grip + egui::vec2(40.0, 0.0));
    h.run();
    h.hover_at(grip + egui::vec2(60.0, 0.0));
    h.run();
    assert!(
        h.state().dragging,
        "the press went to the grip, not to the list"
    );
    button(&h, grip + egui::vec2(60.0, 0.0), false);
    h.run();
    h.run();
    let l1 = h.state().left.unwrap();
    assert!(l1 > l0 + 40.0, "{l0} -> {l1}");
}
