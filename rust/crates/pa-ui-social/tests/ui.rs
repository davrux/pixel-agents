//! Headless egui checks of the frames this crate draws (egui_kittest).

use std::cell::Cell;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pa_ui_social::common::{self, Side};

#[test]
fn popover_shows_title_and_closes() {
    let open = Cell::new(true);
    let mut harness = Harness::new_ui(|ui| {
        let ctx = &ui.ctx().clone();
        let mut o = open.get();
        common::popover(ctx, "help", "Controls", Side::Right, &mut o, |ui| {
            ui.label("Walk there");
        });
        open.set(o);
    });
    harness.run();
    harness.get_by_label("Controls");
    harness.get_by_label("Walk there");
    harness.get_by_label("\u{2715}").click();
    harness.run();
    assert!(!open.get(), "the close button clears the flag");
}

#[test]
fn pa_dialog_cancel() {
    let cancelled = Cell::new(false);
    let pressed = Cell::new(false);
    let mut harness = Harness::new_ui(|ui| {
        let ctx = &ui.ctx().clone();
        let o = common::pa_dialog(
            ctx,
            "t",
            "Scuffle board",
            300.0,
            |ui| {
                ui.label("No scuffles here yet.");
            },
            |ui| {
                if ui.button("+ New room").clicked() {
                    pressed.set(true);
                }
            },
        );
        if o.cancelled {
            cancelled.set(true);
        }
    });
    harness.run();
    harness.get_by_label("No scuffles here yet.");
    harness.get_by_label("+ New room").click();
    harness.run();
    assert!(pressed.get());
    assert!(!cancelled.get());
    harness.get_by_label("Cancel").click();
    harness.run();
    assert!(cancelled.get());
}
